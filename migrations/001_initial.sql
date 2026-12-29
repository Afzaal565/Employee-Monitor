CREATE TABLE IF NOT EXISTS settings (
  key TEXT PRIMARY KEY, value TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS monitoring_sessions (
  id TEXT PRIMARY KEY,
  started_at TEXT NOT NULL,
  ended_at TEXT,
  status TEXT NOT NULL CHECK(status IN ('running','paused','stopped','interrupted')),
  requested_status TEXT NOT NULL CHECK(requested_status IN ('running','paused','stopped')),
  heartbeat_at TEXT NOT NULL,
  synthetic INTEGER NOT NULL CHECK(synthetic IN (0,1))
);
CREATE TABLE IF NOT EXISTS activity_summaries (
  id TEXT PRIMARY KEY,
  session_id TEXT NOT NULL REFERENCES monitoring_sessions(id),
  timestamp TEXT NOT NULL,
  active_seconds INTEGER NOT NULL CHECK(active_seconds >= 0),
  idle_seconds INTEGER NOT NULL CHECK(idle_seconds >= 0),
  keyboard_activity_count INTEGER NOT NULL CHECK(keyboard_activity_count >= 0),
  mouse_activity_count INTEGER NOT NULL CHECK(mouse_activity_count >= 0)
);
CREATE TABLE IF NOT EXISTS application_usage (
  id TEXT PRIMARY KEY,
  session_id TEXT NOT NULL REFERENCES monitoring_sessions(id),
  summary_id TEXT NOT NULL REFERENCES activity_summaries(id),
  application TEXT NOT NULL,
  duration_seconds INTEGER NOT NULL CHECK(duration_seconds > 0),
  UNIQUE(summary_id, application)
);
CREATE TABLE IF NOT EXISTS idle_periods (
  id TEXT PRIMARY KEY,
  session_id TEXT NOT NULL REFERENCES monitoring_sessions(id),
  summary_id TEXT NOT NULL UNIQUE REFERENCES activity_summaries(id),
  duration_seconds INTEGER NOT NULL CHECK(duration_seconds > 0),
  recorded_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS sync_queue (
  id TEXT PRIMARY KEY REFERENCES activity_summaries(id),
  payload TEXT NOT NULL,
  synthetic INTEGER NOT NULL CHECK(synthetic IN (0,1)),
  status TEXT NOT NULL DEFAULT 'pending' CHECK(status IN ('pending','success','failed')),
  attempts INTEGER NOT NULL DEFAULT 0,
  next_retry_at INTEGER NOT NULL DEFAULT 0,
  last_error TEXT,
  synced_at TEXT
);
CREATE INDEX IF NOT EXISTS sync_due ON sync_queue(status, next_retry_at);
CREATE TABLE IF NOT EXISTS sync_logs (
  id TEXT PRIMARY KEY,
  event_id TEXT NOT NULL REFERENCES sync_queue(id),
  attempted_at TEXT NOT NULL,
  http_status INTEGER,
  success INTEGER NOT NULL CHECK(success IN (0,1)),
  error TEXT
);
