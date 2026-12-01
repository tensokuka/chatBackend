use revolt_models::v0::{
    CalendarEvent, CalendarEventStatus, CalendarRsvp, CalendarRsvpKey, CalendarRsvpStatus,
    CalendarSlot, CalendarVote, CalendarVoteChoice, DataCalendarSlot, DataCreateCalendarEvent,
    DataEditCalendarEvent, FieldsCalendarEvent,
};
use revolt_result::{Result, create_error};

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

/// Most candidate dates on one proposal
pub const MAX_SLOTS: usize = 20;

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

/// Build a candidate date
pub fn new_calendar_slot(
    id: String,
    data: &DataCalendarSlot,
    all_day: bool,
    suggested_by: Option<String>,
) -> Result<CalendarSlot> {
    validate_event_times(data.start, data.end, all_day)?;
    Ok(CalendarSlot {
        id,
        start: data.start,
        end: data.end,
        suggested_by,
    })
}

/// Build a new event: confirmed when it has a start, otherwise a proposal
/// with candidate dates. `new_id` makes slot ids.
pub fn new_calendar_event(
    id: String,
    creator: &str,
    data: DataCreateCalendarEvent,
    now: i64,
    mut new_id: impl FnMut() -> String,
) -> Result<CalendarEvent> {
    let (status, slots) = match data.start {
        Some(start) => {
            if !data.slots.is_empty() || data.vote_deadline.is_some() {
                return Err(create_error!(InvalidOperation));
            }
            validate_event_times(start, data.end, data.all_day)?;
            (CalendarEventStatus::Confirmed, vec![])
        }
        None => {
            if data.slots.is_empty() || data.slots.len() > MAX_SLOTS || data.end.is_some() {
                return Err(create_error!(InvalidOperation));
            }
            let slots = data
                .slots
                .iter()
                .map(|slot| new_calendar_slot(new_id(), slot, data.all_day, None))
                .collect::<Result<Vec<_>>>()?;
            (CalendarEventStatus::Proposed, slots)
        }
    };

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
        status,
        slots,
        allow_suggestions: data.allow_suggestions,
        vote_deadline: data.vote_deadline,
        confirmed_slot: None,
        announce: data.announce,
        start: data.start,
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

    // A proposal's date is set by confirming it, not by editing
    let proposed = event.status == CalendarEventStatus::Proposed;
    if proposed
        && (edit.start.is_some()
            || edit.end.is_some()
            || edit.remove.contains(&FieldsCalendarEvent::End))
    {
        return Err(create_error!(InvalidOperation));
    }

    for field in &edit.remove {
        match field {
            FieldsCalendarEvent::Description => event.description.clear(),
            FieldsCalendarEvent::Location => event.location = None,
            FieldsCalendarEvent::End => event.end = None,
            FieldsCalendarEvent::Capacity => event.capacity = None,
            FieldsCalendarEvent::VoteDeadline => event.vote_deadline = None,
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
    if let Some(allow_suggestions) = edit.allow_suggestions {
        event.allow_suggestions = allow_suggestions;
    }
    if let Some(vote_deadline) = edit.vote_deadline {
        event.vote_deadline = Some(vote_deadline);
    }
    if let Some(announce) = edit.announce {
        event.announce = announce;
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
    if proposed {
        for slot in &event.slots {
            validate_event_times(slot.start, slot.end, event.all_day)?;
        }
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

/// Whether voting on a proposal is still open
pub fn voting_open(event: &CalendarEvent, now: i64) -> bool {
    event.status == CalendarEventStatus::Proposed
        && event.vote_deadline.is_none_or(|deadline| now < deadline)
}

/// Whether a user still has to vote on an event
pub fn needs_vote(event: &CalendarEvent, vote: Option<&CalendarVote>, now: i64) -> bool {
    voting_open(event, now)
        && !vote.is_some_and(|vote| {
            event
                .slots
                .iter()
                .any(|slot| vote.choices.contains_key(&slot.id))
        })
}

/// Set a proposal's date, from one of its slots or a date of the host's
/// choosing. Returns the slot used, if any.
pub fn confirm_calendar_event(
    event: &mut CalendarEvent,
    slot: Option<&str>,
    start: Option<i64>,
    end: Option<i64>,
    now: i64,
) -> Result<Option<String>> {
    if event.status != CalendarEventStatus::Proposed {
        return Err(create_error!(InvalidOperation));
    }

    let (start, end, slot) = match (slot, start) {
        (Some(id), None) => {
            let slot = event
                .slots
                .iter()
                .find(|slot| slot.id == id)
                .ok_or_else(|| create_error!(NotFound))?;
            (slot.start, slot.end, Some(slot.id.clone()))
        }
        (None, Some(start)) => {
            validate_event_times(start, end, event.all_day)?;
            (start, end, None)
        }
        _ => return Err(create_error!(InvalidOperation)),
    };

    event.status = CalendarEventStatus::Confirmed;
    event.start = Some(start);
    event.end = end;
    event.confirmed_slot = slot.clone();
    event.sequence += 1;
    event.updated_at = now;
    Ok(slot)
}

/// Put a confirmed event back to voting. Its date returns to the candidates
/// if it wasn't one of them.
pub fn reopen_calendar_event(event: &mut CalendarEvent, new_id: String, now: i64) -> Result<()> {
    if event.status != CalendarEventStatus::Confirmed {
        return Err(create_error!(InvalidOperation));
    }

    if let (Some(start), None) = (event.start, &event.confirmed_slot) {
        if event.slots.len() < MAX_SLOTS {
            event.slots.push(CalendarSlot {
                id: new_id,
                start,
                end: event.end,
                suggested_by: None,
            });
        }
    }

    event.status = CalendarEventStatus::Proposed;
    event.start = None;
    event.end = None;
    event.confirmed_slot = None;
    event.vote_deadline = None;
    event.sequence += 1;
    event.updated_at = now;
    Ok(())
}

/// Turn votes on the picked slot into RSVPs: Yes → Going, If need be → Maybe,
/// No → Can't go. Going stops at capacity (earliest voters first); the rest
/// become Maybe.
pub fn seed_rsvps(
    event: &CalendarEvent,
    slot: &str,
    mut votes: Vec<CalendarVote>,
    now: i64,
) -> Vec<CalendarRsvp> {
    votes.sort_by_key(|vote| vote.updated_at);
    let mut going = 0u32;

    votes
        .into_iter()
        .filter_map(|vote| {
            let status = match vote.choices.get(slot)? {
                CalendarVoteChoice::Yes => {
                    if event
                        .capacity
                        .is_none_or(|capacity| going < capacity as u32)
                    {
                        going += 1;
                        CalendarRsvpStatus::Going
                    } else {
                        CalendarRsvpStatus::Maybe
                    }
                }
                CalendarVoteChoice::Maybe => CalendarRsvpStatus::Maybe,
                CalendarVoteChoice::No => CalendarRsvpStatus::Declined,
            };

            Some(CalendarRsvp {
                id: CalendarRsvpKey {
                    event: event.id.clone(),
                    user: vote.id.user,
                },
                status,
                guests: 0,
                note: String::new(),
                updated_at: now,
                reminders: None,
            })
        })
        .collect()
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
            end: Some(start + 3_600_000),
            capacity: None,
            allow_guests: false,
            co_hosts: vec!["creator".into(), "b".into(), "b".into()],
            start: Some(start),
            slots: vec![],
            allow_suggestions: false,
            vote_deadline: None,
            announce: false,
        }
    }

    fn ids() -> impl FnMut() -> String {
        let mut n = 0;
        move || {
            n += 1;
            format!("slot{n}")
        }
    }

    fn event() -> CalendarEvent {
        new_calendar_event("event".into(), "creator", data(1_000_000), 1, ids()).unwrap()
    }

    fn proposal() -> CalendarEvent {
        let mut data = data(0);
        data.start = None;
        data.end = None;
        data.slots = vec![
            DataCalendarSlot {
                start: 1_000,
                end: Some(2_000),
            },
            DataCalendarSlot {
                start: 5_000,
                end: None,
            },
        ];
        data.vote_deadline = Some(100);
        new_calendar_event("event".into(), "creator", data, 1, ids()).unwrap()
    }

    fn vote(user: &str, slot: &str, choice: CalendarVoteChoice, at: i64) -> CalendarVote {
        CalendarVote {
            id: CalendarRsvpKey {
                event: "event".into(),
                user: user.into(),
            },
            choices: [(slot.to_string(), choice)].into(),
            updated_at: at,
        }
    }

    #[test]
    fn proposals_need_slots_and_no_date() {
        let event = proposal();
        assert_eq!(event.status, CalendarEventStatus::Proposed);
        assert_eq!(event.slots[0].id, "slot1");
        assert_eq!(event.start, None);

        let mut both = data(0);
        both.slots = vec![DataCalendarSlot {
            start: 1,
            end: None,
        }];
        assert!(new_calendar_event("e".into(), "c", both, 1, ids()).is_err());

        let mut neither = data(0);
        neither.start = None;
        neither.end = None;
        assert!(new_calendar_event("e".into(), "c", neither, 1, ids()).is_err());
    }

    #[test]
    fn voting_and_needs_vote() {
        let event = proposal();
        assert!(voting_open(&event, 99));
        assert!(!voting_open(&event, 100));
        assert!(needs_vote(&event, None, 50));
        assert!(!needs_vote(
            &event,
            Some(&vote("u", "slot2", CalendarVoteChoice::No, 0)),
            50
        ));
        // A vote only on a removed slot doesn't count
        assert!(needs_vote(
            &event,
            Some(&vote("u", "gone", CalendarVoteChoice::Yes, 0)),
            50
        ));
        assert!(!needs_vote(&event, None, 100));
    }

    #[test]
    fn confirm_and_reopen() {
        let mut event = proposal();
        let slot = confirm_calendar_event(&mut event, Some("slot1"), None, None, 7).unwrap();
        assert_eq!(slot.as_deref(), Some("slot1"));
        assert_eq!(event.status, CalendarEventStatus::Confirmed);
        assert_eq!((event.start, event.end), (Some(1_000), Some(2_000)));
        assert_eq!(event.sequence, 1);
        assert!(confirm_calendar_event(&mut event, Some("slot1"), None, None, 8).is_err());

        reopen_calendar_event(&mut event, "new".into(), 9).unwrap();
        assert_eq!(event.status, CalendarEventStatus::Proposed);
        assert_eq!(event.start, None);
        assert_eq!(event.slots.len(), 2, "picked slot was already a candidate");

        // A date of the host's choosing becomes a candidate when reopened
        confirm_calendar_event(&mut event, None, Some(9_000), None, 10).unwrap();
        assert_eq!(event.confirmed_slot, None);
        reopen_calendar_event(&mut event, "new".into(), 11).unwrap();
        assert_eq!(event.slots.last().unwrap().start, 9_000);

        assert!(confirm_calendar_event(&mut event, Some("nope"), None, None, 12).is_err());
        assert!(confirm_calendar_event(&mut event, None, None, None, 12).is_err());
    }

    #[test]
    fn proposal_dates_cant_be_edited_directly() {
        let mut event = proposal();
        assert!(
            apply_calendar_edit(
                &mut event,
                DataEditCalendarEvent {
                    start: Some(5),
                    ..Default::default()
                },
                5,
            )
            .is_err()
        );
        // Switching to all-day would leave the slots at odd times
        assert!(
            apply_calendar_edit(
                &mut event,
                DataEditCalendarEvent {
                    all_day: Some(true),
                    ..Default::default()
                },
                5,
            )
            .is_err()
        );
    }

    #[test]
    fn seeding_respects_capacity() {
        let mut event = proposal();
        event.capacity = Some(1);
        let rsvps = seed_rsvps(
            &event,
            "slot1",
            vec![
                vec_vote("late", CalendarVoteChoice::Yes, 9),
                vec_vote("early", CalendarVoteChoice::Yes, 1),
                vec_vote("unsure", CalendarVoteChoice::Maybe, 2),
                vec_vote("no", CalendarVoteChoice::No, 3),
                vote("other", "slot2", CalendarVoteChoice::Yes, 0),
            ],
            50,
        );
        let got: Vec<_> = rsvps
            .iter()
            .map(|rsvp| (rsvp.id.user.as_str(), rsvp.status))
            .collect();
        assert_eq!(
            got,
            vec![
                ("early", CalendarRsvpStatus::Going),
                ("unsure", CalendarRsvpStatus::Maybe),
                ("no", CalendarRsvpStatus::Declined),
                ("late", CalendarRsvpStatus::Maybe),
            ]
        );
    }

    fn vec_vote(user: &str, choice: CalendarVoteChoice, at: i64) -> CalendarVote {
        vote(user, "slot1", choice, at)
    }

    #[test]
    fn new_event_is_tidied() {
        let event = event();
        assert_eq!(event.title, "Game night");
        assert!(event.slots.is_empty());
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
        assert!(
            apply_calendar_edit(
                &mut event,
                DataEditCalendarEvent {
                    end: Some(0),
                    ..Default::default()
                },
                5,
            )
            .is_err()
        );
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
