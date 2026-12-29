use chrono::{SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub fn id() -> String { Uuid::new_v4().to_string() }
pub fn timestamp() -> String { Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true) }

#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Activity {
    pub active_seconds: u64,
    pub idle_seconds: u64,
    pub keyboard_activity_count: u64,
    pub mouse_activity_count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Event {
    pub event_id: String,
    pub device_id: String,
    pub session_id: String,
    pub event_type: String,
    pub timestamp: String,
    pub data: Activity,
}
impl Event {
    pub fn new(device: &str, session: &str, data: Activity) -> Self {
        Self { event_id: id(), device_id: device.into(), session_id: session.into(),
            event_type: "activity_summary".into(), timestamp: timestamp(), data }
    }
}
