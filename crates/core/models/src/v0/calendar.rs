use std::collections::HashMap;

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
        /// Member who suggested it, if not a host
        #[serde(skip_serializing_if = "Option::is_none")]
        pub suggested_by: Option<String>,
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
        /// Whether members may suggest more dates
        #[serde(default)]
        pub allow_suggestions: bool,
        /// When voting closes, in Unix milliseconds
        #[serde(skip_serializing_if = "Option::is_none")]
        pub vote_deadline: Option<i64>,
        /// The candidate date that was picked
        #[serde(skip_serializing_if = "Option::is_none")]
        pub confirmed_slot: Option<String>,
        /// Whether changes are announced in the server's events channel
        #[serde(default)]
        pub announce: bool,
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
        /// Their own reminders for this event, in minutes before it starts,
        /// instead of their defaults; empty turns reminders off
        #[serde(skip_serializing_if = "Option::is_none")]
        pub reminders: Option<Vec<u32>>,
    }

    /// Whether someone can make a candidate date
    #[derive(Copy)]
    #[serde(rename_all = "lowercase")]
    pub enum CalendarVoteChoice {
        Yes,
        /// If need be
        Maybe,
        No,
    }

    /// One user's availability on a proposed event
    pub struct CalendarVote {
        /// Event and user
        #[serde(rename = "_id")]
        pub id: CalendarRsvpKey,
        /// Answer per slot id; empty means they took their vote back
        #[serde(default)]
        pub choices: HashMap<String, CalendarVoteChoice>,
        /// When they last voted, in Unix milliseconds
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
        #[serde(default)]
        pub votes: Vec<CalendarVote>,
    }

    /// One event and everyone's answers to it
    pub struct CalendarEventResponse {
        pub event: CalendarEvent,
        pub rsvps: Vec<CalendarRsvp>,
        #[serde(default)]
        pub votes: Vec<CalendarVote>,
    }

    /// Proposals across the user's servers that still need their vote
    pub struct CalendarSummary {
        pub needs_vote: Vec<String>,
    }

    /// A candidate date
    pub struct DataCalendarSlot {
        pub start: i64,
        pub end: Option<i64>,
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
        /// Fixed start; leave out and give `slots` to let people vote
        pub start: Option<i64>,
        pub end: Option<i64>,
        /// Candidate dates for a proposal
        #[cfg_attr(feature = "validator", validate(length(max = 20)))]
        #[serde(default)]
        pub slots: Vec<DataCalendarSlot>,
        #[serde(default)]
        pub allow_suggestions: bool,
        pub vote_deadline: Option<i64>,
        pub capacity: Option<u16>,
        #[serde(default)]
        pub allow_guests: bool,
        #[cfg_attr(feature = "validator", validate(length(max = 10)))]
        #[serde(default)]
        pub co_hosts: Vec<String>,
        /// Post it in the server's events channel
        #[serde(default)]
        pub announce: bool,
    }

    /// Optional fields that can be cleared from an event
    #[derive(Copy)]
    pub enum FieldsCalendarEvent {
        Description,
        Location,
        End,
        Capacity,
        VoteDeadline,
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
        pub allow_suggestions: Option<bool>,
        pub vote_deadline: Option<i64>,
        pub announce: Option<bool>,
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

    /// Availability on a proposal
    pub struct DataCalendarVote {
        pub choices: HashMap<String, CalendarVoteChoice>,
    }

    /// Pick the date: one of the slots, or a date of the host's choosing
    pub struct DataConfirmCalendarEvent {
        pub slot: Option<String>,
        pub start: Option<i64>,
        pub end: Option<i64>,
    }

    /// A user's reminder and notification settings
    pub struct CalendarPrefs {
        /// User id
        #[serde(rename = "_id")]
        pub user: String,
        /// IANA timezone that times in notifications are written in
        #[serde(skip_serializing_if = "Option::is_none")]
        pub timezone: Option<String>,
        /// Whether times are written with a 12-hour clock
        #[serde(default)]
        pub hour12: bool,
        /// Reminders for events they're going to, in minutes before the start
        pub going: Vec<u32>,
        /// Reminders for events they might go to, in minutes before the start
        pub maybe: Vec<u32>,
        /// Also remind them on the day, at this local time ("HH:MM")
        #[serde(skip_serializing_if = "Option::is_none")]
        pub morning_of: Option<String>,
        /// Notify them when an event they answered is confirmed, moved or
        /// cancelled
        pub changes: bool,
        /// Remind them to vote before voting closes
        pub vote_nudge: bool,
    }

    /// Optional fields that can be cleared from calendar prefs
    #[derive(Copy)]
    pub enum FieldsCalendarPrefs {
        Timezone,
        MorningOf,
    }

    /// Changes to a user's calendar prefs
    #[cfg_attr(feature = "validator", derive(Validate))]
    #[derive(Default)]
    pub struct DataEditCalendarPrefs {
        #[cfg_attr(feature = "validator", validate(length(min = 1, max = 64)))]
        pub timezone: Option<String>,
        pub hour12: Option<bool>,
        #[cfg_attr(feature = "validator", validate(length(max = 5)))]
        pub going: Option<Vec<u32>>,
        #[cfg_attr(feature = "validator", validate(length(max = 5)))]
        pub maybe: Option<Vec<u32>>,
        #[cfg_attr(feature = "validator", validate(length(equal = 5)))]
        pub morning_of: Option<String>,
        pub changes: Option<bool>,
        pub vote_nudge: Option<bool>,
        /// Fields to clear
        #[serde(default)]
        pub remove: Vec<FieldsCalendarPrefs>,
    }

    /// Your reminders for one event; none means use your defaults
    #[cfg_attr(feature = "validator", derive(Validate))]
    pub struct DataCalendarReminders {
        #[cfg_attr(feature = "validator", validate(length(max = 5)))]
        pub reminders: Option<Vec<u32>>,
    }

    /// New calendar settings; a missing channel clears it
    pub struct DataEditCalendarSettings {
        pub events_channel: Option<String>,
    }
);

impl CalendarPrefs {
    /// Settings for someone who never changed them: going → a day and two
    /// hours before, maybe → a day before, notices and vote nudges on
    pub fn defaults(user: &str) -> Self {
        CalendarPrefs {
            user: user.to_string(),
            timezone: None,
            hour12: false,
            going: vec![24 * 60, 2 * 60],
            maybe: vec![24 * 60],
            morning_of: None,
            changes: true,
            vote_nudge: true,
        }
    }
}
