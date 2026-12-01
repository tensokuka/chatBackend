use revolt_models::v0::{
    CalendarEvent, CalendarEventStatus, CalendarPrefs, CalendarRsvp, CalendarRsvpKey,
    CalendarSettings, CalendarVote,
};
use revolt_result::Result;

use crate::{CalendarReminder, CalendarReminderState, ReferenceDb, event_in_range};

use super::AbstractCalendar;

#[async_trait]
impl AbstractCalendar for ReferenceDb {
    async fn insert_calendar_event(&self, event: &CalendarEvent) -> Result<()> {
        let mut events = self.calendar_events.lock().await;
        if events.contains_key(&event.id) {
            return Err(create_database_error!("insert", "calendar_events"));
        }
        events.insert(event.id.clone(), event.clone());
        Ok(())
    }

    async fn fetch_calendar_event(&self, id: &str) -> Result<CalendarEvent> {
        self.calendar_events
            .lock()
            .await
            .get(id)
            .cloned()
            .ok_or_else(|| create_error!(NotFound))
    }

    async fn fetch_calendar_events(
        &self,
        server: &str,
        from: Option<i64>,
        to: Option<i64>,
    ) -> Result<Vec<CalendarEvent>> {
        let mut events: Vec<CalendarEvent> = self
            .calendar_events
            .lock()
            .await
            .values()
            .filter(|event| event.server == server && event_in_range(event, from, to))
            .cloned()
            .collect();
        events.sort_by_key(|event| event.start);
        Ok(events)
    }

    async fn update_calendar_event(&self, event: &CalendarEvent) -> Result<()> {
        self.calendar_events
            .lock()
            .await
            .insert(event.id.clone(), event.clone());
        Ok(())
    }

    async fn delete_calendar_event(&self, id: &str) -> Result<()> {
        self.calendar_rsvps
            .lock()
            .await
            .retain(|key, _| key.event != id);
        self.calendar_votes
            .lock()
            .await
            .retain(|key, _| key.event != id);
        self.calendar_reminders
            .lock()
            .await
            .retain(|_, reminder| reminder.event != id);
        self.calendar_events.lock().await.remove(id);
        Ok(())
    }

    async fn set_calendar_rsvp(&self, rsvp: &CalendarRsvp) -> Result<()> {
        self.calendar_rsvps
            .lock()
            .await
            .insert(rsvp.id.clone(), rsvp.clone());
        Ok(())
    }

    async fn delete_calendar_rsvp(&self, key: &CalendarRsvpKey) -> Result<()> {
        self.calendar_rsvps.lock().await.remove(key);
        Ok(())
    }

    async fn fetch_calendar_rsvps(&self, events: &[String]) -> Result<Vec<CalendarRsvp>> {
        Ok(self
            .calendar_rsvps
            .lock()
            .await
            .values()
            .filter(|rsvp| events.contains(&rsvp.id.event))
            .cloned()
            .collect())
    }

    async fn set_calendar_vote(&self, vote: &CalendarVote) -> Result<()> {
        self.calendar_votes
            .lock()
            .await
            .insert(vote.id.clone(), vote.clone());
        Ok(())
    }

    async fn delete_calendar_vote(&self, key: &CalendarRsvpKey) -> Result<()> {
        self.calendar_votes.lock().await.remove(key);
        Ok(())
    }

    async fn fetch_calendar_votes(&self, events: &[String]) -> Result<Vec<CalendarVote>> {
        Ok(self
            .calendar_votes
            .lock()
            .await
            .values()
            .filter(|vote| events.contains(&vote.id.event))
            .cloned()
            .collect())
    }

    async fn fetch_calendar_proposals(&self, servers: &[String]) -> Result<Vec<CalendarEvent>> {
        Ok(self
            .calendar_events
            .lock()
            .await
            .values()
            .filter(|event| {
                event.status == CalendarEventStatus::Proposed && servers.contains(&event.server)
            })
            .cloned()
            .collect())
    }

    async fn fetch_calendar_settings(&self, server: &str) -> Result<CalendarSettings> {
        Ok(self
            .calendar_settings
            .lock()
            .await
            .get(server)
            .cloned()
            .unwrap_or_else(|| CalendarSettings {
                server: server.to_string(),
                ..Default::default()
            }))
    }

    async fn set_calendar_settings(&self, settings: &CalendarSettings) -> Result<()> {
        self.calendar_settings
            .lock()
            .await
            .insert(settings.server.clone(), settings.clone());
        Ok(())
    }

    async fn fetch_calendar_prefs(&self, user: &str) -> Result<CalendarPrefs> {
        Ok(self
            .calendar_prefs
            .lock()
            .await
            .get(user)
            .cloned()
            .unwrap_or_else(|| CalendarPrefs::defaults(user)))
    }

    async fn fetch_calendar_prefs_many(&self, users: &[String]) -> Result<Vec<CalendarPrefs>> {
        Ok(self
            .calendar_prefs
            .lock()
            .await
            .values()
            .filter(|prefs| users.contains(&prefs.user))
            .cloned()
            .collect())
    }

    async fn set_calendar_prefs(&self, prefs: &CalendarPrefs) -> Result<()> {
        self.calendar_prefs
            .lock()
            .await
            .insert(prefs.user.clone(), prefs.clone());
        Ok(())
    }

    async fn insert_calendar_reminders(&self, reminders: &[CalendarReminder]) -> Result<()> {
        let mut stored = self.calendar_reminders.lock().await;
        for reminder in reminders {
            stored
                .entry(reminder.id.clone())
                .or_insert_with(|| reminder.clone());
        }
        Ok(())
    }

    async fn fetch_calendar_reminders(&self, event: &str) -> Result<Vec<CalendarReminder>> {
        let mut reminders: Vec<CalendarReminder> = self
            .calendar_reminders
            .lock()
            .await
            .values()
            .filter(|reminder| reminder.event == event)
            .cloned()
            .collect();
        reminders.sort_by_key(|reminder| reminder.fire_at);
        Ok(reminders)
    }

    async fn delete_pending_calendar_reminders(
        &self,
        event: &str,
        user: Option<&str>,
    ) -> Result<()> {
        self.calendar_reminders.lock().await.retain(|_, reminder| {
            !(reminder.event == event
                && reminder.state == CalendarReminderState::Pending
                && user.is_none_or(|user| reminder.user.as_deref() == Some(user)))
        });
        Ok(())
    }

    async fn claim_calendar_reminder(&self, now: i64) -> Result<Option<CalendarReminder>> {
        let mut stored = self.calendar_reminders.lock().await;
        let due = stored
            .values_mut()
            .filter(|reminder| {
                reminder.state == CalendarReminderState::Pending && reminder.fire_at <= now
            })
            .min_by_key(|reminder| reminder.fire_at);

        Ok(due.map(|reminder| {
            reminder.state = CalendarReminderState::Sent;
            reminder.clone()
        }))
    }

    async fn skip_calendar_reminder(&self, id: &str) -> Result<()> {
        if let Some(reminder) = self.calendar_reminders.lock().await.get_mut(id) {
            reminder.state = CalendarReminderState::Skipped;
        }
        Ok(())
    }

    async fn delete_old_calendar_reminders(&self, before: i64) -> Result<u64> {
        let mut stored = self.calendar_reminders.lock().await;
        let count = stored.len();
        stored.retain(|_, reminder| {
            reminder.state == CalendarReminderState::Pending || reminder.fire_at >= before
        });
        Ok((count - stored.len()) as u64)
    }
}
