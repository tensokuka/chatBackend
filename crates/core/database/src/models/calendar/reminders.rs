//! When calendar reminders fire and what notifications say. Pure functions:
//! the jobs are stored and sent elsewhere.

use chrono::{DateTime, Days, NaiveDate, NaiveTime, TimeZone, Utc};
use chrono_tz::Tz;
use revolt_models::v0::{
    CalendarEvent, CalendarEventStatus, CalendarPrefs, CalendarRsvp, CalendarRsvpStatus,
    DataEditCalendarPrefs, FieldsCalendarPrefs,
};
use revolt_result::{Result, create_error};
use serde::{Deserialize, Serialize};

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

/// Earliest a reminder may be set, in minutes before the start
pub const MAX_REMINDER_MINUTES: u32 = 7 * 24 * 60;

/// Most reminders per event
pub const MAX_REMINDERS: usize = 5;

/// How long before voting closes people who haven't voted are nudged
pub const VOTE_NUDGE_BEFORE: i64 = DAY;

/// Time of day all-day events are reminded at, unless the user picked one
const DEFAULT_MORNING: (u32, u32) = (9, 0);

/// What a reminder is for
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CalendarReminderKind {
    /// Some time before the start
    Start,
    /// On the morning of the event
    Morning,
    /// Voting closes soon; sent to everyone who hasn't voted
    VoteNudge,
}

/// Where a reminder is in its life
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum CalendarReminderState {
    Pending,
    Sent,
    /// Due, but no longer wanted (e.g. the event moved or already started)
    Skipped,
}

/// A notification due at a set time
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct CalendarReminder {
    /// Made from the other fields, so planning the same reminder twice
    /// never stores (or sends) it twice
    #[serde(rename = "_id")]
    pub id: String,
    pub event: String,
    /// Who it's for; none for reminders worked out when they fire
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    pub kind: CalendarReminderKind,
    /// Minutes before the start, for start reminders
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<u32>,
    /// When it's due, in Unix milliseconds
    pub fire_at: i64,
    pub state: CalendarReminderState,
}

impl CalendarReminder {
    fn new(
        event: &str,
        user: Option<&str>,
        kind: CalendarReminderKind,
        offset: Option<u32>,
        fire_at: i64,
    ) -> Self {
        let kind_key = match kind {
            CalendarReminderKind::Start => "start",
            CalendarReminderKind::Morning => "morning",
            CalendarReminderKind::VoteNudge => "vote_nudge",
        };
        CalendarReminder {
            id: format!("{event}:{}:{kind_key}:{fire_at}", user.unwrap_or("*")),
            event: event.to_string(),
            user: user.map(str::to_string),
            kind,
            offset,
            fire_at,
            state: CalendarReminderState::Pending,
        }
    }
}

/// Something changed that people who answered an event should hear about
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalendarNotice {
    Confirmed,
    /// Time or place changed
    Changed,
    Cancelled,
    Reopened,
}

/// Check and tidy a list of reminder offsets
pub fn clean_reminder_offsets(offsets: &[u32]) -> Result<Vec<u32>> {
    if offsets.len() > MAX_REMINDERS || offsets.iter().any(|&o| o > MAX_REMINDER_MINUTES) {
        return Err(create_error!(InvalidOperation));
    }

    let mut offsets = offsets.to_vec();
    offsets.sort_unstable_by(|a, b| b.cmp(a));
    offsets.dedup();
    Ok(offsets)
}

/// Parse "HH:MM"
pub fn parse_local_time(text: &str) -> Option<NaiveTime> {
    let (hours, minutes) = text.split_once(':')?;
    if hours.len() != 2 || minutes.len() != 2 {
        return None;
    }
    NaiveTime::from_hms_opt(hours.parse().ok()?, minutes.parse().ok()?, 0)
}

/// Check an IANA timezone name
pub fn valid_timezone(name: &str) -> bool {
    name.parse::<Tz>().is_ok()
}

/// Apply changes to a user's calendar prefs
pub fn apply_calendar_prefs_edit(
    prefs: &mut CalendarPrefs,
    edit: DataEditCalendarPrefs,
) -> Result<()> {
    for field in &edit.remove {
        match field {
            FieldsCalendarPrefs::Timezone => prefs.timezone = None,
            FieldsCalendarPrefs::MorningOf => prefs.morning_of = None,
        }
    }

    if let Some(timezone) = edit.timezone {
        if !valid_timezone(&timezone) {
            return Err(create_error!(InvalidOperation));
        }
        prefs.timezone = Some(timezone);
    }
    if let Some(morning_of) = edit.morning_of {
        if parse_local_time(&morning_of).is_none() {
            return Err(create_error!(InvalidOperation));
        }
        prefs.morning_of = Some(morning_of);
    }
    if let Some(going) = edit.going {
        prefs.going = clean_reminder_offsets(&going)?;
    }
    if let Some(maybe) = edit.maybe {
        prefs.maybe = clean_reminder_offsets(&maybe)?;
    }
    if let Some(hour12) = edit.hour12 {
        prefs.hour12 = hour12;
    }
    if let Some(changes) = edit.changes {
        prefs.changes = changes;
    }
    if let Some(vote_nudge) = edit.vote_nudge {
        prefs.vote_nudge = vote_nudge;
    }
    Ok(())
}

/// The timezone a user reads times in: theirs, else the event's
fn zone(prefs: &CalendarPrefs, event: &CalendarEvent) -> Tz {
    prefs
        .timezone
        .as_deref()
        .and_then(|name| name.parse().ok())
        .or_else(|| event.timezone.parse().ok())
        .unwrap_or(Tz::UTC)
}

/// A local date and time as Unix milliseconds. A time skipped by a DST
/// change moves an hour later; a repeated one takes the first.
fn local_ms(tz: Tz, date: NaiveDate, time: NaiveTime) -> i64 {
    let naive = date.and_time(time);
    tz.from_local_datetime(&naive)
        .earliest()
        .or_else(|| {
            tz.from_local_datetime(&(naive + chrono::Duration::hours(1)))
                .earliest()
        })
        .map(|time| time.timestamp_millis())
        .unwrap_or_else(|| naive.and_utc().timestamp_millis())
}

fn utc_date(ms: i64) -> NaiveDate {
    DateTime::<Utc>::from_timestamp_millis(ms)
        .unwrap_or_default()
        .date_naive()
}

fn local(tz: Tz, ms: i64) -> DateTime<Tz> {
    tz.timestamp_millis_opt(ms)
        .single()
        .unwrap_or_else(|| Utc.timestamp_millis_opt(0).unwrap().with_timezone(&tz))
}

/// One user's reminders for an event they answered, due after `now`
pub fn plan_user_reminders(
    event: &CalendarEvent,
    rsvp: &CalendarRsvp,
    prefs: &CalendarPrefs,
    now: i64,
) -> Vec<CalendarReminder> {
    let Some(start) = event.start else {
        return vec![];
    };
    if event.status != CalendarEventStatus::Confirmed {
        return vec![];
    }

    let (offsets, morning) = match (&rsvp.reminders, rsvp.status) {
        (_, CalendarRsvpStatus::Declined) => return vec![],
        (Some(own), _) => (own.clone(), None),
        (None, CalendarRsvpStatus::Going) => (prefs.going.clone(), prefs.morning_of.clone()),
        (None, CalendarRsvpStatus::Maybe) => (prefs.maybe.clone(), prefs.morning_of.clone()),
    };
    let morning = morning.as_deref().and_then(parse_local_time);

    let tz = zone(prefs, event);
    let user = Some(rsvp.id.user.as_str());
    let mut jobs: Vec<CalendarReminder> = vec![];
    let mut add = |kind, offset, fire_at: i64| {
        if fire_at > now && !jobs.iter().any(|job| job.fire_at == fire_at) {
            jobs.push(CalendarReminder::new(
                &event.id, user, kind, offset, fire_at,
            ));
        }
    };

    if event.all_day {
        // Whole days (rounded down, so hours mean the day itself) at the
        // user's morning time
        let date = utc_date(start);
        let time = morning.unwrap_or_else(|| {
            NaiveTime::from_hms_opt(DEFAULT_MORNING.0, DEFAULT_MORNING.1, 0).unwrap()
        });
        for offset in offsets {
            let days = offset / (24 * 60);
            if let Some(day) = date.checked_sub_days(Days::new(days as u64)) {
                add(
                    CalendarReminderKind::Start,
                    Some(days * 24 * 60),
                    local_ms(tz, day, time),
                );
            }
        }
        if morning.is_some() {
            add(
                CalendarReminderKind::Morning,
                None,
                local_ms(tz, date, time),
            );
        }
    } else {
        for offset in offsets {
            add(
                CalendarReminderKind::Start,
                Some(offset),
                start - offset as i64 * MINUTE,
            );
        }
        if let Some(time) = morning {
            let fire_at = local_ms(tz, local(tz, start).date_naive(), time);
            if fire_at < start {
                add(CalendarReminderKind::Morning, None, fire_at);
            }
        }
    }

    jobs.sort_by_key(|job| job.fire_at);
    jobs
}

/// The nudge for people who haven't voted on a proposal yet
pub fn plan_vote_nudge(event: &CalendarEvent, now: i64) -> Option<CalendarReminder> {
    if event.status != CalendarEventStatus::Proposed {
        return None;
    }
    let fire_at = event.vote_deadline? - VOTE_NUDGE_BEFORE;
    (fire_at > now).then(|| {
        CalendarReminder::new(
            &event.id,
            None,
            CalendarReminderKind::VoteNudge,
            None,
            fire_at,
        )
    })
}

/// Whether a reminder taken off the queue should still go out: it's
/// still part of the plan, and the event hasn't started (all-day events:
/// hasn't ended) yet
pub fn reminder_still_wanted(
    job: &CalendarReminder,
    event: &CalendarEvent,
    rsvp: Option<&CalendarRsvp>,
    prefs: &CalendarPrefs,
    now: i64,
) -> bool {
    match job.kind {
        CalendarReminderKind::VoteNudge => {
            plan_vote_nudge(event, job.fire_at - 1).is_some_and(|plan| plan.id == job.id)
                && event.vote_deadline.is_some_and(|deadline| now < deadline)
        }
        _ => {
            let Some(rsvp) = rsvp else {
                return false;
            };
            let Some(start) = event.start else {
                return false;
            };
            let not_started = if event.all_day {
                // The day runs until midnight wherever they are
                now < event.end.unwrap_or(start) + DAY + 14 * HOUR
            } else {
                now <= start + MINUTE
            };

            not_started
                && plan_user_reminders(event, rsvp, prefs, job.fire_at - 1)
                    .iter()
                    .any(|plan| plan.id == job.id)
        }
    }
}

fn plural(count: i64, word: &str) -> String {
    if count == 1 {
        format!("1 {word}")
    } else {
        format!("{count} {word}s")
    }
}

/// "45 minutes", "2 hours", "1 hour 30 minutes"
fn duration(ms: i64) -> String {
    let minutes = ((ms + MINUTE / 2) / MINUTE).max(1);
    let (hours, rest) = (minutes / 60, minutes % 60);
    match (hours, rest) {
        (0, _) => plural(rest, "minute"),
        (_, 0) => plural(hours, "hour"),
        _ => format!("{} {}", plural(hours, "hour"), plural(rest, "minute")),
    }
}

fn clock(time: &DateTime<Tz>, hour12: bool) -> String {
    if hour12 {
        time.format("%-I:%M %p").to_string()
    } else {
        time.format("%H:%M").to_string()
    }
}

/// "Today", "Tomorrow", "Saturday", "Sat, Dec 12", "Sat, Jan 2, 2027"
fn day_label(date: NaiveDate, today: NaiveDate) -> String {
    let ahead = (date - today).num_days();
    match ahead {
        0 => "Today".to_string(),
        1 => "Tomorrow".to_string(),
        2..=6 => date.format("%A").to_string(),
        _ if date.format("%Y").to_string() == today.format("%Y").to_string() => {
            date.format("%a, %b %-d").to_string()
        }
        _ => date.format("%a, %b %-d, %Y").to_string(),
    }
}

/// When an event is, from the reader's point of view
fn when(event: &CalendarEvent, prefs: &CalendarPrefs, now: i64) -> Option<String> {
    let start = event.start?;
    let tz = zone(prefs, event);
    let today = local(tz, now).date_naive();

    if event.all_day {
        let first = day_label(utc_date(start), today);
        return Some(match event.end.map(utc_date) {
            Some(last) if last > utc_date(start) => {
                format!("{first} – {}", day_label(last, today))
            }
            _ => first,
        });
    }

    let time = local(tz, start);
    Some(format!(
        "{} at {}",
        day_label(time.date_naive(), today),
        clock(&time, prefs.hour12)
    ))
}

fn with_place(text: String, event: &CalendarEvent) -> String {
    match &event.location {
        Some(location) => format!("{text} · {}", location.name),
        None => text,
    }
}

/// Title and body of a reminder
pub fn reminder_text(
    job: &CalendarReminder,
    event: &CalendarEvent,
    prefs: &CalendarPrefs,
    now: i64,
) -> (String, String) {
    let title = event.title.clone();
    let body = match job.kind {
        CalendarReminderKind::VoteNudge => {
            let tz = zone(prefs, event);
            let closes = event
                .vote_deadline
                .map(|deadline| {
                    let time = local(tz, deadline);
                    format!(
                        "{} at {}",
                        day_label(time.date_naive(), local(tz, now).date_naive()),
                        clock(&time, prefs.hour12)
                    )
                    .to_lowercase_first()
                })
                .unwrap_or_else(|| "soon".to_string());
            return (
                title,
                format!("Voting closes {closes}. Which dates work for you?"),
            );
        }
        CalendarReminderKind::Start if !event.all_day && job.offset.unwrap_or(0) < 24 * 60 => {
            let start = event.start.unwrap_or(now);
            if start - now < MINUTE {
                "Starting now".to_string()
            } else {
                let time = local(zone(prefs, event), start);
                format!(
                    "In {}, at {}",
                    duration(start - now),
                    clock(&time, prefs.hour12)
                )
            }
        }
        _ => when(event, prefs, now).unwrap_or_default(),
    };

    (title, with_place(body, event))
}

/// Title and body of a notice about a change
pub fn notice_text(
    kind: CalendarNotice,
    event: &CalendarEvent,
    prefs: &CalendarPrefs,
    now: i64,
) -> (String, String) {
    let body = match kind {
        CalendarNotice::Confirmed => with_place(
            format!("It's on: {}", when(event, prefs, now).unwrap_or_default()),
            event,
        ),
        CalendarNotice::Changed => with_place(
            format!(
                "Now {}",
                when(event, prefs, now)
                    .unwrap_or_default()
                    .to_lowercase_first()
            ),
            event,
        ),
        CalendarNotice::Cancelled => "Cancelled".to_string(),
        CalendarNotice::Reopened => "Needs a new date. Vote on the options.".to_string(),
    };
    (event.title.clone(), body)
}

trait LowercaseFirst {
    fn to_lowercase_first(&self) -> String;
}

impl LowercaseFirst for String {
    /// "Today at 19:00" → "today at 19:00", but weekdays and months stay
    fn to_lowercase_first(&self) -> String {
        if self.starts_with("Today") || self.starts_with("Tomorrow") {
            let mut chars = self.chars();
            let first = chars.next().unwrap().to_lowercase();
            first.chain(chars).collect()
        } else {
            format!("on {self}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use revolt_models::v0::{CalendarLocation, CalendarRsvpKey};

    /// 2026-12-12 19:00 in Chicago (UTC-6)
    const START: i64 = 1_797_123_600_000;

    fn event() -> CalendarEvent {
        CalendarEvent {
            id: "E".into(),
            server: "S".into(),
            creator: "C".into(),
            co_hosts: vec![],
            title: "Game Night".into(),
            description: String::new(),
            location: Some(CalendarLocation {
                name: "Ana's place".into(),
                address: None,
                url: None,
            }),
            timezone: "America/Chicago".into(),
            all_day: false,
            status: CalendarEventStatus::Confirmed,
            slots: vec![],
            allow_suggestions: false,
            vote_deadline: None,
            confirmed_slot: None,
            announce: false,
            start: Some(START),
            end: None,
            capacity: None,
            allow_guests: false,
            sequence: 0,
            created_at: 0,
            updated_at: 0,
        }
    }

    fn rsvp(status: CalendarRsvpStatus) -> CalendarRsvp {
        CalendarRsvp {
            id: CalendarRsvpKey {
                event: "E".into(),
                user: "U".into(),
            },
            status,
            guests: 0,
            note: String::new(),
            updated_at: 0,
            reminders: None,
        }
    }

    fn prefs() -> CalendarPrefs {
        CalendarPrefs {
            timezone: Some("America/Chicago".into()),
            ..CalendarPrefs::defaults("U")
        }
    }

    fn fire_times(jobs: &[CalendarReminder]) -> Vec<i64> {
        jobs.iter().map(|job| job.fire_at).collect()
    }

    #[test]
    fn defaults_follow_the_answer() {
        let going = plan_user_reminders(&event(), &rsvp(CalendarRsvpStatus::Going), &prefs(), 0);
        assert_eq!(fire_times(&going), vec![START - DAY, START - 2 * HOUR]);
        assert_eq!(going[0].id, format!("E:U:start:{}", START - DAY));

        let maybe = plan_user_reminders(&event(), &rsvp(CalendarRsvpStatus::Maybe), &prefs(), 0);
        assert_eq!(fire_times(&maybe), vec![START - DAY]);

        let declined =
            plan_user_reminders(&event(), &rsvp(CalendarRsvpStatus::Declined), &prefs(), 0);
        assert!(declined.is_empty());
    }

    #[test]
    fn past_reminders_and_unconfirmed_events_are_left_out() {
        let going = rsvp(CalendarRsvpStatus::Going);
        let late = plan_user_reminders(&event(), &going, &prefs(), START - DAY);
        assert_eq!(fire_times(&late), vec![START - 2 * HOUR]);

        let mut proposed = event();
        proposed.status = CalendarEventStatus::Proposed;
        assert!(plan_user_reminders(&proposed, &going, &prefs(), 0).is_empty());
    }

    #[test]
    fn an_event_override_replaces_the_defaults() {
        let mut own = rsvp(CalendarRsvpStatus::Going);
        own.reminders = Some(vec![30]);
        let mut prefs = prefs();
        prefs.morning_of = Some("09:00".into());
        assert_eq!(
            fire_times(&plan_user_reminders(&event(), &own, &prefs, 0)),
            vec![START - 30 * MINUTE]
        );

        own.reminders = Some(vec![]);
        assert!(plan_user_reminders(&event(), &own, &prefs, 0).is_empty());
    }

    #[test]
    fn morning_of_is_in_the_users_timezone() {
        let mut prefs = prefs();
        prefs.going = vec![];
        prefs.morning_of = Some("09:00".into());
        let jobs = plan_user_reminders(&event(), &rsvp(CalendarRsvpStatus::Going), &prefs, 0);
        // 09:00 Chicago on Dec 12 = 15:00 UTC, ten hours before the start
        assert_eq!(fire_times(&jobs), vec![START - 10 * HOUR]);
        assert_eq!(jobs[0].kind, CalendarReminderKind::Morning);

        // In Berlin it's already Dec 13 at 02:00; 09:00 that day is after
        // the start, so there's nothing to send
        prefs.timezone = Some("Europe/Berlin".into());
        assert!(
            plan_user_reminders(&event(), &rsvp(CalendarRsvpStatus::Going), &prefs, 0).is_empty()
        );
    }

    #[test]
    fn morning_of_survives_dst_changes() {
        // 2027-03-14, the day Chicago springs forward; 02:30 doesn't exist
        let mut spring = event();
        spring.start = Some(1_805_036_400_000); // 2027-03-14 10:00 CDT
        let mut prefs = prefs();
        prefs.going = vec![];
        prefs.morning_of = Some("02:30".into());
        let jobs = plan_user_reminders(&spring, &rsvp(CalendarRsvpStatus::Going), &prefs, 0);
        // Moved an hour later: 03:30 CDT = 08:30 UTC
        assert_eq!(fire_times(&jobs), vec![1_805_013_000_000]);

        // 2026-11-01, Chicago falls back; 01:30 happens twice, first wins
        let mut autumn = event();
        autumn.start = Some(1_793_548_800_000); // 2026-11-01 10:00 CST
        prefs.morning_of = Some("01:30".into());
        let jobs = plan_user_reminders(&autumn, &rsvp(CalendarRsvpStatus::Going), &prefs, 0);
        assert_eq!(fire_times(&jobs), vec![1_793_514_600_000]); // 01:30 CDT
    }

    #[test]
    fn all_day_events_are_reminded_in_the_morning() {
        let mut day = event();
        day.all_day = true;
        day.start = Some(1_797_033_600_000); // 2026-12-12
        let going = rsvp(CalendarRsvpStatus::Going);

        // A day before → 09:00 on the 11th; two hours → 09:00 on the day
        let jobs = plan_user_reminders(&day, &going, &prefs(), 0);
        assert_eq!(
            fire_times(&jobs),
            vec![1_797_001_200_000, 1_797_087_600_000]
        );
        assert_eq!(jobs[0].offset, Some(24 * 60));
        assert_eq!(jobs[1].offset, Some(0));

        // With a morning time it's used, and the same-day ones merge
        let mut prefs = prefs();
        prefs.morning_of = Some("08:00".into());
        let jobs = plan_user_reminders(&day, &going, &prefs, 0);
        assert_eq!(
            fire_times(&jobs),
            vec![1_796_997_600_000, 1_797_084_000_000]
        );
    }

    #[test]
    fn vote_nudges_come_a_day_before_the_deadline() {
        let mut proposal = event();
        proposal.status = CalendarEventStatus::Proposed;
        proposal.start = None;
        assert!(plan_vote_nudge(&proposal, 0).is_none());

        proposal.vote_deadline = Some(START);
        let nudge = plan_vote_nudge(&proposal, 0).unwrap();
        assert_eq!(nudge.fire_at, START - DAY);
        assert_eq!(nudge.user, None);
        assert!(plan_vote_nudge(&proposal, START - DAY).is_none());

        let prefs = prefs();
        assert!(reminder_still_wanted(
            &nudge,
            &proposal,
            None,
            &prefs,
            START - DAY
        ));
        proposal.vote_deadline = Some(START + HOUR);
        assert!(!reminder_still_wanted(
            &nudge,
            &proposal,
            None,
            &prefs,
            START - DAY
        ));
    }

    #[test]
    fn stale_reminders_are_not_sent() {
        let event = event();
        let going = rsvp(CalendarRsvpStatus::Going);
        let prefs = prefs();
        let jobs = plan_user_reminders(&event, &going, &prefs, 0);
        let job = &jobs[1];
        assert!(reminder_still_wanted(
            job,
            &event,
            Some(&going),
            &prefs,
            job.fire_at
        ));

        // Started already (after downtime)
        assert!(!reminder_still_wanted(
            job,
            &event,
            Some(&going),
            &prefs,
            START + HOUR
        ));
        // Changed their answer
        let maybe = rsvp(CalendarRsvpStatus::Maybe);
        assert!(!reminder_still_wanted(
            job,
            &event,
            Some(&maybe),
            &prefs,
            job.fire_at
        ));
        // Answer gone
        assert!(!reminder_still_wanted(
            job,
            &event,
            None,
            &prefs,
            job.fire_at
        ));
        // Moved
        let mut moved = event.clone();
        moved.start = Some(START + HOUR);
        assert!(!reminder_still_wanted(
            job,
            &moved,
            Some(&going),
            &prefs,
            job.fire_at
        ));
    }

    #[test]
    fn reminder_texts() {
        let event = event();
        let mut prefs = prefs();
        let jobs = plan_user_reminders(&event, &rsvp(CalendarRsvpStatus::Going), &prefs, 0);

        assert_eq!(
            reminder_text(&jobs[0], &event, &prefs, jobs[0].fire_at),
            (
                "Game Night".to_string(),
                "Tomorrow at 19:00 · Ana's place".to_string()
            )
        );
        assert_eq!(
            reminder_text(&jobs[1], &event, &prefs, jobs[1].fire_at).1,
            "In 2 hours, at 19:00 · Ana's place"
        );

        prefs.hour12 = true;
        assert_eq!(
            reminder_text(&jobs[1], &event, &prefs, START - 90 * MINUTE).1,
            "In 1 hour 30 minutes, at 7:00 PM · Ana's place"
        );
    }

    #[test]
    fn notice_texts() {
        let event = event();
        let prefs = prefs();
        let now = START - 3 * DAY;
        assert_eq!(
            notice_text(CalendarNotice::Confirmed, &event, &prefs, now).1,
            "It's on: Saturday at 19:00 · Ana's place"
        );
        assert_eq!(
            notice_text(CalendarNotice::Changed, &event, &prefs, START - HOUR).1,
            "Now today at 19:00 · Ana's place"
        );
        assert_eq!(
            notice_text(CalendarNotice::Changed, &event, &prefs, now).1,
            "Now on Saturday at 19:00 · Ana's place"
        );
        assert_eq!(
            notice_text(CalendarNotice::Cancelled, &event, &prefs, now).1,
            "Cancelled"
        );

        let mut proposal = event.clone();
        proposal.vote_deadline = Some(START);
        let nudge = CalendarReminder::new("E", None, CalendarReminderKind::VoteNudge, None, 0);
        assert_eq!(
            reminder_text(&nudge, &proposal, &prefs, START - DAY).1,
            "Voting closes tomorrow at 19:00. Which dates work for you?"
        );
    }

    #[test]
    fn offsets_are_checked() {
        assert_eq!(
            clean_reminder_offsets(&[60, 1440, 60]).unwrap(),
            vec![1440, 60]
        );
        assert!(clean_reminder_offsets(&[MAX_REMINDER_MINUTES + 1]).is_err());
        assert!(clean_reminder_offsets(&[1, 2, 3, 4, 5, 6]).is_err());
        assert!(parse_local_time("09:00").is_some());
        assert!(parse_local_time("9:00").is_none());
        assert!(parse_local_time("24:00").is_none());
    }
}
