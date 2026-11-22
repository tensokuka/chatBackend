use revolt_database::{
    calendar_event_access, events::client::EventV1, now_ms, publish_calendar_event, Database, User,
};
use revolt_models::v0::{self, CalendarEventStatus, CalendarRsvpKey, CalendarRsvpStatus};
use revolt_result::{create_error, Result};
use rocket::{serde::json::Json, State};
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

    // Going counts against capacity unless they were already going
    if let (Some(capacity), CalendarRsvpStatus::Going) = (event.capacity, data.status) {
        let taken: u32 = db
            .fetch_calendar_rsvps(&[event.id.clone()])
            .await?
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
    };

    db.set_calendar_rsvp(&rsvp).await?;
    publish_calendar_event(
        db,
        &event.server,
        EventV1::CalendarRsvp { rsvp: rsvp.clone() },
    )
    .await;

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

    Ok(EmptyResponse)
}
