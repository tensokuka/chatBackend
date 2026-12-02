use reqwest::Method;
use revolt_database::{Database, User};
use revolt_result::{Result, create_error};
use rocket::State;

use super::{Caller, Proxied, agent, valid_id};

/// Most characters in a search
const MAX_QUERY: usize = 200;

/// # Search Apple Music
///
/// Artists and releases (albums, EPs, singles), each release marked
/// `in_library`, `likely`, `queued` or null.
#[get("/search?<q>")]
pub async fn search(db: &State<Database>, user: User, q: &str) -> Result<Proxied> {
    Caller::viewer(db, user).await?;

    let q = q.trim();
    if q.is_empty() || q.chars().count() > MAX_QUERY {
        return Err(create_error!(InvalidOperation));
    }

    Ok(agent(Method::GET, "/search", &[("q", q.to_string())], None).await)
}

/// # Artist Releases
///
/// An artist's own releases, newest first, deluxe editions over standard.
#[get("/artists/<id>/releases")]
pub async fn artist_releases(db: &State<Database>, user: User, id: &str) -> Result<Proxied> {
    Caller::viewer(db, user).await?;

    if !valid_id(id) {
        return Err(create_error!(NotFound));
    }

    Ok(agent(Method::GET, &format!("/artists/{id}/releases"), &[], None).await)
}
