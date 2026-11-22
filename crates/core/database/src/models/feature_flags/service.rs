use std::{
    collections::HashSet,
    sync::{Arc, LazyLock, RwLock},
    time::{Duration, Instant},
};

use revolt_models::v0::{self, DataEditFeatureFlag};
use revolt_result::Result;

use crate::{
    enabled_flags, events::client::EventV1, flag_state, Database, FeatureFlag, FeatureFlagState,
};

/// How long stored flag states are reused before being read again. Edits
/// made through this process take effect immediately; other processes
/// (crond, pushd, other API instances) catch up within this time.
///
/// Off in tests, where each test has its own database in one process.
const CACHE_TTL: Duration = if cfg!(feature = "test") {
    Duration::ZERO
} else {
    Duration::from_secs(10)
};

type Cached = Option<(Instant, Arc<Vec<FeatureFlagState>>)>;

static CACHE: LazyLock<RwLock<Cached>> = LazyLock::new(|| RwLock::new(None));

/// Stored state of every flag, from the cache when it is fresh
pub async fn feature_flag_states(db: &Database) -> Result<Arc<Vec<FeatureFlagState>>> {
    if let Some((at, states)) = CACHE.read().unwrap().as_ref() {
        if at.elapsed() < CACHE_TTL {
            return Ok(states.clone());
        }
    }

    let states = Arc::new(db.fetch_feature_flags().await?);
    *CACHE.write().unwrap() = Some((Instant::now(), states.clone()));
    Ok(states)
}

fn invalidate_cache() {
    *CACHE.write().unwrap() = None;
}

/// Whether a flag is on for a user
pub async fn flag_enabled(db: &Database, user_id: &str, flag: FeatureFlag) -> Result<bool> {
    let states = feature_flag_states(db).await?;
    Ok(flag_state(&states, flag).enabled_for(user_id))
}

/// Fail with `NotFound` unless the flag is on for the user, so gated routes
/// look exactly like routes that don't exist
pub async fn require_flag(db: &Database, user_id: &str, flag: FeatureFlag) -> Result<()> {
    if flag_enabled(db, user_id, flag).await? {
        Ok(())
    } else {
        Err(create_error!(NotFound))
    }
}

/// Whether a user may manage feature flags: the owner of the configured
/// admin server, or a member holding the configured admin role
pub async fn is_flag_admin(db: &Database, user_id: &str) -> bool {
    let config = revolt_config::config().await;
    let admins = &config.features.flags;

    if admins.admin_server.is_empty() {
        return false;
    }

    let Ok(server) = db.fetch_server(&admins.admin_server).await else {
        return false;
    };

    if server.owner == user_id {
        return true;
    }

    if admins.admin_role.is_empty() {
        return false;
    }

    db.fetch_member(&admins.admin_server, user_id)
        .await
        .is_ok_and(|member| member.roles.contains(&admins.admin_role))
}

/// Flags on for a user, and whether they may manage them
pub async fn user_feature_flags(db: &Database, user_id: &str) -> Result<v0::UserFeatureFlags> {
    let states = feature_flag_states(db).await?;
    Ok(v0::UserFeatureFlags {
        flags: enabled_flags(&states, user_id),
        admin: is_flag_admin(db, user_id).await,
    })
}

/// Every registered flag with its rollout
pub async fn list_feature_flags(db: &Database) -> Result<Vec<v0::FeatureFlag>> {
    let states = db.fetch_feature_flags().await?;
    Ok(FeatureFlag::ALL
        .iter()
        .map(|flag| flag_state(&states, *flag).into_view(*flag))
        .collect())
}

/// Apply an edit to a flag, then tell every user whose flags changed
pub async fn edit_feature_flag(
    db: &Database,
    flag: FeatureFlag,
    edit: &DataEditFeatureFlag,
    by: &str,
) -> Result<v0::FeatureFlag> {
    let states = db.fetch_feature_flags().await?;
    let before = flag_state(&states, flag);
    let mut after = before.clone();

    let now = iso8601_timestamp::Timestamp::now_utc()
        .duration_since(iso8601_timestamp::Timestamp::UNIX_EPOCH)
        .whole_milliseconds() as i64;

    if after.apply(edit, by, now) {
        db.set_feature_flag(&after).await?;
        invalidate_cache();
        notify_changed_users(db, &before, &after).await?;
    }

    Ok(after.into_view(flag))
}

/// Send each user whose result changed their new set of flags
async fn notify_changed_users(
    db: &Database,
    before: &FeatureFlagState,
    after: &FeatureFlagState,
) -> Result<()> {
    let mut candidates: HashSet<String> = before
        .testers
        .iter()
        .chain(after.testers.iter())
        .cloned()
        .collect();

    // Turning a flag on or off for everyone affects users we can't list from
    // the flag itself; members of the admin server are everyone that matters
    // here, and anyone else picks the change up when they next connect
    let everyone = v0::FeatureFlagRollout::Everyone;
    if (before.state == everyone) != (after.state == everyone) {
        let config = revolt_config::config().await;
        if !config.features.flags.admin_server.is_empty() {
            if let Ok(members) = db
                .fetch_all_members(&config.features.flags.admin_server)
                .await
            {
                candidates.extend(members.into_iter().map(|member| member.id.user));
            }
        }
    }

    let states = feature_flag_states(db).await?;
    for user_id in candidates {
        if before.enabled_for(&user_id) != after.enabled_for(&user_id) {
            EventV1::FeatureFlags {
                flags: enabled_flags(&states, &user_id),
            }
            .p(user_id)
            .await;
        }
    }

    Ok(())
}
