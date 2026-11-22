use revolt_models::v0::{CalendarEvent, FeatureFlagRollout};
use revolt_permissions::{calculate_server_permissions, ChannelPermission, PermissionQuery};
use revolt_result::{create_error, Result};

use crate::{
    can_manage_event, events::client::EventV1, feature_flag_states, flag_state, require_flag,
    util::permissions::DatabasePermissionQuery, Database, FeatureFlag, Server, User,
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
