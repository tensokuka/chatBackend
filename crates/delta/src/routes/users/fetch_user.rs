use revolt_database::{
    Database, User,
    util::{permissions::DatabasePermissionQuery, reference::Reference},
};
use revolt_models::v0;

use revolt_permissions::{UserPermission, calculate_user_permissions};
use revolt_result::Result;
use rocket::{State, serde::json::Json};

/// # Fetch User
///
/// Retrieve a user's information.
#[openapi(tag = "User Information")]
#[get("/<target>")]
pub async fn fetch(
    db: &State<Database>,
    user: User,
    target: Reference<'_>,
) -> Result<Json<v0::User>> {
    if user.id == target.id {
        return Ok(Json(user.into_self(false).await));
    }

    let target = target.as_user(db).await?;

    let mut query = DatabasePermissionQuery::new(db, &user).user(&target);
    calculate_user_permissions(&mut query)
        .await
        .throw_if_lacking_user_permission(UserPermission::Access)?;

    Ok(Json(target.into(db, &user).await))
}
