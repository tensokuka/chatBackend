use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

use axum::{
    Router,
    body::Bytes,
    extract::State,
    http::{HeaderMap, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
};
use revolt_config::overwrite_config;
use revolt_database::{FeatureFlag, edit_feature_flag};
use revolt_models::v0;
use rocket::http::{ContentType, Header, Status};
use serde_json::{Value, json};

use super::{redact, valid_id};
use crate::{rocket, util::test::TestHarness};

const TOKEN: &str = "test-agent-token-0123456789";
const SERVER: &str = "01TUNESADMINSERVER00000000";

/// A request the fake agent received
#[derive(Clone, Debug)]
struct Seen {
    method: Method,
    path: String,
    query: String,
    auth: String,
    body: Value,
}

/// Fake tunes agent
#[derive(Default)]
struct Agent {
    seen: Mutex<Vec<Seen>>,
    /// Who added job J1
    owner: Mutex<String>,
    /// Answer 500 to everything
    down: AtomicBool,
}

impl Agent {
    fn take(&self) -> Vec<Seen> {
        std::mem::take(&mut self.seen.lock().unwrap())
    }
}

fn job(id: &str, owner: &str) -> Value {
    json!({
        "id": id,
        "stage": "failed",
        "requested_by": { "id": owner, "name": "someone" },
        "error": "gamdl failed",
        "error_detail": "Traceback ...",
    })
}

async fn handle(
    State(agent): State<Arc<Agent>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let seen = Seen {
        method: method.clone(),
        path: uri.path().to_string(),
        query: uri.query().unwrap_or_default().to_string(),
        auth: headers
            .get("authorization")
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_string(),
        body: serde_json::from_slice(&body).unwrap_or(Value::Null),
    };
    agent.seen.lock().unwrap().push(seen.clone());

    if agent.down.load(Ordering::SeqCst) {
        return (StatusCode::INTERNAL_SERVER_ERROR, "boom").into_response();
    }
    if seen.auth != format!("Bearer {TOKEN}") {
        return (
            StatusCode::UNAUTHORIZED,
            axum::Json(json!({"detail": "unauthorized"})),
        )
            .into_response();
    }

    let owner = agent.owner.lock().unwrap().clone();
    let ok = |body: Value| (StatusCode::OK, axum::Json(body)).into_response();

    match (method, seen.path.as_str()) {
        (Method::GET, "/search") if seen.query.contains("slow") => (
            StatusCode::TOO_MANY_REQUESTS,
            [("Retry-After", "7")],
            axum::Json(json!({"error": "rate_limited", "retry_after": 7})),
        )
            .into_response(),
        (Method::GET, "/search") => ok(json!({"artists": [], "releases": []})),
        (Method::GET, "/artists/42/releases") => ok(json!({"artist": {}, "releases": []})),
        (Method::GET, "/jobs") => ok(json!({"jobs": [job("J1", &owner)], "paused": null})),
        (Method::GET, "/jobs/J1") => ok(job("J1", &owner)),
        (Method::POST, "/jobs") => ok(json!({
            "batch": "B1",
            "created": [{
                "id": "J2",
                "requested_by": seen.body["requested_by"],
                "error_detail": null,
            }],
            "rejected": [],
        })),
        (Method::POST, "/jobs/J1/answer" | "/jobs/J1/retry" | "/jobs/J1/cancel") => {
            ok(job("J1", &owner))
        }
        (Method::DELETE, "/jobs/J1") => ok(json!({"deleted": "J1"})),
        (Method::GET, "/health") => ok(json!({"version": "0.1.0"})),
        (Method::POST, "/queue/pause") => ok(json!({"paused": {"reason": seen.body["reason"]}})),
        (Method::POST, "/queue/resume") => ok(json!({"paused": null})),
        _ => (
            StatusCode::NOT_FOUND,
            axum::Json(json!({"detail": "job not found"})),
        )
            .into_response(),
    }
}

#[test]
fn ids_are_checked_before_reaching_agent_urls() {
    assert!(valid_id("1440825436"));
    assert!(valid_id("01JDXYZ0000000000000000000"));
    assert!(!valid_id(""));
    assert!(!valid_id("../queue/resume"));
    assert!(!valid_id("1%2F2"));
    assert!(!valid_id(&"1".repeat(41)));
}

#[test]
fn redaction_covers_jobs_lists_and_create_results() {
    let mut single = job("J1", "u");
    redact(&mut single);
    assert!(single.get("error_detail").is_none());
    assert_eq!(single["error"], "gamdl failed");

    let mut list = json!({"jobs": [job("J1", "u"), job("J2", "u")], "paused": null});
    redact(&mut list);
    assert!(
        list["jobs"]
            .as_array()
            .unwrap()
            .iter()
            .all(|j| j.get("error_detail").is_none())
    );

    let mut created = json!({"created": [job("J1", "u")], "rejected": []});
    redact(&mut created);
    assert!(created["created"][0].get("error_detail").is_none());
}

#[rocket::async_test]
async fn proxy_checks_flags_owners_and_admins() {
    // The fake agent has to be listening before the config is fixed, and the
    // config before the harness starts (it is read once and cached)
    let fake = Arc::new(Agent::default());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = Router::new().fallback(handle).with_state(fake.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    overwrite_config(|config| {
        config.tunes.agent_url = format!("http://{address}/");
        config.tunes.agent_token = TOKEN.to_string();
        config.features.flags.admin_server = SERVER.to_string();
    })
    .await;

    let harness = TestHarness::new().await;
    let (_, nobody, _) = harness.new_user().await;
    let (_, viewer, viewer_user) = harness.new_user().await;
    let (_, requests_only, requests_only_user) = harness.new_user().await;
    let (_, owner, owner_user) = harness.new_user().await;
    let (_, other, other_user) = harness.new_user().await;
    let (_, admin, admin_user) = harness.new_user().await;
    *fake.owner.lock().unwrap() = owner_user.id.clone();

    // The admin owns the flag admin server
    let (created, _) = harness.new_server(&admin_user).await;
    let mut server = created.clone();
    server.id = SERVER.to_string();
    harness.db.insert_server(&server).await.expect("server");

    let ids = |users: &[&revolt_database::User]| -> Vec<String> {
        users.iter().map(|user| user.id.clone()).collect()
    };

    for (flag, users) in [
        (
            FeatureFlag::Tunes,
            ids(&[&viewer_user, &owner_user, &other_user, &admin_user]),
        ),
        (
            FeatureFlag::TunesRequests,
            ids(&[&requests_only_user, &owner_user, &other_user, &admin_user]),
        ),
    ] {
        edit_feature_flag(
            &harness.db,
            flag,
            &v0::DataEditFeatureFlag {
                state: Some(v0::FeatureFlagRollout::Testers),
                add_testers: users,
                ..Default::default()
            },
            &admin_user.id,
        )
        .await
        .expect("flag");
    }

    let get = |path: &str, session: &revolt_database::Session| {
        harness
            .client
            .get(path.to_string())
            .header(Header::new("x-session-token", session.token.clone()))
    };
    let post = |path: &str, session: &revolt_database::Session, body: Value| {
        harness
            .client
            .post(path.to_string())
            .header(ContentType::JSON)
            .body(body.to_string())
            .header(Header::new("x-session-token", session.token.clone()))
    };

    // Without `tunes` the routes don't exist, and the agent hears nothing
    let response = get("/tunes/search?q=phoebe", &nobody).dispatch().await;
    assert_eq!(response.status(), Status::NotFound);
    assert!(fake.take().is_empty());

    // Viewers search; the query and token reach the agent
    let response = get("/tunes/search?q=phoebe%20bridgers", &viewer)
        .dispatch()
        .await;
    assert_eq!(response.status(), Status::Ok);
    let seen = fake.take();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].path, "/search");
    assert_eq!(seen[0].query, "q=phoebe+bridgers");
    assert_eq!(seen[0].auth, format!("Bearer {TOKEN}"));

    let response = get("/tunes/artists/42/releases", &viewer).dispatch().await;
    assert_eq!(response.status(), Status::Ok);
    fake.take();

    // Rate limits pass through with Retry-After
    let response = get("/tunes/search?q=slow", &viewer).dispatch().await;
    assert_eq!(response.status(), Status::TooManyRequests);
    assert_eq!(response.headers().get_one("Retry-After"), Some("7"));
    fake.take();

    // Tool output is for admins only
    let response = get("/tunes/jobs?open=true&limit=5000", &viewer)
        .dispatch()
        .await;
    assert_eq!(response.status(), Status::Ok);
    let body: Value = response.into_json().await.unwrap();
    assert!(body["jobs"][0].get("error_detail").is_none());
    assert_eq!(body["jobs"][0]["error"], "gamdl failed");
    assert_eq!(fake.take()[0].query, "open=true&limit=1000");

    let response = get("/tunes/jobs/J1", &admin).dispatch().await;
    let body: Value = response.into_json().await.unwrap();
    assert_eq!(body["error_detail"], "Traceback ...");
    fake.take();

    // Adding needs both flags
    for session in [&viewer, &requests_only] {
        let response = post("/tunes/jobs", session, json!({"releases": ["1"]}))
            .dispatch()
            .await;
        assert_eq!(response.status(), Status::NotFound);
    }
    assert!(fake.take().is_empty());

    // Who is asking comes from the session, whatever the body says
    let response = post(
        "/tunes/jobs",
        &owner,
        json!({"releases": ["1"], "requested_by": {"id": "spoofed", "name": "spoofed"}}),
    )
    .dispatch()
    .await;
    assert_eq!(response.status(), Status::Ok);
    let seen = fake.take();
    assert_eq!(seen[0].body["requested_by"]["id"], owner_user.id);
    assert_eq!(seen[0].body["requested_by"]["name"], owner_user.username);
    assert_eq!(seen[0].body["releases"], json!(["1"]));

    // Only whoever added a job, or an admin, can act on it
    let answer = json!({"kind": "asis"});
    let response = post("/tunes/jobs/J1/answer", &other, answer.clone())
        .dispatch()
        .await;
    assert_eq!(response.status(), Status::Forbidden);
    let seen = fake.take();
    assert!(seen.iter().all(|s| s.path == "/jobs/J1"), "{seen:?}");

    for session in [&owner, &admin] {
        let response = post("/tunes/jobs/J1/answer", session, answer.clone())
            .dispatch()
            .await;
        assert_eq!(response.status(), Status::Ok);
        let seen = fake.take();
        let sent = seen.last().unwrap();
        assert_eq!(sent.path, "/jobs/J1/answer");
        assert_eq!(sent.body, answer);
    }

    let response = harness
        .client
        .delete("/tunes/jobs/J1")
        .header(Header::new("x-session-token", owner.token.clone()))
        .dispatch()
        .await;
    assert_eq!(response.status(), Status::Ok);
    assert_eq!(fake.take().last().unwrap().method, Method::DELETE);

    // The agent's own 404 passes through; malformed ids never leave delta
    let response = post("/tunes/jobs/J9/retry", &owner, json!({}))
        .dispatch()
        .await;
    assert_eq!(response.status(), Status::NotFound);
    assert_eq!(fake.take().len(), 1);

    let response = post("/tunes/jobs/..%2Fqueue/cancel", &owner, json!({}))
        .dispatch()
        .await;
    assert_eq!(response.status(), Status::NotFound);
    assert!(fake.take().is_empty());

    // Health and the queue switch are for flag admins
    for path in ["/tunes/health"] {
        assert_eq!(
            get(path, &owner).dispatch().await.status(),
            Status::Forbidden
        );
        assert_eq!(get(path, &admin).dispatch().await.status(), Status::Ok);
    }
    let response = post("/tunes/queue/pause", &owner, json!({}))
        .dispatch()
        .await;
    assert_eq!(response.status(), Status::Forbidden);
    let response = post("/tunes/queue/pause", &admin, json!({}))
        .dispatch()
        .await;
    assert_eq!(response.status(), Status::Ok);
    let response = post("/tunes/queue/resume", &admin, json!({}))
        .dispatch()
        .await;
    assert_eq!(response.status(), Status::Ok);
    fake.take();

    // A broken agent reads as offline
    fake.down.store(true, Ordering::SeqCst);
    let response = get("/tunes/search?q=phoebe", &viewer).dispatch().await;
    assert_eq!(response.status(), Status::ServiceUnavailable);
    let body: Value = response.into_json().await.unwrap();
    assert_eq!(body["type"], "TunesUnavailable");
}
