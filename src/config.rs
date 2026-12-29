use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::{fs, path::{Path, PathBuf}};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub webhook_url: String,
    pub sync_interval_seconds: u64,
    pub collection_interval_seconds: u64,
    pub idle_threshold_seconds: u64,
    pub database_path: PathBuf,
    pub log_path: PathBuf,
    pub application_tracking_enabled: bool,
    pub monitoring_enabled: bool,
    pub sync_real_activity: bool,
    pub allowed_work_applications: Vec<String>,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            webhook_url: String::new(), sync_interval_seconds: 60,
            collection_interval_seconds: 15, idle_threshold_seconds: 60,
            database_path: "data/monitor.sqlite3".into(), log_path: "data/monitor.log".into(),
            application_tracking_enabled: true, monitoring_enabled: true,
            sync_real_activity: false, allowed_work_applications: Vec::new(),
        }
    }
}
impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        if !path.exists() {
            if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                fs::create_dir_all(parent)?;
            }
            // Do not overwrite an existing file during simultaneous startup.
            match fs::OpenOptions::new().create_new(true).write(true).open(path) {
                Ok(mut file) => {
                    use std::io::Write;
                    file.write_all(include_bytes!("../config.example.toml"))?;
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e.into()),
            }
        }
        let mut c: Config = toml::from_str(&fs::read_to_string(path)?)
            .context("Invalid TOML configuration")?;
        let dir = path.parent().unwrap_or(Path::new("."));
        c.apply_dotenv(&dir.join(".env"))?;
        // Explicit process environment has highest priority, then .env, then TOML.
        for key in ["WEBHOOK_URL", "SYNC_INTERVAL_SECONDS"] {
            match std::env::var(key) {
                Ok(value) => c.apply_env_value(key, &value)?,
                Err(std::env::VarError::NotPresent) => {}
                Err(std::env::VarError::NotUnicode(_)) => bail!("Invalid Unicode in {key}"),
            }
        }
        if c.database_path.is_relative() { c.database_path = dir.join(&c.database_path); }
        if c.log_path.is_relative() { c.log_path = dir.join(&c.log_path); }
        if !(1..=3600).contains(&c.collection_interval_seconds) ||
           !(1..=86400).contains(&c.sync_interval_seconds) ||
           !(1..=86400).contains(&c.idle_threshold_seconds) {
            bail!("Invalid interval: collection 1–3600, sync and idle threshold 1–86400 seconds");
        }
        for app in &mut c.allowed_work_applications {
            *app = app.trim().to_ascii_lowercase();
            if !app.ends_with(".exe") || app.contains(['/', '\\', ':']) {
                bail!("Use only an executable basename, e.g. notepad.exe");
            }
        }
        c.validate_endpoint()?;
        Ok(c)
    }
    fn apply_env_value(&mut self, key: &str, value: &str) -> Result<()> {
        match key {
            "WEBHOOK_URL" => self.webhook_url = value.trim().to_owned(),
            "SYNC_INTERVAL_SECONDS" => {
                self.sync_interval_seconds = value.trim().parse()
                    .context("SYNC_INTERVAL_SECONDS must be a whole number")?;
            }
            _ => {}
        }
        Ok(())
    }
    fn apply_dotenv(&mut self, path: &Path) -> Result<()> {
        if !path.exists() { return Ok(()); }
        // Read the selected file without mutating process-global variables.
        // Do not include raw dotenv lines in errors: a webhook URL is a secret.
        let values = dotenvy::from_path_iter(path)
            .map_err(|_| anyhow::anyhow!("Could not open .env configuration"))?;
        for item in values {
            let (key, value) = item
                .map_err(|_| anyhow::anyhow!("Invalid .env configuration"))?;
            self.apply_env_value(&key, &value)?;
        }
        Ok(())
    }
    pub fn validate_endpoint(&self) -> Result<Option<reqwest::Url>> {
        if self.webhook_url.trim().is_empty() { return Ok(None); }
        let url = reqwest::Url::parse(&self.webhook_url).context("Invalid webhook URL")?;
        let host = url.host_str().unwrap_or("");
        let loopback = matches!(host, "localhost" | "127.0.0.1" | "[::1]" | "::1");
        if url.scheme() != "https" && !(url.scheme() == "http" && loopback) {
            bail!("Webhook requires HTTPS (HTTP is permitted only for local tests)");
        }
        if !url.username().is_empty() || url.password().is_some() || url.fragment().is_some() {
            bail!("Webhook credentials and fragments are not supported");
        }
        Ok(Some(url))
    }
    pub fn can_send_real(&self) -> bool {
        // Only synthetic data on this demo's public inspection endpoint.
        self.sync_real_activity && self.validate_endpoint().ok().flatten().is_some_and(|u| {
            let host = u.host_str().unwrap_or("").trim_end_matches('.');
            host != "webhook.site" && !host.ends_with(".webhook.site")
        })
    }
}
pub fn default_path() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let portable = dir.join("config.toml");
            if portable.is_file() || dir.join(".env").is_file() { return portable; }
        }
    }
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
        .join("EmployeeMonitor").join("config.toml")
}

#[cfg(test)]
mod env_tests {
    use super::*;

    #[test]
    fn dotenv_overrides_toml_values_without_enabling_real_sync() {
        let dir = std::env::temp_dir().join(format!("monitor-env-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let env_path = dir.join(".env");
        fs::write(&env_path, "WEBHOOK_URL=https://webhook.site/example\nSYNC_INTERVAL_SECONDS=5\nUNRELATED=value\n").unwrap();
        let mut config = Config::default();
        config.webhook_url = "https://example.invalid/old".into();
        config.apply_dotenv(&env_path).unwrap();
        assert_eq!(config.webhook_url, "https://webhook.site/example");
        assert_eq!(config.sync_interval_seconds, 5);
        assert!(!config.can_send_real());
        config.sync_real_activity = true;
        assert!(!config.can_send_real());
        config.apply_env_value("WEBHOOK_URL", "").unwrap();
        assert!(config.validate_endpoint().unwrap().is_none());
        assert!(config.apply_env_value("SYNC_INTERVAL_SECONDS", "oops").is_err());
        fs::remove_dir_all(&dir).unwrap();
    }
}
