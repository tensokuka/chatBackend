use revolt_database::{edit_feature_flag, events::client::EventV1, FeatureFlag, Member};
use revolt_models::v0;
use rocket::http::{ContentType, Header, Status};
use rocket::local::asynchronous::LocalResponse;
use serde_json::json;

use crate::util::test::{PubSubTestHelper, TestHarness};

async fn make_testers(harness: &TestHarness, users: &[&str]) {
    edit_feature_flag(
        &harness.db,
        FeatureFlag::Calendar,
        &v0::DataEditFeatureFlag {
            state: Some(v0::FeatureFlagRollout::Testers),
            add_testers: users.iter().map(|id| id.to_string()).collect(),
            ..Default::default()
        },
        users[0],
    )
    .await
    .expect("flag");
}

fn new_event(server: &str) -> serde_json::Value {
    json!({
        "server": server,
        "title": "Game night",
        "description": "Bring snacks",
        "location": { "name": "Ana's place" },
        "timezone": "America/Chicago",
        "start": 1_800_000_000_000_i64,
        "end": 1_800_010_800_000_i64,
    })
}

async fn send<'a>(
    harness: &'a TestHarness,
    token: &str,
    method: &str,
    path: &str,
    body: Option<serde_json::Value>,
) -> LocalResponse<'a> {
    let mut request = match method {
        "GET" => harness.client.get(path.to_string()),
        "POST" => harness.client.post(path.to_string()),
        "PATCH" => harness.client.patch(path.to_string()),
        "PUT" => harness.client.put(path.to_string()),
        "DELETE" => harness.client.delete(path.to_string()),
        _ => unreachable!(),
    }
    .header(Header::new("x-session-token", token.to_string()));

    if let Some(body) = body {
        request = request.header(ContentType::JSON).body(body.to_string());
    }

    request.dispatch().await
}

#[rocket::async_test]
async fn outsiders_and_non_testers_see_nothing() {
    let harness = TestHarness::new().await;
    let (_, owner_session, owner) = harness.new_user().await;
    let (_, outsider_session, outsider) = harness.new_user().await;
    let (server, _) = harness.new_server(&owner).await;
    Member::create(&harness.db, &server, &owner, None)
        .await
        .expect("owner");

    // Flag off for the owner: the calendar doesn't exist
    let response = send(
        &harness,
        &owner_session.token,
        "POST",
        "/calendar/events",
        Some(new_event(&server.id)),
    )
    .await;
    assert_eq!(response.status(), Status::NotFound);

    make_testers(&harness, &[&owner.id, &outsider.id]).await;

    let response = send(
        &harness,
        &owner_session.token,
        "POST",
        "/calendar/events",
        Some(new_event(&server.id)),
    )
    .await;
    assert_eq!(response.status(), Status::Ok);
    let event: v0::CalendarEvent = response.into_json().await.expect("event");

    // A tester who isn't a member can't see the server's calendar or events
    for path in [
        format!("/calendar/events?server={}", server.id),
        format!("/calendar/events/{}", event.id),
        format!("/calendar/servers/{}/settings", server.id),
    ] {
        let response = send(&harness, &outsider_session.token, "GET", &path, None).await;
        assert_eq!(response.status(), Status::NotFound, "{path}");
    }
}

#[rocket::async_test]
async fn hosts_manage_and_members_rsvp() {
    let harness = TestHarness::new().await;
    let (_, owner_session, owner) = harness.new_user().await;
    let (_, member_session, member) = harness.new_user().await;
    let (_, other_session, other) = harness.new_user().await;
    let (server, channels) = harness.new_server(&owner).await;
    Member::create(&harness.db, &server, &owner, None)
        .await
        .expect("owner");
    for user in [&member, &other] {
        Member::create(&harness.db, &server, user, None)
            .await
            .expect("member");
    }
    make_testers(&harness, &[&owner.id, &member.id, &other.id]).await;

    // Testers who are members hear about new events live
    let mut member_events = PubSubTestHelper::new(&member.id).await;

    // A plain member creates an event, making the other member a co-host
    let mut body = new_event(&server.id);
    body["co_hosts"] = json!([other.id]);
    body["capacity"] = json!(2);
    let response = send(
        &harness,
        &member_session.token,
        "POST",
        "/calendar/events",
        Some(body),
    )
    .await;
    assert_eq!(response.status(), Status::Ok);
    let event: v0::CalendarEvent = response.into_json().await.expect("event");
    assert_eq!(event.creator, member.id);
    assert_eq!(event.co_hosts, vec![other.id.clone()]);

    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        member_events.wait_for_event(|e| matches!(e, EventV1::CalendarEventCreate { .. })),
    )
    .await
    .expect("CalendarEventCreate");

    // Co-hosts can only be members
    let mut body = new_event(&server.id);
    body["co_hosts"] = json!(["01NOTAMEMBER00000000000000"]);
    let response = send(
        &harness,
        &member_session.token,
        "POST",
        "/calendar/events",
        Some(body),
    )
    .await;
    assert_eq!(response.status(), Status::BadRequest);

    // Bad times are rejected
    let mut body = new_event(&server.id);
    body["end"] = json!(1);
    let response = send(
        &harness,
        &member_session.token,
        "POST",
        "/calendar/events",
        Some(body),
    )
    .await;
    assert_eq!(response.status(), Status::BadRequest);

    let path = format!("/calendar/events/{}", event.id);

    // The co-host and the owner (ManageServer) can edit; time changes bump the sequence
    let response = send(
        &harness,
        &other_session.token,
        "PATCH",
        &path,
        Some(json!({ "start": 1_800_003_600_000_i64 })),
    )
    .await;
    assert_eq!(response.status(), Status::Ok);
    let edited: v0::CalendarEvent = response.into_json().await.expect("event");
    assert_eq!(edited.sequence, 1);

    let response = send(
        &harness,
        &owner_session.token,
        "PATCH",
        &path,
        Some(json!({ "title": "Board games", "remove": ["Location"] })),
    )
    .await;
    assert_eq!(response.status(), Status::Ok);
    let edited: v0::CalendarEvent = response.into_json().await.expect("event");
    assert_eq!(edited.title, "Board games");
    assert_eq!(edited.location, None);

    // RSVPs, with capacity (guests count against it)
    let rsvp = format!("{path}/rsvp");
    let response = send(
        &harness,
        &owner_session.token,
        "PUT",
        &rsvp,
        Some(json!({ "status": "going", "guests": 3 })),
    )
    .await;
    assert_eq!(response.status(), Status::Ok);
    let answer: v0::CalendarRsvp = response.into_json().await.expect("rsvp");
    assert_eq!(answer.guests, 0, "guests aren't allowed on this event");

    let response = send(
        &harness,
        &member_session.token,
        "PUT",
        &rsvp,
        Some(json!({ "status": "going" })),
    )
    .await;
    assert_eq!(response.status(), Status::Ok);
    let response = send(
        &harness,
        &other_session.token,
        "PUT",
        &rsvp,
        Some(json!({ "status": "going" })),
    )
    .await;
    assert_eq!(response.status(), Status::BadRequest, "event is full");
    let response = send(
        &harness,
        &other_session.token,
        "PUT",
        &rsvp,
        Some(json!({ "status": "maybe", "note": "maybe late" })),
    )
    .await;
    assert_eq!(response.status(), Status::Ok);

    let response = send(
        &harness,
        &member_session.token,
        "GET",
        &format!("/calendar/events?server={}", server.id),
        None,
    )
    .await;
    let listed: v0::CalendarEventsResponse = response.into_json().await.expect("list");
    assert_eq!(listed.events.len(), 1);
    assert_eq!(listed.rsvps.len(), 3);

    // Out of range
    let response = send(
        &harness,
        &member_session.token,
        "GET",
        &format!("/calendar/events?server={}&from=1900000000000", server.id),
        None,
    )
    .await;
    let listed: v0::CalendarEventsResponse = response.into_json().await.expect("list");
    assert!(listed.events.is_empty());

    let response = send(&harness, &member_session.token, "DELETE", &rsvp, None).await;
    assert_eq!(response.status(), Status::NoContent);

    // Only the owner has ManageServer: others can't change settings or hard-delete
    let settings = format!("/calendar/servers/{}/settings", server.id);
    let response = send(
        &harness,
        &member_session.token,
        "PATCH",
        &settings,
        Some(json!({ "events_channel": channels[0].id() })),
    )
    .await;
    assert_eq!(response.status(), Status::Forbidden);
    let response = send(
        &harness,
        &owner_session.token,
        "PATCH",
        &settings,
        Some(json!({ "events_channel": "01NOTACHANNEL0000000000000" })),
    )
    .await;
    assert_eq!(response.status(), Status::BadRequest);
    let response = send(
        &harness,
        &owner_session.token,
        "PATCH",
        &settings,
        Some(json!({ "events_channel": channels[0].id() })),
    )
    .await;
    assert_eq!(response.status(), Status::Ok);
    let response = send(&harness, &member_session.token, "GET", &settings, None).await;
    let saved: v0::CalendarSettings = response.into_json().await.expect("settings");
    assert_eq!(saved.events_channel.as_deref(), Some(channels[0].id()));

    let response = send(
        &harness,
        &member_session.token,
        "DELETE",
        &format!("{path}?hard=true"),
        None,
    )
    .await;
    assert_eq!(response.status(), Status::Forbidden);

    // Cancelling is soft, and a cancelled event takes no RSVPs or edits
    let response = send(&harness, &member_session.token, "DELETE", &path, None).await;
    assert_eq!(response.status(), Status::NoContent);
    let response = send(&harness, &member_session.token, "GET", &path, None).await;
    let fetched: v0::CalendarEventResponse = response.into_json().await.expect("event");
    assert_eq!(fetched.event.status, v0::CalendarEventStatus::Cancelled);
    let response = send(
        &harness,
        &other_session.token,
        "PUT",
        &rsvp,
        Some(json!({ "status": "going" })),
    )
    .await;
    assert_eq!(response.status(), Status::BadRequest);

    // A hard delete removes it
    let response = send(
        &harness,
        &owner_session.token,
        "DELETE",
        &format!("{path}?hard=true"),
        None,
    )
    .await;
    assert_eq!(response.status(), Status::NoContent);
    let response = send(&harness, &member_session.token, "GET", &path, None).await;
    assert_eq!(response.status(), Status::NotFound);
}

#[rocket::async_test]
async fn non_hosts_cannot_edit() {
    let harness = TestHarness::new().await;
    let (_, owner_session, owner) = harness.new_user().await;
    let (_, member_session, member) = harness.new_user().await;
    let (server, _) = harness.new_server(&owner).await;
    Member::create(&harness.db, &server, &owner, None)
        .await
        .expect("owner");
    Member::create(&harness.db, &server, &member, None)
        .await
        .expect("member");
    make_testers(&harness, &[&owner.id, &member.id]).await;

    let response = send(
        &harness,
        &owner_session.token,
        "POST",
        "/calendar/events",
        Some(new_event(&server.id)),
    )
    .await;
    let event: v0::CalendarEvent = response.into_json().await.expect("event");
    let path = format!("/calendar/events/{}", event.id);

    let response = send(
        &harness,
        &member_session.token,
        "PATCH",
        &path,
        Some(json!({ "title": "Mine now" })),
    )
    .await;
    assert_eq!(response.status(), Status::Forbidden);
    let response = send(&harness, &member_session.token, "DELETE", &path, None).await;
    assert_eq!(response.status(), Status::Forbidden);
}
