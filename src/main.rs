use anyhow::{bail,Context,Result};
use employee_monitor::{config::{default_path,Config},database::{lock,Database},models::id,session,sync::sync_once};
use std::{fs::{self,OpenOptions},io::{self,IsTerminal,Write},path::{Path,PathBuf},sync::{Arc,Mutex}};
use tracing_subscriber::fmt::MakeWriter;

// Tee console status and logs; never log the webhook URL or input content.
#[derive(Clone)]
struct LogWriter(Arc<Mutex<std::fs::File>>);
struct Tee(LogWriter);
impl Write for Tee{
    fn write(&mut self,buf:&[u8])->io::Result<usize>{
        io::stderr().write_all(buf)?;
        self.0.0.lock().map_err(|_|io::Error::other("log lock"))?.write_all(buf)?;
        Ok(buf.len())
    }
    fn flush(&mut self)->io::Result<()>{
        io::stderr().flush()?;
        self.0.0.lock().map_err(|_|io::Error::other("log lock"))?.flush()
    }
}
impl<'a> MakeWriter<'a> for LogWriter{
    type Writer=Tee;
    fn make_writer(&'a self)->Tee{Tee(self.clone())}
}
fn init_log(path:&Path)->Result<()>{
    if let Some(p)=path.parent().filter(|p|!p.as_os_str().is_empty()){fs::create_dir_all(p)?;}
    let file=OpenOptions::new().create(true).append(true).open(path)?;
    tracing_subscriber::fmt().with_ansi(false).with_target(false)
        .with_max_level(tracing::Level::INFO).with_writer(LogWriter(Arc::new(Mutex::new(file)))).init();
    Ok(())
}
fn help(){
    println!("Employee Monitor 0.1.0 — visible, opt-in demo
Usage: employee-monitor [--config PATH] COMMAND
  start [--demo]   Start a visible work session (synthetic if --demo)
  status           Show session, pending/failed/success counts
  pause | resume   Request a session state change
  sync             Send due queue records (up to 100)
  demo             Queue one synthetic sample without monitoring
  export [PATH]    Export all local records to a new JSON file
  stop             End the active work session
  config           Print active configuration file path
  help             Show this help");
}
fn consent(c:&Config,synthetic:bool)->Result<()>{
    if !io::stdin().is_terminal() || !io::stdout().is_terminal(){
        bail!("Start requires an interactive visible terminal");
    }
    println!("{} work-session demo. No typed content is recorded.",if synthetic{"SYNTHETIC"}else{"AUTHORIZED"});
    if !synthetic{
        println!("Approved work applications: {:?}",c.allowed_work_applications);
        println!("Application tracking: {}. Real-data synchronization: {}.",c.application_tracking_enabled,c.can_send_real());
        println!("Pause or stop before private/sensitive activity. Only approve non-sensitive work apps.");
    }
    print!("Type START to consent to this session: ");io::stdout().flush()?;
    let mut answer=String::new();io::stdin().read_line(&mut answer)?;
    if answer.trim()!="START"{bail!("Consent not given; no session started");}Ok(())
}
fn run()->Result<()>{
    let mut args=std::env::args().skip(1).collect::<Vec<_>>();
    let config_path=if args.first().is_some_and(|a|a=="--config"){
        if args.len()<2{bail!("--config requires a path");}
        let p=PathBuf::from(args.remove(1));args.remove(0);p
    }else{default_path()};
    let cmd=args.first().map(String::as_str).unwrap_or("help");
    if matches!(cmd,"help"|"--help"|"-h"){help();return Ok(())}
    if cmd=="--version"{println!("{}",env!("CARGO_PKG_VERSION"));return Ok(())}
    let c=Config::load(&config_path)?;
    if cmd=="config"{println!("{}",config_path.display());return Ok(())}
    init_log(&c.log_path)?;
    let mut db=Database::open(&c.database_path)?;
    match cmd{
        "start"=>{
            if args.len()>2 || (args.len()==2&&args[1]!="--demo"){bail!("Usage: start [--demo]");}
            let synthetic=args.get(1).is_some_and(|a|a=="--demo");
            consent(&c,synthetic)?;
            session::run(&c,&mut db,synthetic)?;
        }
        "status"=>{
            let mut status=db.status()?;
            if let Ok(_lease)=lock(&c.database_path,"session"){
                // A dead process cannot be reported as actively monitoring.
                db.0.execute("UPDATE monitoring_sessions SET status='interrupted',ended_at=heartbeat_at,requested_status='stopped' WHERE status IN ('running','paused')",[])?;
                status=db.status()?;
            }
            println!("{}",serde_json::to_string_pretty(&status)?);
        }
        "pause"|"resume"|"stop"=>{
            if let Ok(_lease)=lock(&c.database_path,"session"){bail!("No active monitoring process");}
            db.request(match cmd{"pause"=>"paused","resume"=>"running",_=>"stopped"})?;
            println!("{} requested. Run status to confirm.",cmd);
        }
        "demo"=>session::demo(&c,&mut db)?,
        "sync"=>{
            let rt=tokio::runtime::Runtime::new()?;
            let report=rt.block_on(sync_once(&c,&mut db,100))?;
            println!("Sync: sent={}, failed={}, no endpoint={}",report.sent,report.failed,report.offline);
            if report.failed>0{bail!("Synchronization failed; stored queue retained");}
        }
        "export"=>{
            let path=args.get(1).map(PathBuf::from).unwrap_or_else(||PathBuf::from(format!("export-{}.json",id())));
            db.export(&path).context("Export local data")?;
            println!("Exported {}",path.display());
        }
        _=>{help();bail!("Unknown command: {cmd}");}
    }
    Ok(())
}
fn main(){if let Err(e)=run(){eprintln!("ERROR: {e:#}");std::process::exit(1);}}
