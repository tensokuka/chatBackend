use revolt_database::{
    AMQP, CalendarNotice, Database, User, apply_calendar_edit, calendar_access,
    calendar_event_access, calendar_participants, events::client::EventV1, new_calendar_event,
    notify_calendar_change, now_ms, publish_calendar_event, refresh_calendar_reminders,
    require_members,
};
use revolt_models::v0::{self, CalendarEventStatus};
use revolt_result::{Result, create_error};
use rocket::{State, serde::json::Json};
use rocket_empty::EmptyResponse;
use ulid::Ulid;
use validator::Validate;

use super::announce::{Announcement, announce};

fn validate<T: Validate>(data: &T) -> Result<()> {
    data.validate().map_err(|error| {
        create_error!(FailedValidation {
            error: error.to_string()
        })
    })
}

/// # List Calendar Events
///
/// A server's events in a time range (proposals always), with everyone's
/// RSVPs and votes.
#[openapi(tag = "Calendar")]
#[get("/events?<options..>")]
pub async fn list(
    db: &State<Database>,
    user: User,
    options: v0::OptionsListCalendarEvents,
) -> Result<Json<v0::CalendarEventsResponse>> {
    calendar_access(db, &user, &options.server).await?;

    let events = db
        .fetch_calendar_events(&options.server, options.from, options.to)
        .await?;
    let ids: Vec<String> = events.iter().map(|event| event.id.clone()).collect();
    let rsvps = db.fetch_calendar_rsvps(&ids).await?;
    let votes = db.fetch_calendar_votes(&ids).await?;

    Ok(Json(v0::CalendarEventsResponse {
        events,
        rsvps,
        votes,
    }))
}

/// # Fetch Calendar Event
///
/// One event with everyone's RSVPs and votes.
#[openapi(tag = "Calendar")]
#[get("/events/<id>")]
pub async fn fetch(
    db: &State<Database>,
    user: User,
    id: String,
) -> Result<Json<v0::CalendarEventResponse>> {
    let (event, _) = calendar_event_access(db, &user, &id).await?;
    let ids = [event.id.clone()];
    let rsvps = db.fetch_calendar_rsvps(&ids).await?;
    let votes = db.fetch_calendar_votes(&ids).await?;
    Ok(Json(v0::CalendarEventResponse {
        event,
        rsvps,
        votes,
    }))
}

/// # Create Calendar Event
///
/// Add an event to a server's calendar: with a `start` it's set, with
/// `slots` instead members vote on the date.
#[openapi(tag = "Calendar")]
#[post("/events", data = "<data>")]
pub async fn create(
    db: &State<Database>,
    amqp: &State<AMQP>,
    user: User,
    data: Json<v0::DataCreateCalendarEvent>,
) -> Result<Json<v0::CalendarEvent>> {
    let data = data.into_inner();
    validate(&data)?;

    calendar_access(db, &user, &data.server).await?;
    require_members(db, &data.server, &data.co_hosts).await?;

    let event = new_calendar_event(Ulid::new().to_string(), &user.id, data, now_ms(), || {
        Ulid::new().to_string()
    })?;
    db.insert_calendar_event(&event).await?;

    publish_calendar_event(
        db,
        &event.server,
        EventV1::CalendarEventCreate {
            event: event.clone(),
        },
    )
    .await;

    let kind = if event.status == CalendarEventStatus::Proposed {
        Announcement::Proposed
    } else {
        Announcement::Created
    };
    announce(db, amqp, &user, &event, kind).await;
    refresh_calendar_reminders(db, &event, None).await;

    Ok(Json(event))
}

/// # Edit Calendar Event
///
/// Change an event. Only for its hosts and members with ManageServer.
#[openapi(tag = "Calendar")]
#[patch("/events/<id>", data = "<data>")]
pub async fn edit(
    db: &State<Database>,
    amqp: &State<AMQP>,
    user: User,
    id: String,
    data: Json<v0::DataEditCalendarEvent>,
) -> Result<Json<v0::CalendarEvent>> {
    let data = data.into_inner();
    validate(&data)?;

    let (mut event, access) = calendar_event_access(db, &user, &id).await?;
    access.require_manage(&event, &user.id)?;

    if event.status == CalendarEventStatus::Cancelled {
        return Err(create_error!(InvalidOperation));
    }

    if let Some(co_hosts) = &data.co_hosts {
        require_members(db, &event.server, co_hosts).await?;
    }

    let sequence = event.sequence;
    if apply_calendar_edit(&mut event, data, now_ms())? {
        db.update_calendar_event(&event).await?;
        publish_calendar_event(
            db,
            &event.server,
            EventV1::CalendarEventUpdate {
                event: event.clone(),
            },
        )
        .await;
        refresh_calendar_reminders(db, &event, None).await;

        // The time or place moved
        if event.sequence != sequence && event.status == CalendarEventStatus::Confirmed {
            let people = calendar_participants(db, &event).await.unwrap_or_default();
            notify_calendar_change(db, amqp, &event, CalendarNotice::Changed, &user.id, people)
                .await;
        }
    }

    Ok(Json(event))
}

/// # Cancel Calendar Event
///
/// Call an event off. Hosts and members with ManageServer may cancel;
/// `hard` deletes it outright and needs ManageServer.
#[openapi(tag = "Calendar")]
#[delete("/events/<id>?<hard>")]
pub async fn cancel(
    db: &State<Database>,
    amqp: &State<AMQP>,
    user: User,
    id: String,
    hard: Option<bool>,
) -> Result<EmptyResponse> {
    let (mut event, access) = calendar_event_access(db, &user, &id).await?;
    access.require_manage(&event, &user.id)?;

    if hard == Some(true) {
        if !access.manage_server {
            return Err(create_error!(NotPrivileged));
        }

        db.delete_calendar_event(&event.id).await?;
        publish_calendar_event(
            db,
            &event.server,
            EventV1::CalendarEventDelete {
                id: event.id,
                server: event.server.clone(),
            },
        )
        .await;
        return Ok(EmptyResponse);
    }

    if event.status != CalendarEventStatus::Cancelled {
        event.status = CalendarEventStatus::Cancelled;
        event.sequence += 1;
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
        announce(db, amqp, &user, &event, Announcement::Cancelled).await;
        refresh_calendar_reminders(db, &event, None).await;

        let people = calendar_participants(db, &event).await.unwrap_or_default();
        notify_calendar_change(
            db,
            amqp,
            &event,
            CalendarNotice::Cancelled,
            &user.id,
            people,
        )
        .await;
    }

    Ok(EmptyResponse)
}
