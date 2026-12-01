use revolt_models::v0::{CalendarEvent, CalendarRsvpKey, CalendarVote, FeatureFlagRollout};
use revolt_permissions::{ChannelPermission, PermissionQuery, calculate_server_permissions};
use revolt_result::{Result, create_error};

use crate::{
    Database, FeatureFlag, Server, User, can_manage_event, events::client::EventV1,
    feature_flag_states, flag_state, needs_vote, now_ms, require_flag,
    util::permissions::DatabasePermissionQuery,
};

/// What a user may do on a server's calendar
pub struct CalendarAccess {
    pub server: Server,
    /// Whether they hold ManageServer
    pub manage_server: bool,
}

impl CalendarAccess {
    /// Whether they may edit, cancel or confirm an event
    pub fn can_manage(&self, event: &CalendarEvent, user_id: &str) -> bool {
        can_manage_event(event, user_id, self.manage_server)
    }

    /// Fail with `NotPrivileged` unless they may manage an event
    pub fn require_manage(&self, event: &CalendarEvent, user_id: &str) -> Result<()> {
        if self.can_manage(event, user_id) {
            Ok(())
        } else {
            Err(create_error!(NotPrivileged))
        }
    }
}

/// Check a user may use a server's calendar: the `calendar` flag must be on
/// for them and they must be a member. Both failures are `NotFound`, so
/// outsiders can't tell whether anything exists.
pub async fn calendar_access(
    db: &Database,
    user: &User,
    server_id: &str,
) -> Result<CalendarAccess> {
    require_flag(db, &user.id, FeatureFlag::Calendar).await?;

    let server = db
        .fetch_server(server_id)
        .await
        .map_err(|_| create_error!(NotFound))?;

    let mut query = DatabasePermissionQuery::new(db, user).server(&server);
    if !query.are_we_a_member().await {
        return Err(create_error!(NotFound));
    }

    let manage_server = calculate_server_permissions(&mut query)
        .await
        .has_channel_permission(ChannelPermission::ManageServer);

    Ok(CalendarAccess {
        server,
        manage_server,
    })
}

/// Fetch an event and check the user may see it
pub async fn calendar_event_access(
    db: &Database,
    user: &User,
    event_id: &str,
) -> Result<(CalendarEvent, CalendarAccess)> {
    // Check the flag first, so an outsider can't probe event ids
    require_flag(db, &user.id, FeatureFlag::Calendar).await?;
    let event = db.fetch_calendar_event(event_id).await?;
    let access = calendar_access(db, user, &event.server).await?;
    Ok((event, access))
}

/// Check every user is a member of the server
pub async fn require_members(db: &Database, server_id: &str, users: &[String]) -> Result<()> {
    for user in users {
        db.fetch_member(server_id, user)
            .await
            .map_err(|_| create_error!(InvalidOperation))?;
    }
    Ok(())
}

/// Send a calendar event to the server's members the `calendar` flag is on
/// for: the whole server at Everyone, only member testers at Testers
pub async fn publish_calendar_event(db: &Database, server_id: &str, event: EventV1) {
    let Ok(states) = feature_flag_states(db).await else {
        return;
    };

    let state = flag_state(&states, FeatureFlag::Calendar);
    match state.state {
        FeatureFlagRollout::Off => {}
        FeatureFlagRollout::Everyone => event.p(server_id.to_string()).await,
        FeatureFlagRollout::Testers => {
            let mut members = vec![];
            for tester in &state.testers {
                if db.fetch_member(server_id, tester).await.is_ok() {
                    members.push(tester.clone());
                }
            }

            if !members.is_empty() {
                event.p_broadcast(members).await;
            }
        }
    }
}

/// Proposals the user still has to vote on, across all their servers
pub async fn calendar_needs_vote(db: &Database, user: &User) -> Result<Vec<String>> {
    require_flag(db, &user.id, FeatureFlag::Calendar).await?;

    let servers: Vec<String> = db
        .fetch_all_memberships(&user.id)
        .await?
        .into_iter()
        .map(|member| member.id.server)
        .collect();

    let proposals = db.fetch_calendar_proposals(&servers).await?;
    let ids: Vec<String> = proposals.iter().map(|event| event.id.clone()).collect();
    let mine: Vec<CalendarVote> = db
        .fetch_calendar_votes(&ids)
        .await?
        .into_iter()
        .filter(|vote| vote.id.user == user.id)
        .collect();

    let now = now_ms();
    Ok(proposals
        .into_iter()
        .filter(|event| {
            let vote = mine.iter().find(|vote| vote.id.event == event.id);
            needs_vote(event, vote, now)
        })
        .map(|event| event.id)
        .collect())
}

/// Someone left a server: drop their answers to its upcoming events and
/// proposals. Past events keep them, as a record of who came.
pub async fn remove_calendar_answers(db: &Database, server_id: &str, user_id: &str) -> Result<()> {
    let events = db
        .fetch_calendar_events(server_id, Some(now_ms()), None)
        .await?;
    let ids: Vec<String> = events.into_iter().map(|event| event.id).collect();

    for rsvp in db.fetch_calendar_rsvps(&ids).await? {
        if rsvp.id.user == user_id {
            db.delete_pending_calendar_reminders(&rsvp.id.event, Some(user_id))
                .await?;
            db.delete_calendar_rsvp(&rsvp.id).await?;
            publish_calendar_event(db, server_id, EventV1::CalendarRsvpDelete { id: rsvp.id })
                .await;
        }
    }

    for vote in db.fetch_calendar_votes(&ids).await? {
        if vote.id.user == user_id {
            db.delete_calendar_vote(&vote.id).await?;
            publish_calendar_event(
                db,
                server_id,
                EventV1::CalendarVote {
                    vote: CalendarVote {
                        id: CalendarRsvpKey {
                            event: vote.id.event.clone(),
                            user: vote.id.user.clone(),
                        },
                        choices: Default::default(),
                        updated_at: now_ms(),
                    },
                },
            )
            .await;
        }
    }

    Ok(())
}

/// A server was deleted: delete its calendar
pub async fn delete_server_calendar(db: &Database, server_id: &str) -> Result<()> {
    for event in db.fetch_calendar_events(server_id, None, None).await? {
        db.delete_calendar_event(&event.id).await?;
    }
    Ok(())
}
