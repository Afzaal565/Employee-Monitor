use crate::{config::Config, models::{id, timestamp, Event}};
use anyhow::{bail, Context, Result};
use chrono::Utc;
use fs2::FileExt;
use rusqlite::{params, Connection, OptionalExtension, types::ValueRef};
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs::{self, File, OpenOptions}, path::{Path, PathBuf}, time::Duration};

pub struct Database(pub Connection);
#[derive(Debug)]
pub struct Pending {
    pub id: String,
    pub payload: String,
    pub attempts: u32,
}
pub fn lock(path: &Path, purpose: &str) -> Result<File> {
    let mut name = path.as_os_str().to_os_string();
    name.push(format!(".{purpose}.lockfile"));
    let path = PathBuf::from(name);
    let f = OpenOptions::new().create(true).truncate(false).read(true).write(true).open(path)?;
    f.try_lock_exclusive().context(format!("Another {purpose} operation is running"))?;
    Ok(f)
}
impl Database {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(p) = path.parent().filter(|p| !p.as_os_str().is_empty()) { fs::create_dir_all(p)?; }
        let mut conn = Connection::open(path).context("Open SQLite")?;
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.execute_batch("PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;")?;
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let version: u32 = tx.pragma_query_value(None, "user_version", |r| r.get(0))?;
        match version {
            0 => {
                tx.execute_batch(include_str!("../migrations/001_initial.sql"))?;
                tx.pragma_update(None, "user_version", 1)?;
            }
            1 => {}
            _ => bail!("Database created by a newer schema version"),
        }
        tx.commit()?;
        Ok(Self(conn))
    }

    pub fn device_id(&self, synthetic: bool) -> Result<String> {
        let key = if synthetic { "synthetic_device_id" } else { "device_id" };
        self.0.execute("INSERT OR IGNORE INTO settings(key,value) VALUES(?1,?2)", params![key,id()])?;
        Ok(self.0.query_row("SELECT value FROM settings WHERE key=?1",[key], |r| r.get(0))?)
    }

    pub fn begin_session(&mut self, synthetic: bool) -> Result<String> {
        let session = id();
        let now = timestamp();
        let tx = self.0.transaction()?;
        tx.execute("UPDATE monitoring_sessions SET status='interrupted', ended_at=heartbeat_at, requested_status='stopped' WHERE status IN ('running','paused')", [])?;
        tx.execute("INSERT INTO monitoring_sessions(id,started_at,status,requested_status,heartbeat_at,synthetic) VALUES(?1,?2,'running','running',?2,?3)",params![session,now,synthetic])?;
        tx.commit()?;
        Ok(session)
    }
    pub fn request(&self, desired: &str) -> Result<()> {
        let changed = match desired {
            "paused" => self.0.execute("UPDATE monitoring_sessions SET requested_status='paused' WHERE status IN ('running','paused') AND requested_status='running'", [])?,
            "running" => self.0.execute("UPDATE monitoring_sessions SET requested_status='running' WHERE status IN ('running','paused') AND requested_status='paused'", [])?,
            "stopped" => self.0.execute("UPDATE monitoring_sessions SET requested_status='stopped' WHERE status IN ('running','paused') AND requested_status!='stopped'", [])?,
            _ => bail!("Invalid session command"),
        };
        if changed == 0 { bail!("No applicable running session or command already requested"); }
        Ok(())
    }
    pub fn requested(&self, session: &str) -> Result<String> {
        Ok(self.0.query_row("SELECT requested_status FROM monitoring_sessions WHERE id=?1",[session], |r| r.get(0))?)
    }
    pub fn state(&self, session: &str, status: &str) -> Result<()> {
        let now = timestamp();
        self.0.execute("UPDATE monitoring_sessions SET status=?2, heartbeat_at=?3, ended_at=CASE WHEN ?2 IN ('stopped','interrupted') THEN ?3 ELSE NULL END, requested_status=CASE WHEN ?2 IN ('stopped','interrupted') THEN 'stopped' ELSE requested_status END WHERE id=?1", params![session,status,now])?;
        Ok(())
    }
    pub fn status(&self) -> Result<Value> {
        let session = self.0.query_row(
            "SELECT id,status,requested_status,heartbeat_at,synthetic FROM monitoring_sessions ORDER BY rowid DESC LIMIT 1", [],
            |r| Ok(json!({"session_id":r.get::<_,String>(0)?,"status":r.get::<_,String>(1)?,
                "requested_status":r.get::<_,String>(2)?,"heartbeat_at":r.get::<_,String>(3)?,"synthetic":r.get::<_,bool>(4)?})),
        ).optional()?;
        let (pending, failed, success): (i64,i64,i64) = self.0.query_row(
            "SELECT COUNT(CASE WHEN status='pending' THEN 1 END), COUNT(CASE WHEN status='failed' THEN 1 END), COUNT(CASE WHEN status='success' THEN 1 END) FROM sync_queue", [],
            |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
        Ok(json!({"latest_session":session,"queue":{"pending":pending,"failed":failed,"success":success}}))
    }
    pub fn record(&mut self, event: &Event, apps: &BTreeMap<String,u64>, synthetic: bool, enqueue: bool) -> Result<()> {
        let tx = self.0.transaction()?;
        let actual: bool = tx.query_row("SELECT synthetic FROM monitoring_sessions WHERE id=?1", [&event.session_id], |r| r.get(0))?;
        if actual != synthetic { bail!("Session and event collection modes do not match"); }
        let a = &event.data;
        let inserted = tx.execute(
            "INSERT INTO activity_summaries VALUES(?1,?2,?3,?4,?5,?6,?7) ON CONFLICT(id) DO NOTHING",
            params![event.event_id,event.session_id,event.timestamp,a.active_seconds,a.idle_seconds,a.keyboard_activity_count,a.mouse_activity_count])?;
        if inserted == 1 {
            for (app,duration) in apps.iter().filter(|(_,v)| **v>0) {
                tx.execute("INSERT INTO application_usage VALUES(?1,?2,?3,?4,?5)",params![id(),event.session_id,event.event_id,app,duration])?;
            }
            if a.idle_seconds>0 {
                tx.execute("INSERT INTO idle_periods VALUES(?1,?2,?3,?4,?5)",params![id(),event.session_id,event.event_id,a.idle_seconds,event.timestamp])?;
            }
            if enqueue {
                tx.execute("INSERT INTO sync_queue(id,payload,synthetic) VALUES(?1,?2,?3)",params![event.event_id,serde_json::to_string(event)?,synthetic])?;
            }
        }
        tx.commit()?;
        Ok(())
    }
    pub fn due(&self, allow_real: bool) -> Result<Option<Pending>> {
        Ok(self.0.query_row(
            "SELECT id,payload,attempts FROM sync_queue WHERE status IN ('pending','failed') AND next_retry_at<=?1 AND (synthetic=1 OR ?2=1) ORDER BY next_retry_at,rowid LIMIT 1",
            params![Utc::now().timestamp(),allow_real],
            |r| Ok(Pending {id:r.get(0)?,payload:r.get(1)?,attempts:r.get(2)?})
        ).optional()?)
    }
    pub fn acknowledge(&mut self, pending: &Pending, http: Option<u16>, error: Option<&str>) -> Result<()> {
        let success = http.is_some_and(|s|(200..300).contains(&s)) && error.is_none();
        let now = timestamp();
        let attempts = pending.attempts.saturating_add(1);
        let delay = (5_i64 * (1_i64 << attempts.saturating_sub(1).min(10))).min(3600);
        let tx = self.0.transaction()?;
        let changed=tx.execute(
            "UPDATE sync_queue SET status=?2,attempts=?3,next_retry_at=?4,last_error=?5,synced_at=?6 WHERE id=?1 AND status!='success'",
            params![pending.id,if success {"success"} else {"failed"},attempts,
            if success {0} else {Utc::now().timestamp()+delay},error,if success {Some(&now)} else {None}])?;
        if changed!=1 { bail!("Queue record no longer pending"); }
        tx.execute("INSERT INTO sync_logs VALUES(?1,?2,?3,?4,?5,?6)",params![id(),pending.id,now,http,success,error])?;
        tx.commit()?;
        Ok(())
    }

    pub fn export(&mut self, path: &Path) -> Result<()> {
        let tx = self.0.transaction()?;
        let mut output=serde_json::Map::new();
        for table in ["monitoring_sessions","activity_summaries","application_usage","idle_periods","sync_queue","sync_logs","settings"] {
            let mut statement=tx.prepare(&format!("SELECT * FROM {table}"))?;
            let names: Vec<String>=statement.column_names().iter().map(|s|s.to_string()).collect();
            let rows=statement.query_map([],|r| {
                let mut object=serde_json::Map::new();
                for (i,name) in names.iter().enumerate() {
                    let value=match r.get_ref(i)? {
                        ValueRef::Null=>Value::Null,
                        ValueRef::Integer(v)=>json!(v),
                        ValueRef::Real(v)=>json!(v),
                        ValueRef::Text(v)=>json!(String::from_utf8_lossy(v)),
                        ValueRef::Blob(_)=>Value::Null,
                    };
                    object.insert(name.clone(),value);
                }
                Ok(Value::Object(object))
            })?.collect::<rusqlite::Result<Vec<_>>>()?;
            output.insert(table.into(),json!(rows));
        }
        tx.commit()?;
        let file=OpenOptions::new().create_new(true).write(true).open(path)
            .context("Export path must not already exist")?;
        serde_json::to_writer_pretty(file,&output)?;
        Ok(())
    }
}

pub fn open_config(c:&Config)->Result<Database> { Database::open(&c.database_path) }
