use revolt_database::{
    AMQP, CalendarNotice, Database, MAX_SLOTS, User, calendar_event_access, calendar_needs_vote,
    calendar_participants, confirm_calendar_event, events::client::EventV1, new_calendar_slot,
    notify_calendar_change, now_ms, publish_calendar_event, refresh_calendar_reminders,
    reopen_calendar_event, seed_rsvps, voting_open,
};
use revolt_models::v0::{self, CalendarEventStatus, CalendarRsvpKey};
use revolt_result::{Result, create_error};
use rocket::{State, serde::json::Json};
use ulid::Ulid;

use super::announce::{Announcement, announce};

/// # Vote on Calendar Event
///
/// Say which of a proposal's dates work for you. Sending no choices takes
/// your vote back.
#[openapi(tag = "Calendar")]
#[put("/events/<id>/vote", data = "<data>")]
pub async fn vote(
    db: &State<Database>,
    user: User,
    id: String,
    data: Json<v0::DataCalendarVote>,
) -> Result<Json<v0::CalendarVote>> {
    let (event, _) = calendar_event_access(db, &user, &id).await?;
    if !voting_open(&event, now_ms()) {
        return Err(create_error!(InvalidOperation));
    }

    let choices = data.into_inner().choices;
    if choices
        .keys()
        .any(|slot| !event.slots.iter().any(|s| &s.id == slot))
    {
        return Err(create_error!(InvalidOperation));
    }

    let vote = v0::CalendarVote {
        id: CalendarRsvpKey {
            event: event.id.clone(),
            user: user.id.clone(),
        },
        choices,
        updated_at: now_ms(),
    };

    if vote.choices.is_empty() {
        db.delete_calendar_vote(&vote.id).await?;
    } else {
        db.set_calendar_vote(&vote).await?;
    }

    publish_calendar_event(
        db,
        &event.server,
        EventV1::CalendarVote { vote: vote.clone() },
    )
    .await;

    Ok(Json(vote))
}

/// # Suggest Date
///
/// Add a candidate date to a proposal. Hosts always may; other members only
/// when the proposal allows suggestions.
#[openapi(tag = "Calendar")]
#[post("/events/<id>/slots", data = "<data>")]
pub async fn add_slot(
    db: &State<Database>,
    user: User,
    id: String,
    data: Json<v0::DataCalendarSlot>,
) -> Result<Json<v0::CalendarEvent>> {
    let (mut event, access) = calendar_event_access(db, &user, &id).await?;
    let host = access.can_manage(&event, &user.id);

    if !voting_open(&event, now_ms()) {
        return Err(create_error!(InvalidOperation));
    }
    if !host && !event.allow_suggestions {
        return Err(create_error!(NotPrivileged));
    }
    if event.slots.len() >= MAX_SLOTS {
        return Err(create_error!(InvalidOperation));
    }

    let data = data.into_inner();
    if event
        .slots
        .iter()
        .any(|slot| slot.start == data.start && slot.end == data.end)
    {
        return Err(create_error!(InvalidOperation));
    }

    let slot = new_calendar_slot(
        Ulid::new().to_string(),
        &data,
        event.all_day,
        (!host).then(|| user.id.clone()),
    )?;
    event.slots.push(slot);
    event.slots.sort_by_key(|slot| slot.start);
    event.updated_at = now_ms();

    db.update_calendar_event(&event).await?;
    publish_calendar_event(
        db,
        &event.server,
        EventV1::CalendarEventUpdate {
            event: event.clone(),
        },
    )
    .await;

    Ok(Json(event))
}

/// # Remove Date
///
/// Take a candidate date off a proposal. Hosts may remove any; members only
/// the ones they suggested. The last date can't be removed.
#[openapi(tag = "Calendar")]
#[delete("/events/<id>/slots/<slot>")]
pub async fn remove_slot(
    db: &State<Database>,
    user: User,
    id: String,
    slot: String,
) -> Result<Json<v0::CalendarEvent>> {
    let (mut event, access) = calendar_event_access(db, &user, &id).await?;
    if event.status != CalendarEventStatus::Proposed {
        return Err(create_error!(InvalidOperation));
    }

    let found = event
        .slots
        .iter()
        .find(|s| s.id == slot)
        .ok_or_else(|| create_error!(NotFound))?;
    let suggester = found.suggested_by.as_deref() == Some(user.id.as_str());
    if !suggester && !access.can_manage(&event, &user.id) {
        return Err(create_error!(NotPrivileged));
    }
    if event.slots.len() == 1 {
        return Err(create_error!(InvalidOperation));
    }

    event.slots.retain(|s| s.id != slot);
    event.updated_at = now_ms();

    db.update_calendar_event(&event).await?;
    publish_calendar_event(
        db,
        &event.server,
        EventV1::CalendarEventUpdate {
            event: event.clone(),
        },
    )
    .await;

    Ok(Json(event))
}

/// # Confirm Calendar Event
///
/// Pick a proposal's date. Votes on the picked date become RSVPs, which
/// people can change. Only for hosts and members with ManageServer.
#[openapi(tag = "Calendar")]
#[post("/events/<id>/confirm", data = "<data>")]
pub async fn confirm(
    db: &State<Database>,
    amqp: &State<AMQP>,
    user: User,
    id: String,
    data: Json<v0::DataConfirmCalendarEvent>,
) -> Result<Json<v0::CalendarEventResponse>> {
    let (mut event, access) = calendar_event_access(db, &user, &id).await?;
    access.require_manage(&event, &user.id)?;

    let data = data.into_inner();
    let now = now_ms();
    let slot = confirm_calendar_event(&mut event, data.slot.as_deref(), data.start, data.end, now)?;

    db.update_calendar_event(&event).await?;
    publish_calendar_event(
        db,
        &event.server,
        EventV1::CalendarEventUpdate {
            event: event.clone(),
        },
    )
    .await;

    // Answers left over from an earlier date are replaced
    let ids = [event.id.clone()];
    for rsvp in db.fetch_calendar_rsvps(&ids).await? {
        db.delete_calendar_rsvp(&rsvp.id).await?;
        publish_calendar_event(
            db,
            &event.server,
            EventV1::CalendarRsvpDelete { id: rsvp.id },
        )
        .await;
    }

    let votes = db.fetch_calendar_votes(&ids).await?;
    let rsvps = match &slot {
        Some(slot) => seed_rsvps(&event, slot, votes.clone(), now),
        None => vec![],
    };
    for rsvp in &rsvps {
        db.set_calendar_rsvp(rsvp).await?;
        publish_calendar_event(
            db,
            &event.server,
            EventV1::CalendarRsvp { rsvp: rsvp.clone() },
        )
        .await;
    }

    announce(db, amqp, &user, &event, Announcement::Confirmed).await;
    refresh_calendar_reminders(db, &event, None).await;

    let people = calendar_participants(db, &event).await.unwrap_or_default();
    notify_calendar_change(
        db,
        amqp,
        &event,
        CalendarNotice::Confirmed,
        &user.id,
        people,
    )
    .await;

    Ok(Json(v0::CalendarEventResponse {
        event,
        rsvps,
        votes,
    }))
}

/// # Reopen Calendar Event
///
/// Put a confirmed event back to voting on its dates. RSVPs are cleared;
/// votes are kept. Only for hosts and members with ManageServer.
#[openapi(tag = "Calendar")]
#[post("/events/<id>/reopen")]
pub async fn reopen(
    db: &State<Database>,
    amqp: &State<AMQP>,
    user: User,
    id: String,
) -> Result<Json<v0::CalendarEvent>> {
    let (mut event, access) = calendar_event_access(db, &user, &id).await?;
    access.require_manage(&event, &user.id)?;

    // Everyone who was coming hears about it, before their answers go
    let people = calendar_participants(db, &event).await.unwrap_or_default();

    reopen_calendar_event(&mut event, Ulid::new().to_string(), now_ms())?;
    db.update_calendar_event(&event).await?;
    publish_calendar_event(
        db,
        &event.server,
        EventV1::CalendarEventUpdate {
            event: event.clone(),
        },
    )
    .await;

    for rsvp in db.fetch_calendar_rsvps(&[event.id.clone()]).await? {
        db.delete_calendar_rsvp(&rsvp.id).await?;
        publish_calendar_event(
            db,
            &event.server,
            EventV1::CalendarRsvpDelete { id: rsvp.id },
        )
        .await;
    }

    announce(db, amqp, &user, &event, Announcement::Reopened).await;
    refresh_calendar_reminders(db, &event, None).await;
    notify_calendar_change(db, amqp, &event, CalendarNotice::Reopened, &user.id, people).await;

    Ok(Json(event))
}

/// # Calendar Summary
///
/// Proposals across your servers that still need your vote.
#[openapi(tag = "Calendar")]
#[get("/summary")]
pub async fn summary(db: &State<Database>, user: User) -> Result<Json<v0::CalendarSummary>> {
    Ok(Json(v0::CalendarSummary {
        needs_vote: calendar_needs_vote(db, &user).await?,
    }))
}
