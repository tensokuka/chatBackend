use revolt_database::{Database, User, is_flag_admin, list_feature_flags};
use revolt_models::v0;
use revolt_result::{Result, create_error};
use rocket::{State, serde::json::Json};

/// # List Feature Flags
///
/// List every feature flag with its rollout. Only for flag admins.
#[openapi(tag = "Feature Flags")]
#[get("/")]
pub async fn list(db: &State<Database>, user: User) -> Result<Json<Vec<v0::FeatureFlag>>> {
    if !is_flag_admin(db, &user.id).await {
        return Err(create_error!(NotPrivileged));
    }

    list_feature_flags(db).await.map(Json)
}
