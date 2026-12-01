use bson::{Document, to_document};
use futures::TryStreamExt;
use mongodb::options::{ReplaceOptions, ReturnDocument};
use revolt_models::v0::{
    CalendarEvent, CalendarPrefs, CalendarRsvp, CalendarRsvpKey, CalendarSettings, CalendarVote,
};
use revolt_result::Result;

use crate::{CalendarReminder, MongoDb};

use super::AbstractCalendar;

static EVENTS: &str = "calendar_events";
static RSVPS: &str = "calendar_rsvps";
static SETTINGS: &str = "calendar_settings";
static VOTES: &str = "calendar_votes";
static PREFS: &str = "calendar_prefs";
static REMINDERS: &str = "calendar_reminders";

/// Match an RSVP by its whole `_id`. Upserts need the exact id; matching
/// `_id.event` and `_id.user` separately fails ("must be exactly specified").
fn rsvp_id(key: &CalendarRsvpKey) -> Document {
    doc! { "_id": { "event": &key.event, "user": &key.user } }
}

impl MongoDb {
    async fn replace_upsert<T: serde::Serialize>(
        &self,
        collection: &'static str,
        filter: Document,
        value: &T,
    ) -> Result<()> {
        let document =
            to_document(value).map_err(|_| create_database_error!("to_document", collection))?;
        self.col::<Document>(collection)
            .replace_one(filter, document)
            .with_options(ReplaceOptions::builder().upsert(true).build())
            .await
            .map(|_| ())
            .map_err(|_| create_database_error!("replace_one", collection))
    }
}

#[async_trait]
impl AbstractCalendar for MongoDb {
    async fn insert_calendar_event(&self, event: &CalendarEvent) -> Result<()> {
        query!(self, insert_one, EVENTS, event).map(|_| ())
    }

    async fn fetch_calendar_event(&self, id: &str) -> Result<CalendarEvent> {
        query!(self, find_one_by_id, EVENTS, id)?.ok_or_else(|| create_error!(NotFound))
    }

    async fn fetch_calendar_events(
        &self,
        server: &str,
        from: Option<i64>,
        to: Option<i64>,
    ) -> Result<Vec<CalendarEvent>> {
        let mut dated = vec![];
        if let Some(to) = to {
            dated.push(doc! { "start": { "$lt": to } });
        }
        if let Some(from) = from {
            dated.push(doc! { "$or": [
                { "end": { "$gte": from } },
                { "end": null, "start": { "$gte": from } },
            ] });
        }
        if dated.is_empty() {
            dated.push(doc! {});
        }

        self.col::<CalendarEvent>(EVENTS)
            .find(doc! {
                "server": server,
                "$or": [
                    { "start": null },
                    { "$and": dated },
                ],
            })
            .sort(doc! { "start": 1 })
            .await
            .map_err(|_| create_database_error!("find", EVENTS))?
            .try_collect()
            .await
            .map_err(|_| create_database_error!("collect", EVENTS))
    }

    async fn update_calendar_event(&self, event: &CalendarEvent) -> Result<()> {
        self.replace_upsert(EVENTS, doc! { "_id": &event.id }, event)
            .await
    }

    async fn delete_calendar_event(&self, id: &str) -> Result<()> {
        self.col::<Document>(RSVPS)
            .delete_many(doc! { "_id.event": id })
            .await
            .map_err(|_| create_database_error!("delete_many", RSVPS))?;
        self.col::<Document>(VOTES)
            .delete_many(doc! { "_id.event": id })
            .await
            .map_err(|_| create_database_error!("delete_many", VOTES))?;
        self.col::<Document>(REMINDERS)
            .delete_many(doc! { "event": id })
            .await
            .map_err(|_| create_database_error!("delete_many", REMINDERS))?;
        query!(self, delete_one_by_id, EVENTS, id).map(|_| ())
    }

    async fn set_calendar_rsvp(&self, rsvp: &CalendarRsvp) -> Result<()> {
        self.replace_upsert(RSVPS, rsvp_id(&rsvp.id), rsvp).await
    }

    async fn delete_calendar_rsvp(&self, key: &CalendarRsvpKey) -> Result<()> {
        self.col::<Document>(RSVPS)
            .delete_one(rsvp_id(key))
            .await
            .map(|_| ())
            .map_err(|_| create_database_error!("delete_one", RSVPS))
    }

    async fn fetch_calendar_rsvps(&self, events: &[String]) -> Result<Vec<CalendarRsvp>> {
        if events.is_empty() {
            return Ok(vec![]);
        }

        query!(self, find, RSVPS, doc! { "_id.event": { "$in": events } })
    }

    async fn set_calendar_vote(&self, vote: &CalendarVote) -> Result<()> {
        self.replace_upsert(VOTES, rsvp_id(&vote.id), vote).await
    }

    async fn delete_calendar_vote(&self, key: &CalendarRsvpKey) -> Result<()> {
        self.col::<Document>(VOTES)
            .delete_one(rsvp_id(key))
            .await
            .map(|_| ())
            .map_err(|_| create_database_error!("delete_one", VOTES))
    }

    async fn fetch_calendar_votes(&self, events: &[String]) -> Result<Vec<CalendarVote>> {
        if events.is_empty() {
            return Ok(vec![]);
        }

        query!(self, find, VOTES, doc! { "_id.event": { "$in": events } })
    }

    async fn fetch_calendar_proposals(&self, servers: &[String]) -> Result<Vec<CalendarEvent>> {
        if servers.is_empty() {
            return Ok(vec![]);
        }

        query!(
            self,
            find,
            EVENTS,
            doc! { "server": { "$in": servers }, "status": "proposed" }
        )
    }

    async fn fetch_calendar_settings(&self, server: &str) -> Result<CalendarSettings> {
        Ok(
            query!(self, find_one_by_id, SETTINGS, server)?.unwrap_or_else(|| CalendarSettings {
                server: server.to_string(),
                ..Default::default()
            }),
        )
    }

    async fn set_calendar_settings(&self, settings: &CalendarSettings) -> Result<()> {
        self.replace_upsert(SETTINGS, doc! { "_id": &settings.server }, settings)
            .await
    }

    async fn fetch_calendar_prefs(&self, user: &str) -> Result<CalendarPrefs> {
        Ok(query!(self, find_one_by_id, PREFS, user)?
            .unwrap_or_else(|| CalendarPrefs::defaults(user)))
    }

    async fn fetch_calendar_prefs_many(&self, users: &[String]) -> Result<Vec<CalendarPrefs>> {
        if users.is_empty() {
            return Ok(vec![]);
        }

        query!(self, find, PREFS, doc! { "_id": { "$in": users } })
    }

    async fn set_calendar_prefs(&self, prefs: &CalendarPrefs) -> Result<()> {
        self.replace_upsert(PREFS, doc! { "_id": &prefs.user }, prefs)
            .await
    }

    async fn insert_calendar_reminders(&self, reminders: &[CalendarReminder]) -> Result<()> {
        for reminder in reminders {
            let document = to_document(reminder)
                .map_err(|_| create_database_error!("to_document", REMINDERS))?;
            self.col::<Document>(REMINDERS)
                .update_one(
                    doc! { "_id": &reminder.id },
                    doc! { "$setOnInsert": document },
                )
                .upsert(true)
                .await
                .map_err(|_| create_database_error!("update_one", REMINDERS))?;
        }
        Ok(())
    }

    async fn fetch_calendar_reminders(&self, event: &str) -> Result<Vec<CalendarReminder>> {
        self.col::<CalendarReminder>(REMINDERS)
            .find(doc! { "event": event })
            .sort(doc! { "fire_at": 1 })
            .await
            .map_err(|_| create_database_error!("find", REMINDERS))?
            .try_collect()
            .await
            .map_err(|_| create_database_error!("collect", REMINDERS))
    }

    async fn delete_pending_calendar_reminders(
        &self,
        event: &str,
        user: Option<&str>,
    ) -> Result<()> {
        let mut filter = doc! { "event": event, "state": "pending" };
        if let Some(user) = user {
            filter.insert("user", user);
        }

        self.col::<Document>(REMINDERS)
            .delete_many(filter)
            .await
            .map(|_| ())
            .map_err(|_| create_database_error!("delete_many", REMINDERS))
    }

    async fn claim_calendar_reminder(&self, now: i64) -> Result<Option<CalendarReminder>> {
        self.col::<CalendarReminder>(REMINDERS)
            .find_one_and_update(
                doc! { "state": "pending", "fire_at": { "$lte": now } },
                doc! { "$set": { "state": "sent" } },
            )
            .sort(doc! { "fire_at": 1 })
            .return_document(ReturnDocument::After)
            .await
            .map_err(|_| create_database_error!("find_one_and_update", REMINDERS))
    }

    async fn skip_calendar_reminder(&self, id: &str) -> Result<()> {
        self.col::<Document>(REMINDERS)
            .update_one(doc! { "_id": id }, doc! { "$set": { "state": "skipped" } })
            .await
            .map(|_| ())
            .map_err(|_| create_database_error!("update_one", REMINDERS))
    }

    async fn delete_old_calendar_reminders(&self, before: i64) -> Result<u64> {
        self.col::<Document>(REMINDERS)
            .delete_many(doc! { "state": { "$ne": "pending" }, "fire_at": { "$lt": before } })
            .await
            .map(|result| result.deleted_count)
            .map_err(|_| create_database_error!("delete_many", REMINDERS))
    }
}
