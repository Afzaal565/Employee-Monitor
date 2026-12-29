use crate::{config::Config, database::{lock, Database}};
use anyhow::Result;
use std::time::Duration;

#[derive(Debug, Default)]
pub struct SyncReport {
    pub sent: usize,
    pub failed: usize,
    pub offline: bool,
}

pub async fn sync_once(config: &Config, db: &mut Database, limit: usize) -> Result<SyncReport> {
    let mut report = SyncReport::default();
    let Some(url) = config.validate_endpoint()? else {
        report.offline = true;
        return Ok(report);
    };
    let _guard = lock(&config.database_path,"sync")?;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .connect_timeout(Duration::from_secs(4))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    for _ in 0..limit {
        let Some(record)=db.due(config.can_send_real())? else {break};
        // Stable event_id and HTTP idempotency key on every retry.
        let response=client.post(url.clone())
            .header("Content-Type","application/json")
            .header("Idempotency-Key",&record.id)
            .body(record.payload.clone()).send().await;
        match response {
            Ok(r) => {
                let status=r.status();
                if status.is_success() {
                    db.acknowledge(&record,Some(status.as_u16()),None)?;
                    report.sent+=1;
                    tracing::info!(event_id=%record.id,http_status=status.as_u16(),"Synchronized");
                } else {
                    let error=format!("HTTP {}",status.as_u16());
                    db.acknowledge(&record,Some(status.as_u16()),Some(&error))?;
                    report.failed+=1;
                    tracing::warn!(event_id=%record.id,http_status=status.as_u16(),"HTTP failure; retry queued");
                    break;
                }
            }
            Err(e) => {
                // Never log the receiver URL or its potentially sensitive token.
                let error=if e.is_timeout() {"Request timed out"} else if e.is_connect() {"Connection failed"} else {"HTTP request failed"};
                db.acknowledge(&record,None,Some(error))?;
                report.failed+=1;
                tracing::warn!(event_id=%record.id,error,"Offline or failed; retry queued");
                break;
            }
        }
    }
    Ok(report)
}
