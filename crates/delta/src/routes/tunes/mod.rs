//! Tunes: a thin proxy to the tunes agent on the Navidrome host, which
//! searches Apple Music, downloads releases with gamdl and imports them with
//! beets. The agent owns all job state; delta only checks who may do what and
//! fills in who is asking. Design: plans/02-tunes.md.
//!
//! Routes are fork-only and kept out of the OpenAPI spec (the client calls
//! them through `apiRequest`).

use std::{sync::LazyLock, time::Duration};

use revolt_database::{Database, FeatureFlag, User, is_flag_admin, require_flag};
use revolt_result::{Result, create_error};
use revolt_rocket_okapi::revolt_okapi::openapi3::OpenApi;
use rocket::{
    Request, Route,
    http::{Header, Status},
    response::{self, Responder},
    serde::json::Json,
};
use serde::Deserialize;
use serde_json::Value;

mod jobs;
mod search;

#[cfg(test)]
mod tests;

pub fn routes() -> (Vec<Route>, OpenApi) {
    (
        routes![
            search::search,
            search::artist_releases,
            jobs::list,
            jobs::fetch,
            jobs::create,
            jobs::answer,
            jobs::retry,
            jobs::cancel,
            jobs::dismiss,
            jobs::health,
            jobs::pause,
            jobs::resume,
        ],
        OpenApi::new(),
    )
}

/// How long one call to the agent may take. Searches wait on Apple; the rest
/// are local SQLite reads.
const AGENT_TIMEOUT: Duration = Duration::from_secs(20);

static HTTP: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(3))
        .timeout(AGENT_TIMEOUT)
        .build()
        .expect("tunes http client")
});

/// A response from the agent, passed on to the client
pub struct Proxied {
    status: Status,
    body: Value,
    retry_after: Option<String>,
}

impl Proxied {
    /// The agent is down, misconfigured or broken. The client shows
    /// "Music server offline".
    fn unavailable() -> Self {
        Proxied {
            status: Status::ServiceUnavailable,
            body: json!({ "type": "TunesUnavailable" }),
            retry_after: None,
        }
    }

    fn is_success(&self) -> bool {
        self.status.class().is_success()
    }
}

impl<'r> Responder<'r, 'static> for Proxied {
    fn respond_to(self, request: &'r Request<'_>) -> response::Result<'static> {
        let mut response = Json(self.body).respond_to(request)?;
        response.set_status(self.status);
        if let Some(wait) = self.retry_after {
            response.set_header(Header::new("Retry-After", wait));
        }
        Ok(response)
    }
}

/// Call the agent. Its 4xx answers (bad input, conflicts, rate limits) and
/// 502 (Apple unreachable) are passed on as they are; anything else becomes
/// 503 `TunesUnavailable`.
async fn agent(
    method: reqwest::Method,
    path: &str,
    query: &[(&str, String)],
    body: Option<Value>,
) -> Proxied {
    let config = revolt_config::config().await;
    let tunes = &config.tunes;
    if tunes.agent_url.is_empty() {
        return Proxied::unavailable();
    }

    let url = format!("{}{}", tunes.agent_url.trim_end_matches('/'), path);
    let mut request = HTTP
        .request(method, url)
        .bearer_auth(&tunes.agent_token)
        .query(query);
    if let Some(body) = body {
        request = request.json(&body);
    }

    let response = match request.send().await {
        Ok(response) => response,
        Err(error) => {
            log::warn!("tunes agent unreachable: {error}");
            return Proxied::unavailable();
        }
    };

    let status = response.status().as_u16();
    let retry_after = response
        .headers()
        .get("retry-after")
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);

    if status == 401 || status == 403 {
        log::error!("tunes agent rejected delta's token; check [tunes] agent_token");
        return Proxied::unavailable();
    }

    let passed_on = (200..300).contains(&status) || (400..500).contains(&status) || status == 502;
    if !passed_on {
        log::warn!("tunes agent answered {status}");
        return Proxied::unavailable();
    }

    match response.json::<Value>().await {
        Ok(body) => Proxied {
            status: Status::new(status),
            body,
            retry_after,
        },
        Err(error) => {
            log::warn!("tunes agent sent an unreadable body: {error}");
            Proxied::unavailable()
        }
    }
}

/// Ids we put into agent URLs: Apple ids are digits, job ids ULIDs
fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 40 && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// Who is asking, and what they may do
struct Caller {
    user: User,
    admin: bool,
}

impl Caller {
    /// Anyone with `tunes`: search and see the queue
    async fn viewer(db: &Database, user: User) -> Result<Caller> {
        require_flag(db, &user.id, FeatureFlag::Tunes).await?;
        let admin = is_flag_admin(db, &user.id).await;
        Ok(Caller { user, admin })
    }

    /// `tunes` and `tunes_requests`: add releases and act on jobs
    async fn requester(db: &Database, user: User) -> Result<Caller> {
        require_flag(db, &user.id, FeatureFlag::Tunes).await?;
        require_flag(db, &user.id, FeatureFlag::TunesRequests).await?;
        let admin = is_flag_admin(db, &user.id).await;
        Ok(Caller { user, admin })
    }

    /// Flag admins only (agent health, pausing the queue)
    async fn admin(db: &Database, user: User) -> Result<Caller> {
        if !is_flag_admin(db, &user.id).await {
            return Err(create_error!(NotPrivileged));
        }
        Ok(Caller { user, admin: true })
    }

    /// Name shown in the queue next to the caller's requests
    fn display_name(&self) -> String {
        self.user
            .display_name
            .clone()
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| self.user.username.clone())
    }

    /// Strip what only admins see (tool output kept for debugging) from a
    /// job, a job list or a create result
    fn redact(&self, mut proxied: Proxied) -> Proxied {
        if !self.admin {
            redact(&mut proxied.body);
        }
        proxied
    }
}

fn redact(body: &mut Value) {
    fn job(value: &mut Value) {
        if let Some(job) = value.as_object_mut() {
            job.remove("error_detail");
        }
    }

    job(body);
    for key in ["jobs", "created"] {
        if let Some(Value::Array(jobs)) = body.get_mut(key) {
            jobs.iter_mut().for_each(job);
        }
    }
}

/// Who added a job, as recorded by the agent
#[derive(Deserialize)]
struct JobOwner {
    requested_by: RequestedBy,
}

#[derive(Deserialize)]
struct RequestedBy {
    id: String,
}
