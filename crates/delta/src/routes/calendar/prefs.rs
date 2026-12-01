use revolt_database::{
    Database, FeatureFlag, User, apply_calendar_prefs_edit, require_flag,
    sync_user_calendar_reminders,
};
use revolt_models::v0;
use revolt_result::{Result, create_error};
use rocket::{State, serde::json::Json};
use validator::Validate;

/// # Fetch Calendar Preferences
///
/// Your reminder and notification settings.
#[openapi(tag = "Calendar")]
#[get("/prefs")]
pub async fn fetch(db: &State<Database>, user: User) -> Result<Json<v0::CalendarPrefs>> {
    require_flag(db, &user.id, FeatureFlag::Calendar).await?;
    db.fetch_calendar_prefs(&user.id).await.map(Json)
}

/// # Edit Calendar Preferences
///
/// Change your reminder and notification settings. Reminders for events
/// you've answered are rescheduled to match.
#[openapi(tag = "Calendar")]
#[patch("/prefs", data = "<data>")]
pub async fn edit(
    db: &State<Database>,
    user: User,
    data: Json<v0::DataEditCalendarPrefs>,
) -> Result<Json<v0::CalendarPrefs>> {
    require_flag(db, &user.id, FeatureFlag::Calendar).await?;

    let data = data.into_inner();
    data.validate().map_err(|error| {
        create_error!(FailedValidation {
            error: error.to_string()
        })
    })?;

    let mut prefs = db.fetch_calendar_prefs(&user.id).await?;
    let before = prefs.clone();
    apply_calendar_prefs_edit(&mut prefs, data)?;

    if prefs != before {
        db.set_calendar_prefs(&prefs).await?;
        if let Err(error) = sync_user_calendar_reminders(db, &user.id).await {
            warn!("rescheduling reminders for {} failed: {error:?}", user.id);
        }
    }

    Ok(Json(prefs))
}
