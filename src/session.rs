use crate::{config::Config, database::{lock,Database}, models::{Activity,Event}, sync::sync_once};
use anyhow::{bail,Result};
use std::{collections::BTreeMap, sync::{Arc,atomic::{AtomicBool,Ordering}}, thread, time::{Duration,Instant}};

#[derive(Default)]
struct Bucket {
    activity: Activity,
    apps: BTreeMap<String,u64>,
}
impl Bucket {
    fn add(&mut self, seconds:u64, idle:bool, counts:(u64,u64), app:Option<String>) {
        if idle {self.activity.idle_seconds+=seconds;} else {
            self.activity.active_seconds+=seconds;
            if let Some(a)=app { *self.apps.entry(a).or_default()+=seconds; }
        }
        self.activity.keyboard_activity_count+=counts.0;
        self.activity.mouse_activity_count+=counts.1;
    }
    fn flush(&mut self,db:&mut Database,config:&Config,session:&str,device:&str,synthetic:bool)->Result<()>{
        if self.activity.active_seconds+self.activity.idle_seconds==0 {return Ok(())}
        let event=Event::new(device,session,self.activity.clone());
        db.record(&event,&self.apps,synthetic,synthetic || config.sync_real_activity)?;
        tracing::info!(active=event.data.active_seconds,idle=event.data.idle_seconds,
            keyboard=event.data.keyboard_activity_count,mouse=event.data.mouse_activity_count,"Saved activity summary");
        *self=Self::default();
        Ok(())
    }
}

pub fn demo(config:&Config,db:&mut Database)->Result<()>{
    let _lease=lock(&config.database_path,"session")?;
    let session=db.begin_session(true)?;
    let device=db.device_id(true)?;
    let data=Activity{active_seconds:300,idle_seconds:60,keyboard_activity_count:120,mouse_activity_count:85};
    let event=Event::new(&device,&session,data);
    db.record(&event,&BTreeMap::from([("demo-editor.exe".into(),300)]),true,true)?;
    db.state(&session,"stopped")?;
    tracing::info!(event_id=%event.event_id,"Synthetic demo queued (not automatically sent)");
    Ok(())
}

pub fn run(config:&Config,db:&mut Database,synthetic:bool)->Result<()>{
    if !config.monitoring_enabled {bail!("Monitoring disabled in configuration");}
    #[cfg(not(windows))]
    if !synthetic {bail!("Real activity collection requires Windows. Use start --demo for synthetic testing.");}

    let _lease=lock(&config.database_path,"session")?;
    let stop=Arc::new(AtomicBool::new(false));
    let signal=stop.clone();
    ctrlc::set_handler(move||signal.store(true,Ordering::Release))?;
    #[cfg(windows)]
    let collector=if synthetic{None}else{Some(crate::windows_activity::Collector::new(
        config.application_tracking_enabled && !config.allowed_work_applications.is_empty())?)};
    let session=db.begin_session(synthetic)?;
    let device=db.device_id(synthetic)?;
    let c=config.clone();
    let stop_sync=stop.clone();
    // Separate worker so an offline HTTP request cannot block the session collector.
    let sync_worker=thread::spawn(move||{
        let sync_result=(||->Result<()>{
            let rt=tokio::runtime::Runtime::new()?;
            let mut sync_db=Database::open(&c.database_path)?;
            let mut next=Instant::now()+Duration::from_secs(c.sync_interval_seconds);
            while !stop_sync.load(Ordering::Acquire){
                if Instant::now()>=next {
                    // Drain a bounded batch, checking stop between HTTP attempts.
                    for _ in 0..20 {
                        if stop_sync.load(Ordering::Acquire) { break; }
                        match rt.block_on(sync_once(&c,&mut sync_db,1)) {
                            Ok(report) if report.sent == 1 => {}
                            Ok(_) => break,
                            Err(e) => { tracing::warn!(error=%e,"Sync cycle unavailable"); break; }
                        }
                    }
                    next=Instant::now()+Duration::from_secs(c.sync_interval_seconds);
                }
                thread::sleep(Duration::from_millis(250));
            }
            Ok(())
        })();
        if let Err(e)=sync_result { tracing::error!(error=%e,"Sync worker stopped"); }
    });
    tracing::info!(%session,synthetic,"MONITORING RUNNING — Ctrl+C or employee-monitor stop to end");
    let mut actual="running";
    let mut bucket=Bucket::default();
    let mut last_tick=Instant::now();
    let mut last_heartbeat=Instant::now();
    let mut demo_step=0u64;
    let result=(|| -> Result<()> {
        loop {
            let desired=db.requested(&session)?;
            if stop.load(Ordering::Acquire)||desired=="stopped" {
                #[cfg(windows)]
                if let Some(ref collector)=collector {collector.disable();}
                bucket.flush(db,config,&session,&device,synthetic)?;
                break;
            }
            if desired!=actual {
                #[cfg(windows)]
                if let Some(ref collector)=collector {collector.disable();}
                bucket.flush(db,config,&session,&device,synthetic)?;
                db.state(&session,&desired)?;
                actual=if desired=="paused" {"paused"} else {"running"};
                tracing::info!(status=actual,"Monitoring status updated");
                last_tick=Instant::now();
            }
            if last_heartbeat.elapsed()>=Duration::from_secs(2) {
                db.state(&session,actual)?;
                last_heartbeat=Instant::now();
            }
            let elapsed=last_tick.elapsed().as_secs();
            if elapsed>=1 {
                last_tick+=Duration::from_secs(elapsed);
                if actual=="running" {
                    if elapsed>5 {
                        // Suspend/resume or stalled collector: do not invent activity.
                        #[cfg(windows)]
                        if let Some(ref collector)=collector{collector.disable();}
                    } else if synthetic {
                        demo_step+=1;
                        let idle=demo_step%10>=8;
                        bucket.add(elapsed,idle,if idle{(0,0)}else{(2,1)},Some("demo-editor.exe".into()));
                    } else {
                        #[cfg(windows)]
                        if let Some(ref collector)=collector {
                            let counts=collector.drain();
                            let idle=collector.idle_seconds()?>=config.idle_threshold_seconds;
                            let app=if config.application_tracking_enabled&&!idle{
                                collector.foreground(&config.allowed_work_applications)
                            }else{collector.disable();None};
                            bucket.add(elapsed,idle,counts,app);
                        }
                    }
                    if bucket.activity.active_seconds+bucket.activity.idle_seconds>=config.collection_interval_seconds{
                        bucket.flush(db,config,&session,&device,synthetic)?;
                    }
                }
            }
            thread::sleep(Duration::from_millis(200));
        }
        Ok(())
    })();
    stop.store(true,Ordering::Release);
    #[cfg(windows)]
    drop(collector);
    let state_result=db.state(&session,if result.is_ok(){"stopped"}else{"interrupted"});
    let _=sync_worker.join();
    tracing::info!("MONITORING STOPPED");
    result?;
    state_result
}
