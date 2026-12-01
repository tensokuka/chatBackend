use revolt_database::{
    Database, User, calendar_event_access, clean_reminder_offsets, events::client::EventV1, now_ms,
    publish_calendar_event, refresh_calendar_reminders,
};
use revolt_models::v0::{self, CalendarEventStatus, CalendarRsvpKey, CalendarRsvpStatus};
use revolt_result::{Result, create_error};
use rocket::{State, serde::json::Json};
use rocket_empty::EmptyResponse;
use validator::Validate;

/// # RSVP to Calendar Event
///
/// Say whether you're coming.
#[openapi(tag = "Calendar")]
#[put("/events/<id>/rsvp", data = "<data>")]
pub async fn set(
    db: &State<Database>,
    user: User,
    id: String,
    data: Json<v0::DataCalendarRsvp>,
) -> Result<Json<v0::CalendarRsvp>> {
    let data = data.into_inner();
    data.validate().map_err(|error| {
        create_error!(FailedValidation {
            error: error.to_string()
        })
    })?;

    let (event, _) = calendar_event_access(db, &user, &id).await?;
    if event.status != CalendarEventStatus::Confirmed {
        return Err(create_error!(InvalidOperation));
    }

    let guests = if event.allow_guests { data.guests } else { 0 };
    let key = CalendarRsvpKey {
        event: event.id.clone(),
        user: user.id.clone(),
    };

    let answers = db.fetch_calendar_rsvps(&[event.id.clone()]).await?;
    let existing = answers.iter().find(|rsvp| rsvp.id == key).cloned();

    // Going counts against capacity unless they were already going
    if let (Some(capacity), CalendarRsvpStatus::Going) = (event.capacity, data.status) {
        let taken: u32 = answers
            .iter()
            .filter(|rsvp| rsvp.status == CalendarRsvpStatus::Going && rsvp.id != key)
            .map(|rsvp| 1 + rsvp.guests as u32)
            .sum();

        if taken + 1 + guests as u32 > capacity as u32 {
            return Err(create_error!(InvalidOperation));
        }
    }

    let rsvp = v0::CalendarRsvp {
        id: key,
        status: data.status,
        guests,
        note: data.note.trim().to_string(),
        updated_at: now_ms(),
        reminders: existing.and_then(|rsvp| rsvp.reminders),
    };

    db.set_calendar_rsvp(&rsvp).await?;
    publish_calendar_event(
        db,
        &event.server,
        EventV1::CalendarRsvp { rsvp: rsvp.clone() },
    )
    .await;
    refresh_calendar_reminders(db, &event, Some(&user.id)).await;

    Ok(Json(rsvp))
}

/// # Set Event Reminders
///
/// Choose your own reminders for an event you've answered, in minutes
/// before it starts; none goes back to your defaults, an empty list turns
/// them off.
#[openapi(tag = "Calendar")]
#[put("/events/<id>/reminders", data = "<data>")]
pub async fn reminders(
    db: &State<Database>,
    user: User,
    id: String,
    data: Json<v0::DataCalendarReminders>,
) -> Result<Json<v0::CalendarRsvp>> {
    let data = data.into_inner();
    data.validate().map_err(|error| {
        create_error!(FailedValidation {
            error: error.to_string()
        })
    })?;

    let (event, _) = calendar_event_access(db, &user, &id).await?;
    let mut rsvp = db
        .fetch_calendar_rsvps(&[event.id.clone()])
        .await?
        .into_iter()
        .find(|rsvp| rsvp.id.user == user.id)
        .ok_or_else(|| create_error!(NotFound))?;

    rsvp.reminders = data
        .reminders
        .as_deref()
        .map(clean_reminder_offsets)
        .transpose()?;

    db.set_calendar_rsvp(&rsvp).await?;
    publish_calendar_event(
        db,
        &event.server,
        EventV1::CalendarRsvp { rsvp: rsvp.clone() },
    )
    .await;
    refresh_calendar_reminders(db, &event, Some(&user.id)).await;

    Ok(Json(rsvp))
}

/// # Remove RSVP
///
/// Withdraw your answer to an event.
#[openapi(tag = "Calendar")]
#[delete("/events/<id>/rsvp")]
pub async fn remove(db: &State<Database>, user: User, id: String) -> Result<EmptyResponse> {
    let (event, _) = calendar_event_access(db, &user, &id).await?;
    let key = CalendarRsvpKey {
        event: event.id.clone(),
        user: user.id.clone(),
    };

    db.delete_calendar_rsvp(&key).await?;
    publish_calendar_event(db, &event.server, EventV1::CalendarRsvpDelete { id: key }).await;
    refresh_calendar_reminders(db, &event, Some(&user.id)).await;

    Ok(EmptyResponse)
}
