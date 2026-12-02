use reqwest::Method;
use revolt_database::{Database, User};
use revolt_result::{Result, create_error};
use rocket::{State, serde::json::Json};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Caller, JobOwner, Proxied, agent, valid_id};

/// Most releases in one request (a large discography)
const MAX_RELEASES: usize = 200;

/// Most jobs in one listing
const MAX_LIMIT: u32 = 1000;

/// # List Jobs
///
/// The shared queue and history, newest first, plus whether the queue is
/// paused. `user` limits it to one person's requests, `open` to unfinished
/// jobs.
#[get("/jobs?<user>&<open>&<limit>")]
pub async fn list(
    db: &State<Database>,
    me: User,
    user: Option<&str>,
    open: Option<bool>,
    limit: Option<u32>,
) -> Result<Proxied> {
    let caller = Caller::viewer(db, me).await?;

    let mut query = vec![];
    if let Some(user) = user {
        if !valid_id(user) {
            return Err(create_error!(InvalidOperation));
        }
        query.push(("user", user.to_string()));
    }
    if let Some(open) = open {
        query.push(("open", open.to_string()));
    }
    if let Some(limit) = limit {
        query.push(("limit", limit.clamp(1, MAX_LIMIT).to_string()));
    }

    Ok(caller.redact(agent(Method::GET, "/jobs", &query, None).await))
}

/// # Fetch Job
///
/// One job; beets' candidates are included while it waits for an answer.
#[get("/jobs/<id>")]
pub async fn fetch(db: &State<Database>, user: User, id: &str) -> Result<Proxied> {
    let caller = Caller::viewer(db, user).await?;
    if !valid_id(id) {
        return Err(create_error!(NotFound));
    }

    Ok(caller.redact(agent(Method::GET, &format!("/jobs/{id}"), &[], None).await))
}

/// Releases to add
#[derive(Deserialize)]
pub struct DataCreateJobs {
    /// Apple collection ids
    releases: Vec<String>,
}

/// # Add Releases
///
/// Queue releases for download. The agent answers with the jobs it created
/// and the ids it rejected (`invalid_id`, `not_found`, `already_queued`,
/// `in_library`, `too_many_open_jobs`).
#[post("/jobs", data = "<data>")]
pub async fn create(
    db: &State<Database>,
    user: User,
    data: Json<DataCreateJobs>,
) -> Result<Proxied> {
    let caller = Caller::requester(db, user).await?;

    let releases = data.into_inner().releases;
    if releases.is_empty() || releases.len() > MAX_RELEASES {
        return Err(create_error!(InvalidOperation));
    }

    // Who is asking always comes from the session, never the client
    let body = json!({
        "requested_by": { "id": caller.user.id, "name": caller.display_name() },
        "releases": releases,
    });

    Ok(caller.redact(agent(Method::POST, "/jobs", &[], Some(body)).await))
}

/// Check that the caller may act on a job: whoever added it, or a flag
/// admin. Passes the agent's answer on when the job can't be read.
async fn own_job(caller: &Caller, id: &str) -> Result<std::result::Result<(), Proxied>> {
    if !valid_id(id) {
        return Err(create_error!(NotFound));
    }

    let job = agent(Method::GET, &format!("/jobs/{id}"), &[], None).await;
    if !job.is_success() {
        return Ok(Err(job));
    }

    if caller.admin {
        return Ok(Ok(()));
    }

    match serde_json::from_value::<JobOwner>(job.body) {
        Ok(owner) if owner.requested_by.id == caller.user.id => Ok(Ok(())),
        Ok(_) => Err(create_error!(NotPrivileged)),
        Err(_) => Ok(Err(Proxied::unavailable())),
    }
}

/// Run an action on a job the caller may act on
async fn job_action(
    db: &Database,
    user: User,
    id: &str,
    method: Method,
    action: &str,
    body: Option<Value>,
) -> Result<Proxied> {
    let caller = Caller::requester(db, user).await?;
    if let Err(proxied) = own_job(&caller, id).await? {
        return Ok(caller.redact(proxied));
    }

    Ok(caller.redact(agent(method, &format!("/jobs/{id}{action}"), &[], body).await))
}

/// # Answer Job
///
/// Tell beets what to do with a release it wasn't sure about:
/// `{kind: "candidate" | "mbid", value}`, `{kind: "search", artist, album}`,
/// `{kind: "asis"}` or `{kind: "skip"}`.
#[post("/jobs/<id>/answer", data = "<data>")]
pub async fn answer(
    db: &State<Database>,
    user: User,
    id: &str,
    data: Json<Value>,
) -> Result<Proxied> {
    let data = data.into_inner();
    if !data.is_object() {
        return Err(create_error!(InvalidOperation));
    }

    job_action(db, user, id, Method::POST, "/answer", Some(data)).await
}

/// # Retry Job
///
/// Queue a failed job again.
#[post("/jobs/<id>/retry")]
pub async fn retry(db: &State<Database>, user: User, id: &str) -> Result<Proxied> {
    job_action(db, user, id, Method::POST, "/retry", None).await
}

/// # Cancel Job
///
/// Take a queued job out of the queue.
#[post("/jobs/<id>/cancel")]
pub async fn cancel(db: &State<Database>, user: User, id: &str) -> Result<Proxied> {
    job_action(db, user, id, Method::POST, "/cancel", None).await
}

/// # Dismiss Job
///
/// Remove a finished job from the history.
#[delete("/jobs/<id>")]
pub async fn dismiss(db: &State<Database>, user: User, id: &str) -> Result<Proxied> {
    job_action(db, user, id, Method::DELETE, "", None).await
}

/// # Agent Health
///
/// Versions, job counts, pause state and free disk. Flag admins only.
#[get("/health")]
pub async fn health(db: &State<Database>, user: User) -> Result<Proxied> {
    Caller::admin(db, user).await?;
    Ok(agent(Method::GET, "/health", &[], None).await)
}

/// Why the queue is paused
#[derive(Deserialize)]
pub struct DataPause {
    #[serde(default)]
    reason: Option<String>,
}

/// # Pause Queue
///
/// Stop starting new jobs. Flag admins only.
#[post("/queue/pause", data = "<data>")]
pub async fn pause(db: &State<Database>, user: User, data: Json<DataPause>) -> Result<Proxied> {
    Caller::admin(db, user).await?;
    let reason = data
        .into_inner()
        .reason
        .map(|reason| reason.chars().take(200).collect::<String>())
        .filter(|reason| !reason.trim().is_empty())
        .unwrap_or_else(|| "Paused by an admin".to_string());

    Ok(agent(
        Method::POST,
        "/queue/pause",
        &[],
        Some(json!({ "reason": reason })),
    )
    .await)
}

/// # Resume Queue
///
/// Start jobs again, for example after refreshing Apple Music cookies. Flag
/// admins only.
#[post("/queue/resume")]
pub async fn resume(db: &State<Database>, user: User) -> Result<Proxied> {
    Caller::admin(db, user).await?;
    Ok(agent(Method::POST, "/queue/resume", &[], None).await)
}
