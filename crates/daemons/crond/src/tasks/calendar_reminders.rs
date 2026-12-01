use std::time::Duration;

use revolt_config::config;
use revolt_database::{AMQP, Database, now_ms, prepare_calendar_reminder, send_calendar_pushes};
use revolt_result::Result;
use tokio::time::sleep;

/// How often due reminders are looked for
const POLL: Duration = Duration::from_secs(30);

/// How long sent and skipped reminders are kept
const KEEP_MS: i64 = 30 * 24 * 60 * 60 * 1000;

/// Send calendar reminders as they come due. Each one is claimed before it's
/// sent, so several crond instances (or a restart) never send one twice.
pub async fn task(db: Database, amqp: AMQP) -> Result<()> {
    let mut last_cleanup = 0;

    loop {
        let now = now_ms();
        let app = config().await.hosts.app;

        let mut sent = 0;
        let mut skipped = 0;
        while let Some(job) = db.claim_calendar_reminder(now).await? {
            match prepare_calendar_reminder(&db, &job, &app, now).await {
                Ok(pushes) if !pushes.is_empty() => {
                    send_calendar_pushes(&amqp, pushes).await;
                    sent += 1;
                }
                Ok(_) => {
                    db.skip_calendar_reminder(&job.id).await?;
                    skipped += 1;
                }
                Err(error) => {
                    log::error!("calendar reminder {} failed: {error:?}", job.id);
                    db.skip_calendar_reminder(&job.id).await?;
                }
            }
        }
        if sent + skipped > 0 {
            log::info!("Calendar reminders: {sent} sent, {skipped} no longer wanted");
        }

        if now - last_cleanup > 60 * 60 * 1000 {
            let deleted = db.delete_old_calendar_reminders(now - KEEP_MS).await?;
            if deleted > 0 {
                log::info!("Deleted {deleted} old calendar reminders");
            }
            last_cleanup = now;
        }

        sleep(POLL).await;
    }
}
