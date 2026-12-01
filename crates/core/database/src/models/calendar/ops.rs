use revolt_models::v0::{
    CalendarEvent, CalendarPrefs, CalendarRsvp, CalendarRsvpKey, CalendarSettings, CalendarVote,
};
use revolt_result::Result;

use crate::CalendarReminder;

#[cfg(feature = "mongodb")]
mod mongodb;
mod reference;

#[async_trait]
pub trait AbstractCalendar: Sync + Send {
    /// Save a new event
    async fn insert_calendar_event(&self, event: &CalendarEvent) -> Result<()>;

    /// Fetch an event, or NotFound
    async fn fetch_calendar_event(&self, id: &str) -> Result<CalendarEvent>;

    /// A server's events in `[from, to)`, plus every event without a date
    async fn fetch_calendar_events(
        &self,
        server: &str,
        from: Option<i64>,
        to: Option<i64>,
    ) -> Result<Vec<CalendarEvent>>;

    /// Replace a stored event
    async fn update_calendar_event(&self, event: &CalendarEvent) -> Result<()>;

    /// Delete an event with its RSVPs, votes and reminders
    async fn delete_calendar_event(&self, id: &str) -> Result<()>;

    /// Create or replace an RSVP
    async fn set_calendar_rsvp(&self, rsvp: &CalendarRsvp) -> Result<()>;

    /// Delete an RSVP
    async fn delete_calendar_rsvp(&self, key: &CalendarRsvpKey) -> Result<()>;

    /// Every RSVP to the given events
    async fn fetch_calendar_rsvps(&self, events: &[String]) -> Result<Vec<CalendarRsvp>>;

    /// Create or replace a vote
    async fn set_calendar_vote(&self, vote: &CalendarVote) -> Result<()>;

    /// Delete a vote
    async fn delete_calendar_vote(&self, key: &CalendarRsvpKey) -> Result<()>;

    /// Every vote on the given events
    async fn fetch_calendar_votes(&self, events: &[String]) -> Result<Vec<CalendarVote>>;

    /// Proposals on any of the given servers
    async fn fetch_calendar_proposals(&self, servers: &[String]) -> Result<Vec<CalendarEvent>>;

    /// A server's calendar settings (defaults if never set)
    async fn fetch_calendar_settings(&self, server: &str) -> Result<CalendarSettings>;

    /// Replace a server's calendar settings
    async fn set_calendar_settings(&self, settings: &CalendarSettings) -> Result<()>;

    /// A user's calendar prefs (defaults if never set)
    async fn fetch_calendar_prefs(&self, user: &str) -> Result<CalendarPrefs>;

    /// Stored calendar prefs of any of the given users
    async fn fetch_calendar_prefs_many(&self, users: &[String]) -> Result<Vec<CalendarPrefs>>;

    /// Replace a user's calendar prefs
    async fn set_calendar_prefs(&self, prefs: &CalendarPrefs) -> Result<()>;

    /// Store reminders, leaving any that already exist (sent ones included)
    /// as they are
    async fn insert_calendar_reminders(&self, reminders: &[CalendarReminder]) -> Result<()>;

    /// Every stored reminder for an event, earliest first
    async fn fetch_calendar_reminders(&self, event: &str) -> Result<Vec<CalendarReminder>>;

    /// Delete an event's pending reminders: one user's, or all of them
    async fn delete_pending_calendar_reminders(
        &self,
        event: &str,
        user: Option<&str>,
    ) -> Result<()>;

    /// Take the earliest pending reminder due by `now`, marking it sent, so
    /// no one else takes it
    async fn claim_calendar_reminder(&self, now: i64) -> Result<Option<CalendarReminder>>;

    /// Mark a claimed reminder as not sent after all
    async fn skip_calendar_reminder(&self, id: &str) -> Result<()>;

    /// Delete sent and skipped reminders due before `before`
    async fn delete_old_calendar_reminders(&self, before: i64) -> Result<u64>;
}
