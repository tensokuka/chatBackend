#[cfg(feature = "validator")]
use validator::Validate;

#[cfg(feature = "rocket")]
use rocket::FromForm;

auto_derived!(
    /// Where an event is in its life
    #[derive(Copy, Default)]
    #[serde(rename_all = "lowercase")]
    pub enum CalendarEventStatus {
        /// Dates are still being voted on
        Proposed,
        /// The date is set
        #[default]
        Confirmed,
        /// Called off
        Cancelled,
    }

    /// Where an event happens
    #[cfg_attr(feature = "validator", derive(Validate))]
    pub struct CalendarLocation {
        /// Place name, e.g. "Ana's place"
        #[cfg_attr(feature = "validator", validate(length(min = 1, max = 100)))]
        pub name: String,
        /// Street address
        #[serde(skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "validator", validate(length(min = 1, max = 200)))]
        pub address: Option<String>,
        /// Link, e.g. a maps or venue page
        #[serde(skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "validator", validate(length(min = 1, max = 500)))]
        pub url: Option<String>,
    }

    /// A candidate date on a proposed event
    pub struct CalendarSlot {
        /// Slot id
        pub id: String,
        /// Start, in Unix milliseconds
        pub start: i64,
        /// End, in Unix milliseconds
        #[serde(skip_serializing_if = "Option::is_none")]
        pub end: Option<i64>,
    }

    /// An event on a server's calendar
    ///
    /// Times are Unix milliseconds. All-day events store midnight UTC of their
    /// dates, and clients show them in UTC so they never shift a day.
    pub struct CalendarEvent {
        /// Event id
        #[serde(rename = "_id")]
        pub id: String,
        /// Server whose calendar it's on
        pub server: String,
        /// User who created it
        pub creator: String,
        /// Users who can manage it besides the creator
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        pub co_hosts: Vec<String>,
        /// Title
        pub title: String,
        /// Description (markdown)
        #[serde(default, skip_serializing_if = "String::is_empty")]
        pub description: String,
        /// Where
        #[serde(skip_serializing_if = "Option::is_none")]
        pub location: Option<CalendarLocation>,
        /// IANA timezone the event was planned in
        pub timezone: String,
        /// Whether it lasts whole days
        #[serde(default)]
        pub all_day: bool,
        /// Lifecycle state
        #[serde(default)]
        pub status: CalendarEventStatus,
        /// Candidate dates, while proposed
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        pub slots: Vec<CalendarSlot>,
        /// Start, once the date is set
        #[serde(skip_serializing_if = "Option::is_none")]
        pub start: Option<i64>,
        /// End, if known
        #[serde(skip_serializing_if = "Option::is_none")]
        pub end: Option<i64>,
        /// Most people who can come, guests included
        #[serde(skip_serializing_if = "Option::is_none")]
        pub capacity: Option<u16>,
        /// Whether people may bring guests
        #[serde(default)]
        pub allow_guests: bool,
        /// Bumped whenever the time or place changes
        #[serde(default)]
        pub sequence: u32,
        /// Created, in Unix milliseconds
        pub created_at: i64,
        /// Last edited, in Unix milliseconds
        pub updated_at: i64,
    }

    /// Whether someone is coming
    #[derive(Copy)]
    #[serde(rename_all = "lowercase")]
    pub enum CalendarRsvpStatus {
        Going,
        Maybe,
        Declined,
    }

    /// Identifies one user's RSVP to one event
    #[derive(Hash)]
    pub struct CalendarRsvpKey {
        /// Event id
        pub event: String,
        /// User id
        pub user: String,
    }

    /// One user's answer to an event
    pub struct CalendarRsvp {
        /// Event and user
        #[serde(rename = "_id")]
        pub id: CalendarRsvpKey,
        /// Answer
        pub status: CalendarRsvpStatus,
        /// Extra people they're bringing
        #[serde(default)]
        pub guests: u8,
        /// Short note
        #[serde(default, skip_serializing_if = "String::is_empty")]
        pub note: String,
        /// When they last answered, in Unix milliseconds
        pub updated_at: i64,
    }

    /// A server's calendar settings
    #[derive(Default)]
    pub struct CalendarSettings {
        /// Server id
        #[serde(rename = "_id")]
        pub server: String,
        /// Channel event announcements are posted in
        #[serde(skip_serializing_if = "Option::is_none")]
        pub events_channel: Option<String>,
    }

    /// Events and everyone's answers to them
    pub struct CalendarEventsResponse {
        pub events: Vec<CalendarEvent>,
        pub rsvps: Vec<CalendarRsvp>,
    }

    /// One event and everyone's answers to it
    pub struct CalendarEventResponse {
        pub event: CalendarEvent,
        pub rsvps: Vec<CalendarRsvp>,
    }

    /// Which events to list
    #[cfg_attr(feature = "rocket", derive(FromForm))]
    pub struct OptionsListCalendarEvents {
        /// Server whose calendar to read
        pub server: String,
        /// Only events ending at or after this time (Unix ms)
        pub from: Option<i64>,
        /// Only events starting before this time (Unix ms)
        pub to: Option<i64>,
    }

    /// New event
    #[cfg_attr(feature = "validator", derive(Validate))]
    pub struct DataCreateCalendarEvent {
        /// Server whose calendar it goes on
        pub server: String,
        #[cfg_attr(feature = "validator", validate(length(min = 1, max = 100)))]
        pub title: String,
        #[cfg_attr(feature = "validator", validate(length(max = 2000)))]
        #[serde(default)]
        pub description: String,
        #[cfg_attr(feature = "validator", validate)]
        pub location: Option<CalendarLocation>,
        #[cfg_attr(feature = "validator", validate(length(min = 1, max = 64)))]
        pub timezone: String,
        #[serde(default)]
        pub all_day: bool,
        pub start: i64,
        pub end: Option<i64>,
        pub capacity: Option<u16>,
        #[serde(default)]
        pub allow_guests: bool,
        #[cfg_attr(feature = "validator", validate(length(max = 10)))]
        #[serde(default)]
        pub co_hosts: Vec<String>,
    }

    /// Optional fields that can be cleared from an event
    #[derive(Copy)]
    pub enum FieldsCalendarEvent {
        Description,
        Location,
        End,
        Capacity,
    }

    /// Changes to an event
    #[cfg_attr(feature = "validator", derive(Validate))]
    #[derive(Default)]
    pub struct DataEditCalendarEvent {
        #[cfg_attr(feature = "validator", validate(length(min = 1, max = 100)))]
        pub title: Option<String>,
        #[cfg_attr(feature = "validator", validate(length(max = 2000)))]
        pub description: Option<String>,
        #[cfg_attr(feature = "validator", validate)]
        pub location: Option<CalendarLocation>,
        #[cfg_attr(feature = "validator", validate(length(min = 1, max = 64)))]
        pub timezone: Option<String>,
        pub all_day: Option<bool>,
        pub start: Option<i64>,
        pub end: Option<i64>,
        pub capacity: Option<u16>,
        pub allow_guests: Option<bool>,
        #[cfg_attr(feature = "validator", validate(length(max = 10)))]
        pub co_hosts: Option<Vec<String>>,
        /// Fields to clear
        #[serde(default)]
        pub remove: Vec<FieldsCalendarEvent>,
    }

    /// An RSVP
    #[cfg_attr(feature = "validator", derive(Validate))]
    pub struct DataCalendarRsvp {
        pub status: CalendarRsvpStatus,
        #[cfg_attr(feature = "validator", validate(range(max = 10)))]
        #[serde(default)]
        pub guests: u8,
        #[cfg_attr(feature = "validator", validate(length(max = 100)))]
        #[serde(default)]
        pub note: String,
    }

    /// New calendar settings; a missing channel clears it
    pub struct DataEditCalendarSettings {
        pub events_channel: Option<String>,
    }
);
