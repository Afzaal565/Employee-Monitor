use employee_monitor::{config::Config,database::Database,models::{id,Activity,Event},sync::sync_once};
use std::{collections::BTreeMap,fs,io::{Read,Write},net::TcpListener,path::PathBuf,thread,time::Duration};

struct Fixture(PathBuf);
impl Fixture{
    fn new()->Self{let p=std::env::temp_dir().join(format!("employee-monitor-test-{}",id()));fs::create_dir_all(&p).unwrap();Self(p)}
    fn config(&self)->Config{Config{database_path:self.0.join("data.sqlite3"),log_path:self.0.join("log"),..Config::default()}}
}
impl Drop for Fixture{fn drop(&mut self){let _=fs::remove_dir_all(&self.0);}}
fn seed(db:&mut Database)->Event{
    let session=db.begin_session(true).unwrap();
    let event=Event::new(&db.device_id(true).unwrap(),&session,Activity{active_seconds:300,idle_seconds:60,keyboard_activity_count:120,mouse_activity_count:85});
    db.record(&event,&BTreeMap::from([("demo-editor.exe".into(),300)]),true,true).unwrap();
    db.state(&session,"stopped").unwrap();
    event
}
fn count(db:&Database,table:&str)->i64{
    db.0.query_row(&format!("SELECT COUNT(*) FROM {table}"),[],|r|r.get(0)).unwrap()
}
fn mock(status:u16)->(String,thread::JoinHandle<(String,serde_json::Value)>){
    let listener=TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url=format!("http://{}/test",listener.local_addr().unwrap());
    let worker=thread::spawn(move||{
        let deadline=std::time::Instant::now()+Duration::from_secs(15);
        let mut socket=loop{
            match listener.accept(){
                Ok((socket,_))=>break socket,
                Err(e) if e.kind()==std::io::ErrorKind::WouldBlock && std::time::Instant::now()<deadline=>thread::sleep(Duration::from_millis(10)),
                Err(e)=>panic!("mock accept: {e}"),
            }
        };
        socket.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut buf=Vec::new();
        let mut chunk=[0u8;4096];
        let (header_end,length)=loop{
            let n=socket.read(&mut chunk).unwrap();assert!(n>0);
            buf.extend_from_slice(&chunk[..n]);
            if let Some(end)=buf.windows(4).position(|w|w==b"\r\n\r\n"){
                let header=String::from_utf8_lossy(&buf[..end]);
                let length=header.lines().find_map(|l|l.split_once(':').filter(|(k,_)|k.eq_ignore_ascii_case("content-length")).map(|(_,v)|v.trim().parse::<usize>().unwrap())).unwrap();
                break(end+4,length)
            }
        };
        while buf.len()<header_end+length{
            let n=socket.read(&mut chunk).unwrap();assert!(n>0);buf.extend_from_slice(&chunk[..n]);
        }
        let header=String::from_utf8_lossy(&buf[..header_end]);
        assert!(header.starts_with("POST /test "));
        let key=header.lines().find_map(|l|l.split_once(':').filter(|(k,_)|k.eq_ignore_ascii_case("idempotency-key")).map(|(_,v)|v.trim().to_owned())).unwrap();
        let payload=serde_json::from_slice(&buf[header_end..header_end+length]).unwrap();
        write!(socket,"HTTP/1.1 {status} Test\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
        (key,payload)
    });
    (url,worker)
}

#[test]
fn schema_storage_dedup_export_and_states(){
    let f=Fixture::new();let c=f.config();
    let mut db=Database::open(&c.database_path).unwrap();
    let v:i64=db.0.pragma_query_value(None,"user_version",|r|r.get(0)).unwrap();assert_eq!(v,1);
    let event=seed(&mut db);
    db.record(&event,&BTreeMap::from([("demo-editor.exe".into(),300)]),true,true).unwrap();
    for table in ["activity_summaries","application_usage","idle_periods","sync_queue"]{assert_eq!(count(&db,table),1);}
    let sid=db.begin_session(true).unwrap();
    db.request("paused").unwrap();assert_eq!(db.requested(&sid).unwrap(),"paused");
    db.state(&sid,"paused").unwrap();
    db.request("running").unwrap();assert_eq!(db.requested(&sid).unwrap(),"running");
    db.state(&sid,"running").unwrap();
    db.request("stopped").unwrap();db.state(&sid,"stopped").unwrap();
    let export=f.0.join("export.json");db.export(&export).unwrap();
    let v:serde_json::Value=serde_json::from_slice(&fs::read(export).unwrap()).unwrap();
    assert_eq!(v["activity_summaries"][0]["id"],event.event_id);
    drop(db);
    let reopened=Database::open(&c.database_path).unwrap();assert_eq!(count(&reopened,"activity_summaries"),1);
}
#[test]
fn http_failure_retry_then_success(){
    let f=Fixture::new();let mut c=f.config();let mut db=Database::open(&c.database_path).unwrap();
    let event=seed(&mut db);
    let rt=tokio::runtime::Runtime::new().unwrap();
    let (url,server)=mock(503);c.webhook_url=url;
    let result=rt.block_on(sync_once(&c,&mut db,10)).unwrap();assert_eq!(result.failed,1);
    let (key,payload)=server.join().unwrap();
    assert_eq!(key,event.event_id);assert_eq!(payload,serde_json::to_value(&event).unwrap());
    assert!(db.due(false).unwrap().is_none());assert_eq!(count(&db,"activity_summaries"),1);
    let failed:i64=db.0.query_row("SELECT COUNT(*) FROM sync_queue WHERE status='failed' AND attempts=1 AND next_retry_at>0",[],|r|r.get(0)).unwrap();assert_eq!(failed,1);
    db.0.execute("UPDATE sync_queue SET next_retry_at=0",[]).unwrap();
    let (url,server)=mock(204);c.webhook_url=url;
    assert_eq!(rt.block_on(sync_once(&c,&mut db,10)).unwrap().sent,1);
    let (same,body)=server.join().unwrap();assert_eq!(same,key);assert_eq!(body,payload);
    assert_eq!(count(&db,"sync_logs"),2);
    assert_eq!(rt.block_on(sync_once(&c,&mut db,10)).unwrap().sent,0);
    assert_eq!(count(&db,"activity_summaries"),1);
}
#[test]
fn offline_recovery_and_real_data_guard(){
    let f=Fixture::new();let mut c=f.config();let mut db=Database::open(&c.database_path).unwrap();
    seed(&mut db);
    let rt=tokio::runtime::Runtime::new().unwrap();
    assert!(rt.block_on(sync_once(&c,&mut db,10)).unwrap().offline);
    assert_eq!(count(&db,"sync_queue"),1);
    // Reserve and close a loopback socket to simulate a disconnected endpoint.
    let dead=TcpListener::bind("127.0.0.1:0").unwrap();
    c.webhook_url=format!("http://{}/test",dead.local_addr().unwrap());drop(dead);
    assert_eq!(rt.block_on(sync_once(&c,&mut db,10)).unwrap().failed,1);
    db.0.execute("UPDATE sync_queue SET next_retry_at=0",[]).unwrap();
    let (url,server)=mock(200);c.webhook_url=url;
    assert_eq!(rt.block_on(sync_once(&c,&mut db,10)).unwrap().sent,1);server.join().unwrap();
    let sid=db.begin_session(false).unwrap();
    let real=Event::new(&db.device_id(false).unwrap(),&sid,Activity::default());
    db.record(&real,&BTreeMap::new(),false,true).unwrap();
    assert!(db.due(false).unwrap().is_none());assert!(db.due(true).unwrap().is_some());
    c.webhook_url="https://webhook.site/test".into();c.sync_real_activity=true;assert!(!c.can_send_real());
}
#[test]
fn migration_and_record_transaction_rollback(){
    let f=Fixture::new();let c=f.config();let mut db=Database::open(&c.database_path).unwrap();
    let session=db.begin_session(true).unwrap();
    let event=Event::new(&db.device_id(true).unwrap(),&session,Activity::default());
    // Force a constraint violation during the queue insertion, after summary insertion.
    db.0.execute_batch("CREATE TRIGGER abort_queue BEFORE INSERT ON sync_queue BEGIN SELECT RAISE(ABORT, 'test rollback'); END;").unwrap();
    assert!(db.record(&event,&BTreeMap::new(),true,true).is_err());
    assert_eq!(count(&db,"activity_summaries"),0);assert_eq!(count(&db,"sync_queue"),0);
}
