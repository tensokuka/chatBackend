use revolt_models::v0::{CalendarEvent, CalendarRsvp, CalendarRsvpKey, CalendarSettings};
use revolt_result::Result;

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

    /// Delete an event and its RSVPs
    async fn delete_calendar_event(&self, id: &str) -> Result<()>;

    /// Create or replace an RSVP
    async fn set_calendar_rsvp(&self, rsvp: &CalendarRsvp) -> Result<()>;

    /// Delete an RSVP
    async fn delete_calendar_rsvp(&self, key: &CalendarRsvpKey) -> Result<()>;

    /// Every RSVP to the given events
    async fn fetch_calendar_rsvps(&self, events: &[String]) -> Result<Vec<CalendarRsvp>>;

    /// A server's calendar settings (defaults if never set)
    async fn fetch_calendar_settings(&self, server: &str) -> Result<CalendarSettings>;

    /// Replace a server's calendar settings
    async fn set_calendar_settings(&self, settings: &CalendarSettings) -> Result<()>;
}
