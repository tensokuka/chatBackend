use revolt_models::v0::{
    CalendarEvent, CalendarEventStatus, DataCreateCalendarEvent, DataEditCalendarEvent,
    FieldsCalendarEvent,
};
use revolt_result::{create_error, Result};

const DAY: i64 = 86_400_000;

/// The current time in Unix milliseconds
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|time| time.as_millis() as i64)
        .unwrap_or_default()
}

/// Longest an event may last
const MAX_LENGTH: i64 = 31 * DAY;

/// Whether a user may edit, cancel or confirm an event
pub fn can_manage_event(event: &CalendarEvent, user_id: &str, manage_server: bool) -> bool {
    manage_server || event.creator == user_id || event.co_hosts.iter().any(|id| id == user_id)
}

/// Check an event's times make sense
pub fn validate_event_times(start: i64, end: Option<i64>, all_day: bool) -> Result<()> {
    if let Some(end) = end {
        if end < start || end - start > MAX_LENGTH {
            return Err(create_error!(InvalidOperation));
        }
    }

    // All-day events are stored as midnight UTC of their dates
    if all_day && (start % DAY != 0 || end.is_some_and(|end| end % DAY != 0)) {
        return Err(create_error!(InvalidOperation));
    }

    Ok(())
}

/// Build a new confirmed event
pub fn new_calendar_event(
    id: String,
    creator: &str,
    data: DataCreateCalendarEvent,
    now: i64,
) -> Result<CalendarEvent> {
    validate_event_times(data.start, data.end, data.all_day)?;

    let mut co_hosts = data.co_hosts;
    co_hosts.retain(|id| id != creator);
    co_hosts.sort();
    co_hosts.dedup();

    Ok(CalendarEvent {
        id,
        server: data.server,
        creator: creator.to_string(),
        co_hosts,
        title: data.title.trim().to_string(),
        description: data.description.trim().to_string(),
        location: data.location,
        timezone: data.timezone,
        all_day: data.all_day,
        status: CalendarEventStatus::Confirmed,
        slots: vec![],
        start: Some(data.start),
        end: data.end,
        capacity: data.capacity,
        allow_guests: data.allow_guests,
        sequence: 0,
        created_at: now,
        updated_at: now,
    })
}

/// Apply an edit; returns whether anything changed. A change to the time or
/// place bumps the event's sequence.
pub fn apply_calendar_edit(
    event: &mut CalendarEvent,
    edit: DataEditCalendarEvent,
    now: i64,
) -> Result<bool> {
    let before = event.clone();

    for field in &edit.remove {
        match field {
            FieldsCalendarEvent::Description => event.description.clear(),
            FieldsCalendarEvent::Location => event.location = None,
            FieldsCalendarEvent::End => event.end = None,
            FieldsCalendarEvent::Capacity => event.capacity = None,
        }
    }

    if let Some(title) = edit.title {
        event.title = title.trim().to_string();
    }
    if let Some(description) = edit.description {
        event.description = description.trim().to_string();
    }
    if let Some(location) = edit.location {
        event.location = Some(location);
    }
    if let Some(timezone) = edit.timezone {
        event.timezone = timezone;
    }
    if let Some(all_day) = edit.all_day {
        event.all_day = all_day;
    }
    if let Some(start) = edit.start {
        event.start = Some(start);
    }
    if let Some(end) = edit.end {
        event.end = Some(end);
    }
    if let Some(capacity) = edit.capacity {
        event.capacity = Some(capacity);
    }
    if let Some(allow_guests) = edit.allow_guests {
        event.allow_guests = allow_guests;
    }
    if let Some(mut co_hosts) = edit.co_hosts {
        co_hosts.retain(|id| id != &event.creator);
        co_hosts.sort();
        co_hosts.dedup();
        event.co_hosts = co_hosts;
    }

    if let Some(start) = event.start {
        validate_event_times(start, event.end, event.all_day)?;
    } else if event.end.is_some() {
        return Err(create_error!(InvalidOperation));
    }

    if *event == before {
        return Ok(false);
    }

    if event.start != before.start
        || event.end != before.end
        || event.all_day != before.all_day
        || event.location != before.location
    {
        event.sequence += 1;
    }

    event.updated_at = now;
    Ok(true)
}

/// Whether an event belongs in the range `[from, to)`. Events without a date
/// (proposals) always do.
pub fn event_in_range(event: &CalendarEvent, from: Option<i64>, to: Option<i64>) -> bool {
    let Some(start) = event.start else {
        return true;
    };

    let end = event.end.unwrap_or(start);
    from.is_none_or(|from| end >= from) && to.is_none_or(|to| start < to)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(start: i64) -> DataCreateCalendarEvent {
        DataCreateCalendarEvent {
            server: "server".into(),
            title: "  Game night ".into(),
            description: String::new(),
            location: None,
            timezone: "America/Chicago".into(),
            all_day: false,
            start,
            end: Some(start + 3_600_000),
            capacity: None,
            allow_guests: false,
            co_hosts: vec!["creator".into(), "b".into(), "b".into()],
        }
    }

    fn event() -> CalendarEvent {
        new_calendar_event("event".into(), "creator", data(1_000_000), 1).unwrap()
    }

    #[test]
    fn new_event_is_tidied() {
        let event = event();
        assert_eq!(event.title, "Game night");
        assert_eq!(event.co_hosts, vec!["b".to_string()]);
        assert_eq!(event.status, CalendarEventStatus::Confirmed);
    }

    #[test]
    fn times_are_checked() {
        assert!(validate_event_times(10, Some(5), false).is_err());
        assert!(validate_event_times(0, Some(MAX_LENGTH + 1), false).is_err());
        assert!(validate_event_times(DAY, Some(2 * DAY), true).is_ok());
        assert!(validate_event_times(DAY + 1, None, true).is_err());
    }

    #[test]
    fn managers() {
        let event = event();
        assert!(can_manage_event(&event, "creator", false));
        assert!(can_manage_event(&event, "b", false));
        assert!(!can_manage_event(&event, "c", false));
        assert!(can_manage_event(&event, "c", true));
    }

    #[test]
    fn edits_bump_sequence_only_for_time_and_place() {
        let mut event = event();
        let changed = apply_calendar_edit(
            &mut event,
            DataEditCalendarEvent {
                title: Some("Board games".into()),
                ..Default::default()
            },
            5,
        )
        .unwrap();
        assert!(changed);
        assert_eq!(event.sequence, 0);
        assert_eq!(event.updated_at, 5);

        apply_calendar_edit(
            &mut event,
            DataEditCalendarEvent {
                start: Some(2_000_000),
                end: Some(3_000_000),
                ..Default::default()
            },
            6,
        )
        .unwrap();
        assert_eq!(event.sequence, 1);

        let unchanged = apply_calendar_edit(
            &mut event,
            DataEditCalendarEvent {
                title: Some("Board games".into()),
                ..Default::default()
            },
            7,
        )
        .unwrap();
        assert!(!unchanged);
        assert_eq!(event.updated_at, 6);
    }

    #[test]
    fn invalid_edit_is_rejected() {
        let mut event = event();
        assert!(apply_calendar_edit(
            &mut event,
            DataEditCalendarEvent {
                end: Some(0),
                ..Default::default()
            },
            5,
        )
        .is_err());
    }

    #[test]
    fn removing_fields() {
        let mut event = event();
        event.capacity = Some(4);
        apply_calendar_edit(
            &mut event,
            DataEditCalendarEvent {
                remove: vec![FieldsCalendarEvent::Capacity, FieldsCalendarEvent::End],
                ..Default::default()
            },
            5,
        )
        .unwrap();
        assert_eq!(event.capacity, None);
        assert_eq!(event.end, None);
        assert_eq!(event.sequence, 1);
    }

    #[test]
    fn range() {
        let mut event = event(); // 1_000_000 – 4_600_000
        assert!(event_in_range(&event, None, None));
        assert!(event_in_range(&event, Some(4_600_000), None));
        assert!(!event_in_range(&event, Some(4_600_001), None));
        assert!(!event_in_range(&event, None, Some(1_000_000)));
        event.start = None;
        assert!(event_in_range(&event, Some(i64::MAX), Some(0)));
    }
}
