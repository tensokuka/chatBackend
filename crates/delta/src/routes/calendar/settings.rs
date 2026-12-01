use revolt_database::{Database, User, calendar_access};
use revolt_models::v0;
use revolt_result::{Result, create_error};
use rocket::{State, serde::json::Json};

/// # Fetch Calendar Settings
///
/// A server's calendar settings.
#[openapi(tag = "Calendar")]
#[get("/servers/<server>/settings")]
pub async fn fetch(
    db: &State<Database>,
    user: User,
    server: String,
) -> Result<Json<v0::CalendarSettings>> {
    calendar_access(db, &user, &server).await?;
    db.fetch_calendar_settings(&server).await.map(Json)
}

/// # Edit Calendar Settings
///
/// Choose where event announcements go. Needs ManageServer.
#[openapi(tag = "Calendar")]
#[patch("/servers/<server>/settings", data = "<data>")]
pub async fn edit(
    db: &State<Database>,
    user: User,
    server: String,
    data: Json<v0::DataEditCalendarSettings>,
) -> Result<Json<v0::CalendarSettings>> {
    let access = calendar_access(db, &user, &server).await?;
    if !access.manage_server {
        return Err(create_error!(NotPrivileged));
    }

    let data = data.into_inner();
    if let Some(channel) = &data.events_channel {
        if !access.server.channels.contains(channel) {
            return Err(create_error!(InvalidOperation));
        }
    }

    let settings = v0::CalendarSettings {
        server,
        events_channel: data.events_channel,
    };
    db.set_calendar_settings(&settings).await?;
    Ok(Json(settings))
}
