use revolt_database::{FeatureFlag, Member, edit_feature_flag, events::client::EventV1};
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

async fn server_with_members(
    harness: &TestHarness,
    count: usize,
) -> (
    revolt_database::Server,
    Vec<revolt_database::Channel>,
    Vec<(String, revolt_database::User)>,
) {
    let (_, owner_session, owner) = harness.new_user().await;
    let (server, channels) = harness.new_server(&owner).await;
    let mut users = vec![(owner_session.token, owner)];
    for _ in 1..count {
        let (_, session, user) = harness.new_user().await;
        users.push((session.token, user));
    }
    for (_, user) in &users {
        Member::create(&harness.db, &server, user, None)
            .await
            .expect("member");
    }
    let ids: Vec<&str> = users.iter().map(|(_, user)| user.id.as_str()).collect();
    make_testers(harness, &ids).await;
    (server, channels, users)
}

fn new_proposal(server: &str) -> serde_json::Value {
    json!({
        "server": server,
        "title": "Game night",
        "timezone": "America/Chicago",
        "slots": [
            { "start": 1_800_000_000_000_i64, "end": 1_800_010_800_000_i64 },
            { "start": 1_800_086_400_000_i64 },
        ],
        "capacity": 1,
        "announce": true,
    })
}

#[rocket::async_test]
async fn proposals_vote_confirm_and_reopen() {
    let harness = TestHarness::new().await;
    let (server, channels, users) = server_with_members(&harness, 3).await;
    let [(owner, _), (member, member_user), (other, other_user)] = &users[..] else {
        unreachable!()
    };

    // Announcements go to the events channel
    let settings = format!("/calendar/servers/{}/settings", server.id);
    let response = send(
        &harness,
        owner,
        "PATCH",
        &settings,
        Some(json!({ "events_channel": channels[0].id() })),
    )
    .await;
    assert_eq!(response.status(), Status::Ok);

    // A proposal can't also have a date
    let mut body = new_proposal(&server.id);
    body["start"] = json!(1_800_000_000_000_i64);
    let response = send(&harness, member, "POST", "/calendar/events", Some(body)).await;
    assert_eq!(response.status(), Status::BadRequest);

    let response = send(
        &harness,
        member,
        "POST",
        "/calendar/events",
        Some(new_proposal(&server.id)),
    )
    .await;
    assert_eq!(response.status(), Status::Ok);
    let event: v0::CalendarEvent = response.into_json().await.expect("event");
    assert_eq!(event.status, v0::CalendarEventStatus::Proposed);
    assert_eq!(event.slots.len(), 2);
    let (first, second) = (event.slots[0].id.clone(), event.slots[1].id.clone());
    let path = format!("/calendar/events/{}", event.id);

    // The announcement was posted by the creator, with a link to the event
    let response = send(
        &harness,
        owner,
        "GET",
        &format!("/channels/{}/messages", channels[0].id()),
        None,
    )
    .await;
    let messages: Vec<v0::Message> = response.into_json().await.expect("messages");
    let announcement = messages
        .iter()
        .find(|m| {
            m.content
                .as_deref()
                .is_some_and(|c| c.contains(&format!("/calendar/event/{}", event.id)))
        })
        .expect("announcement");
    assert_eq!(announcement.author, member_user.id);

    // Everyone still has to vote
    let response = send(&harness, other, "GET", "/calendar/summary", None).await;
    let summary: v0::CalendarSummary = response.into_json().await.expect("summary");
    assert_eq!(summary.needs_vote, vec![event.id.clone()]);

    // No RSVPs while voting; votes only on real slots
    let response = send(
        &harness,
        other,
        "PUT",
        &format!("{path}/rsvp"),
        Some(json!({ "status": "going" })),
    )
    .await;
    assert_eq!(response.status(), Status::BadRequest);
    let response = send(
        &harness,
        other,
        "PUT",
        &format!("{path}/vote"),
        Some(json!({ "choices": { "nope": "yes" } })),
    )
    .await;
    assert_eq!(response.status(), Status::BadRequest);

    for (token, first_choice) in [(other, "yes"), (owner, "yes"), (member, "maybe")] {
        let response = send(
            &harness,
            token,
            "PUT",
            &format!("{path}/vote"),
            Some(json!({ "choices": { &first: first_choice, &second: "no" } })),
        )
        .await;
        assert_eq!(response.status(), Status::Ok);
    }
    let response = send(&harness, other, "GET", "/calendar/summary", None).await;
    let summary: v0::CalendarSummary = response.into_json().await.expect("summary");
    assert!(summary.needs_vote.is_empty());

    // Suggestions are off: only hosts add dates
    let slots = format!("{path}/slots");
    let slot = json!({ "start": 1_800_172_800_000_i64 });
    let response = send(&harness, other, "POST", &slots, Some(slot.clone())).await;
    assert_eq!(response.status(), Status::Forbidden);
    let response = send(&harness, member, "POST", &slots, Some(slot)).await;
    assert_eq!(response.status(), Status::Ok);
    let with_third: v0::CalendarEvent = response.into_json().await.expect("event");
    assert_eq!(with_third.slots.len(), 3);
    let third = &with_third.slots[2].id;
    let response = send(&harness, other, "DELETE", &format!("{slots}/{third}"), None).await;
    assert_eq!(response.status(), Status::Forbidden);
    let response = send(
        &harness,
        member,
        "DELETE",
        &format!("{slots}/{third}"),
        None,
    )
    .await;
    assert_eq!(response.status(), Status::Ok);

    // Only hosts confirm
    let confirm = format!("{path}/confirm");
    let response = send(
        &harness,
        other,
        "POST",
        &confirm,
        Some(json!({ "slot": &first })),
    )
    .await;
    assert_eq!(response.status(), Status::Forbidden);

    let response = send(
        &harness,
        member,
        "POST",
        &confirm,
        Some(json!({ "slot": &first })),
    )
    .await;
    assert_eq!(response.status(), Status::Ok);
    let confirmed: v0::CalendarEventResponse = response.into_json().await.expect("event");
    assert_eq!(confirmed.event.status, v0::CalendarEventStatus::Confirmed);
    assert_eq!(confirmed.event.start, Some(1_800_000_000_000));

    // Votes became RSVPs; capacity 1 means the second "yes" is a Maybe
    let status_of = |user: &str| {
        confirmed
            .rsvps
            .iter()
            .find(|rsvp| rsvp.id.user == user)
            .map(|rsvp| rsvp.status)
    };
    assert_eq!(
        status_of(&other_user.id),
        Some(v0::CalendarRsvpStatus::Going)
    );
    assert_eq!(
        status_of(&users[0].1.id),
        Some(v0::CalendarRsvpStatus::Maybe)
    );
    assert_eq!(
        status_of(&member_user.id),
        Some(v0::CalendarRsvpStatus::Maybe)
    );

    // Voting is over
    let response = send(
        &harness,
        other,
        "PUT",
        &format!("{path}/vote"),
        Some(json!({ "choices": { &first: "no" } })),
    )
    .await;
    assert_eq!(response.status(), Status::BadRequest);

    // Reopening goes back to voting and clears RSVPs, keeping votes
    let response = send(&harness, member, "POST", &format!("{path}/reopen"), None).await;
    assert_eq!(response.status(), Status::Ok);
    let response = send(&harness, other, "GET", &path, None).await;
    let reopened: v0::CalendarEventResponse = response.into_json().await.expect("event");
    assert_eq!(reopened.event.status, v0::CalendarEventStatus::Proposed);
    assert!(reopened.rsvps.is_empty());
    assert_eq!(reopened.votes.len(), 3);
}

#[rocket::async_test]
async fn leaving_drops_answers() {
    use revolt_database::RemovalIntention;

    let harness = TestHarness::new().await;
    let (server, _, users) = server_with_members(&harness, 2).await;
    let [(owner, _), (member, member_user)] = &users[..] else {
        unreachable!()
    };

    let response = send(
        &harness,
        owner,
        "POST",
        "/calendar/events",
        Some(new_proposal(&server.id)),
    )
    .await;
    let proposal: v0::CalendarEvent = response.into_json().await.expect("event");
    let response = send(
        &harness,
        owner,
        "POST",
        "/calendar/events",
        Some(new_event(&server.id)),
    )
    .await;
    let fixed: v0::CalendarEvent = response.into_json().await.expect("event");

    let first = &proposal.slots[0].id;
    send(
        &harness,
        member,
        "PUT",
        &format!("/calendar/events/{}/vote", proposal.id),
        Some(json!({ "choices": { first: "yes" } })),
    )
    .await;
    send(
        &harness,
        member,
        "PUT",
        &format!("/calendar/events/{}/rsvp", fixed.id),
        Some(json!({ "status": "going" })),
    )
    .await;

    let ids = [proposal.id.clone(), fixed.id.clone()];
    assert_eq!(
        harness.db.fetch_calendar_votes(&ids).await.unwrap().len(),
        1
    );
    assert_eq!(
        harness.db.fetch_calendar_rsvps(&ids).await.unwrap().len(),
        1
    );

    let membership = harness
        .db
        .fetch_member(&server.id, &member_user.id)
        .await
        .expect("member");
    membership
        .remove(&harness.db, &server, RemovalIntention::Leave, true)
        .await
        .expect("leave");

    assert!(
        harness
            .db
            .fetch_calendar_votes(&ids)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        harness
            .db
            .fetch_calendar_rsvps(&ids)
            .await
            .unwrap()
            .is_empty()
    );
}

#[rocket::async_test]
async fn reminders_follow_answers_and_prefs() {
    use revolt_database::{
        CalendarNotice, CalendarReminderKind, now_ms, prepare_calendar_notice,
        prepare_calendar_reminder,
    };

    const START: i64 = 1_800_000_000_000;
    const MINUTE: i64 = 60_000;
    let reminders = |harness: &TestHarness, event: String, user: String| {
        let db = harness.db.clone();
        async move {
            db.fetch_calendar_reminders(&event)
                .await
                .expect("reminders")
                .into_iter()
                .filter(|job| {
                    job.user.as_deref() == Some(user.as_str())
                        && job.state == revolt_database::CalendarReminderState::Pending
                })
                .map(|job| START - job.fire_at)
                .collect::<Vec<i64>>()
        }
    };

    let harness = TestHarness::new().await;
    let (server, _, users) = server_with_members(&harness, 3).await;
    let [
        (owner, owner_user),
        (member, member_user),
        (other, other_user),
    ] = &users[..]
    else {
        unreachable!()
    };

    let response = send(
        &harness,
        owner,
        "POST",
        "/calendar/events",
        Some(new_event(&server.id)),
    )
    .await;
    assert_eq!(response.status(), Status::Ok);
    let event: v0::CalendarEvent = response.into_json().await.expect("event");
    let rsvp_path = format!("/calendar/events/{}/rsvp", event.id);
    let reminders_path = format!("/calendar/events/{}/reminders", event.id);

    // Going: a day and two hours before, by default
    let response = send(
        &harness,
        member,
        "PUT",
        &rsvp_path,
        Some(json!({ "status": "going" })),
    )
    .await;
    assert_eq!(response.status(), Status::Ok);
    assert_eq!(
        reminders(&harness, event.id.clone(), member_user.id.clone()).await,
        vec![24 * 60 * MINUTE, 120 * MINUTE]
    );

    // Maybe: a day before
    let response = send(
        &harness,
        other,
        "PUT",
        &rsvp_path,
        Some(json!({ "status": "maybe" })),
    )
    .await;
    assert_eq!(response.status(), Status::Ok);
    assert_eq!(
        reminders(&harness, event.id.clone(), other_user.id.clone()).await,
        vec![24 * 60 * MINUTE]
    );

    // Changing their defaults reschedules what's planned
    let response = send(&harness, member, "GET", "/calendar/prefs", None).await;
    let prefs: v0::CalendarPrefs = response.into_json().await.expect("prefs");
    assert_eq!(prefs.going, vec![24 * 60, 120]);
    assert!(prefs.changes && prefs.vote_nudge);

    let response = send(
        &harness,
        member,
        "PATCH",
        "/calendar/prefs",
        Some(json!({ "going": [60], "timezone": "Not/AZone" })),
    )
    .await;
    assert_eq!(response.status(), Status::BadRequest);
    let response = send(
        &harness,
        member,
        "PATCH",
        "/calendar/prefs",
        Some(json!({ "going": [60], "timezone": "America/Chicago" })),
    )
    .await;
    assert_eq!(response.status(), Status::Ok);
    assert_eq!(
        reminders(&harness, event.id.clone(), member_user.id.clone()).await,
        vec![60 * MINUTE]
    );

    // Their own reminders for this event; off; back to the defaults
    let response = send(
        &harness,
        member,
        "PUT",
        &reminders_path,
        Some(json!({ "reminders": [10, 30] })),
    )
    .await;
    assert_eq!(response.status(), Status::Ok);
    let rsvp: v0::CalendarRsvp = response.into_json().await.expect("rsvp");
    assert_eq!(rsvp.reminders, Some(vec![30, 10]));
    assert_eq!(
        reminders(&harness, event.id.clone(), member_user.id.clone()).await,
        vec![30 * MINUTE, 10 * MINUTE]
    );

    // Changing their answer keeps them
    let response = send(
        &harness,
        member,
        "PUT",
        &rsvp_path,
        Some(json!({ "status": "going", "note": "late" })),
    )
    .await;
    let rsvp: v0::CalendarRsvp = response.into_json().await.expect("rsvp");
    assert_eq!(rsvp.reminders, Some(vec![30, 10]));

    send(
        &harness,
        member,
        "PUT",
        &reminders_path,
        Some(json!({ "reminders": [] })),
    )
    .await;
    assert!(
        reminders(&harness, event.id.clone(), member_user.id.clone())
            .await
            .is_empty()
    );

    let response = send(
        &harness,
        member,
        "PUT",
        &reminders_path,
        Some(json!({ "reminders": null })),
    )
    .await;
    assert_eq!(response.status(), Status::Ok);
    assert_eq!(
        reminders(&harness, event.id.clone(), member_user.id.clone()).await,
        vec![60 * MINUTE]
    );

    // Only people who answered have reminders to change
    let response = send(
        &harness,
        owner,
        "PUT",
        &reminders_path,
        Some(json!({ "reminders": [5] })),
    )
    .await;
    assert_eq!(response.status(), Status::NotFound);

    // A due reminder becomes a push that opens the event
    let job = harness
        .db
        .fetch_calendar_reminders(&event.id)
        .await
        .unwrap()
        .into_iter()
        .find(|job| job.user.as_ref() == Some(&member_user.id))
        .unwrap();
    assert_eq!(job.kind, CalendarReminderKind::Start);
    let pushes = prepare_calendar_reminder(&harness.db, &job, "https://chat.example", job.fire_at)
        .await
        .unwrap();
    assert_eq!(pushes.len(), 1);
    assert_eq!(pushes[0].users, vec![member_user.id.clone()]);
    assert_eq!(pushes[0].notification.title, "Game night");
    assert!(
        pushes[0].notification.body.starts_with("In 1 hour, at "),
        "{:?}",
        pushes[0]
    );
    assert_eq!(
        pushes[0].notification.url.as_deref(),
        Some(format!("https://chat.example/calendar/event/{}", event.id).as_str())
    );
    assert_eq!(
        pushes[0].notification.tag,
        Some(format!("event:{}", event.id))
    );

    // Moving the event moves the reminders; the old one won't go out
    let response = send(
        &harness,
        owner,
        "PATCH",
        &format!("/calendar/events/{}", event.id),
        Some(json!({ "start": START + 60 * MINUTE, "end": START + 240 * MINUTE })),
    )
    .await;
    assert_eq!(response.status(), Status::Ok);
    let moved: v0::CalendarEvent = response.into_json().await.expect("event");
    assert_eq!(
        reminders(&harness, event.id.clone(), member_user.id.clone()).await,
        vec![0]
    );
    assert!(
        prepare_calendar_reminder(&harness.db, &job, "https://chat.example", job.fire_at)
            .await
            .unwrap()
            .is_empty()
    );

    // Everyone who answered hears about the move, apart from whoever made
    // it and anyone who turned notices off
    let people = vec![
        owner_user.id.clone(),
        member_user.id.clone(),
        other_user.id.clone(),
    ];
    let pushes = prepare_calendar_notice(
        &harness.db,
        &moved,
        CalendarNotice::Changed,
        &owner_user.id,
        people.clone(),
        "https://chat.example",
        now_ms(),
    )
    .await
    .unwrap();
    let mut told: Vec<String> = pushes.iter().flat_map(|push| push.users.clone()).collect();
    told.sort();
    let mut expected = vec![member_user.id.clone(), other_user.id.clone()];
    expected.sort();
    assert_eq!(told, expected);
    assert!(
        pushes[0].notification.body.starts_with("Now on "),
        "{:?}",
        pushes[0]
    );

    send(
        &harness,
        other,
        "PATCH",
        "/calendar/prefs",
        Some(json!({ "changes": false })),
    )
    .await;
    let pushes = prepare_calendar_notice(
        &harness.db,
        &moved,
        CalendarNotice::Changed,
        &owner_user.id,
        people,
        "https://chat.example",
        now_ms(),
    )
    .await
    .unwrap();
    assert_eq!(pushes.len(), 1);
    assert_eq!(pushes[0].users, vec![member_user.id.clone()]);

    // Cancelling drops every pending reminder
    let response = send(
        &harness,
        owner,
        "DELETE",
        &format!("/calendar/events/{}", event.id),
        None,
    )
    .await;
    assert_eq!(response.status(), Status::NoContent);
    assert!(
        harness
            .db
            .fetch_calendar_reminders(&event.id)
            .await
            .unwrap()
            .iter()
            .all(|job| job.state != revolt_database::CalendarReminderState::Pending)
    );

    // A proposal with a deadline nudges whoever hasn't voted, a day before
    let deadline = now_ms() + 3 * 24 * 60 * MINUTE;
    let mut body = new_proposal(&server.id);
    body["vote_deadline"] = json!(deadline);
    body["announce"] = json!(false);
    let response = send(&harness, owner, "POST", "/calendar/events", Some(body)).await;
    assert_eq!(response.status(), Status::Ok);
    let proposal: v0::CalendarEvent = response.into_json().await.expect("proposal");

    let nudges = harness
        .db
        .fetch_calendar_reminders(&proposal.id)
        .await
        .unwrap();
    assert_eq!(nudges.len(), 1);
    assert_eq!(nudges[0].kind, CalendarReminderKind::VoteNudge);
    assert_eq!(nudges[0].fire_at, deadline - 24 * 60 * MINUTE);

    let response = send(
        &harness,
        member,
        "PUT",
        &format!("/calendar/events/{}/vote", proposal.id),
        Some(json!({ "choices": { proposal.slots[0].id.clone(): "yes" } })),
    )
    .await;
    assert_eq!(response.status(), Status::Ok);

    let pushes = prepare_calendar_reminder(
        &harness.db,
        &nudges[0],
        "https://chat.example",
        nudges[0].fire_at,
    )
    .await
    .unwrap();
    let mut nudged: Vec<String> = pushes.iter().flat_map(|push| push.users.clone()).collect();
    nudged.sort();
    let mut expected = vec![owner_user.id.clone(), other_user.id.clone()];
    expected.sort();
    assert_eq!(nudged, expected);
    assert!(
        pushes[0].notification.body.starts_with("Voting closes "),
        "{:?}",
        pushes[0]
    );

    // Moving the deadline replaces the nudge
    let response = send(
        &harness,
        owner,
        "PATCH",
        &format!("/calendar/events/{}", proposal.id),
        Some(json!({ "vote_deadline": deadline + 60 * MINUTE })),
    )
    .await;
    assert_eq!(response.status(), Status::Ok);
    let nudges: Vec<_> = harness
        .db
        .fetch_calendar_reminders(&proposal.id)
        .await
        .unwrap();
    assert_eq!(nudges.len(), 1);
    assert_eq!(nudges[0].fire_at, deadline + 60 * MINUTE - 24 * 60 * MINUTE);
}

#[rocket::async_test]
async fn reminders_are_claimed_once() {
    use revolt_database::{sync_calendar_reminders, CalendarReminderState};

    let harness = TestHarness::new().await;
    let (server, _, users) = server_with_members(&harness, 2).await;
    let [(owner, _), (member, member_user)] = &users[..] else {
        unreachable!()
    };

    let response = send(
        &harness,
        owner,
        "POST",
        "/calendar/events",
        Some(new_event(&server.id)),
    )
    .await;
    let event: v0::CalendarEvent = response.into_json().await.expect("event");
    send(
        &harness,
        member,
        "PUT",
        &format!("/calendar/events/{}/rsvp", event.id),
        Some(json!({ "status": "going" })),
    )
    .await;

    // Due: a day before. Taken once, then nothing is left to take.
    let day_before = 1_800_000_000_000 - 24 * 60 * 60_000;
    let first = harness
        .db
        .claim_calendar_reminder(day_before)
        .await
        .unwrap()
        .expect("due reminder");
    assert_eq!(first.user.as_ref(), Some(&member_user.id));
    assert_eq!(first.fire_at, day_before);
    assert_eq!(first.state, CalendarReminderState::Sent);
    assert!(harness
        .db
        .claim_calendar_reminder(day_before)
        .await
        .unwrap()
        .is_none());

    // Planning again (e.g. they edit their note) doesn't bring it back
    sync_calendar_reminders(&harness.db, &event, None)
        .await
        .unwrap();
    assert!(harness
        .db
        .claim_calendar_reminder(day_before)
        .await
        .unwrap()
        .is_none());

    // The next one comes due later
    let later = harness
        .db
        .claim_calendar_reminder(i64::MAX)
        .await
        .unwrap()
        .expect("two hours before");
    assert_eq!(later.fire_at, 1_800_000_000_000 - 2 * 60 * 60_000);

    // Old sent and skipped ones are cleaned up; pending ones never are
    harness.db.skip_calendar_reminder(&later.id).await.unwrap();
    assert_eq!(
        harness
            .db
            .delete_old_calendar_reminders(i64::MAX)
            .await
            .unwrap(),
        2
    );
}
