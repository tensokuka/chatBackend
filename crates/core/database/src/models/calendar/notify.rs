//! Pushes for calendar events: reminders, vote nudges and change notices

use std::collections::{HashMap, HashSet};

use revolt_models::v0::{CalendarEvent, CalendarEventStatus, CalendarPrefs, CalendarRsvpStatus};
use revolt_result::Result;

use crate::{
    AMQP, CalendarNotice, CalendarReminder, CalendarReminderKind, Database, FeatureFlag, Presence,
    events::rabbit::GenericPayload, flag_enabled, needs_vote, notice_text, now_ms,
    plan_user_reminders, plan_vote_nudge, reminder_still_wanted, reminder_text,
};

/// A notification for some users, ready to queue
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarPush {
    pub users: Vec<String>,
    pub notification: GenericPayload,
}

/// Where a push about an event leads
pub fn calendar_event_url(app: &str, event_id: &str) -> String {
    format!("{}/calendar/event/{event_id}", app.trim_end_matches('/'))
}

/// Everyone's prefs, defaults for those who never set any
async fn prefs_for(db: &Database, users: &[String]) -> Result<HashMap<String, CalendarPrefs>> {
    let mut prefs: HashMap<String, CalendarPrefs> = db
        .fetch_calendar_prefs_many(users)
        .await?
        .into_iter()
        .map(|prefs| (prefs.user.clone(), prefs))
        .collect();
    for user in users {
        prefs
            .entry(user.clone())
            .or_insert_with(|| CalendarPrefs::defaults(user));
    }
    Ok(prefs)
}

/// Drop users the calendar flag is off for
async fn with_flag(db: &Database, users: Vec<String>) -> Result<Vec<String>> {
    let mut kept = vec![];
    for user in users {
        if flag_enabled(db, &user, FeatureFlag::Calendar).await? {
            kept.push(user);
        }
    }
    Ok(kept)
}

/// Drop users who set themselves to Busy
async fn not_busy(db: &Database, users: Vec<String>) -> Result<Vec<String>> {
    let busy: HashSet<String> = db
        .fetch_users(&users)
        .await?
        .into_iter()
        .filter(|user| {
            matches!(
                user.status
                    .as_ref()
                    .and_then(|status| status.presence.as_ref()),
                Some(Presence::Busy)
            )
        })
        .map(|user| user.id)
        .collect();
    Ok(users
        .into_iter()
        .filter(|user| !busy.contains(user))
        .collect())
}

/// Users getting the same text share one push
fn grouped(
    event: &CalendarEvent,
    app: &str,
    texts: Vec<(String, (String, String))>,
) -> Vec<CalendarPush> {
    let mut pushes: Vec<CalendarPush> = vec![];
    for (user, (title, body)) in texts {
        match pushes
            .iter_mut()
            .find(|push| push.notification.title == title && push.notification.body == body)
        {
            Some(push) => push.users.push(user),
            None => pushes.push(CalendarPush {
                users: vec![user],
                notification: GenericPayload {
                    title,
                    body,
                    icon: None,
                    url: Some(calendar_event_url(app, &event.id)),
                    tag: Some(format!("event:{}", event.id)),
                },
            }),
        }
    }
    pushes
}

/// Recompute an event's pending reminders: one user's, or everyone's (the
/// vote nudge included)
pub async fn sync_calendar_reminders(
    db: &Database,
    event: &CalendarEvent,
    user: Option<&str>,
) -> Result<()> {
    db.delete_pending_calendar_reminders(&event.id, user)
        .await?;

    let now = now_ms();
    let mut jobs = vec![];
    if user.is_none() {
        jobs.extend(plan_vote_nudge(event, now));
    }

    if event.status == CalendarEventStatus::Confirmed {
        let rsvps: Vec<_> = db
            .fetch_calendar_rsvps(&[event.id.clone()])
            .await?
            .into_iter()
            .filter(|rsvp| user.is_none_or(|user| rsvp.id.user == user))
            .collect();
        let users: Vec<String> = rsvps.iter().map(|rsvp| rsvp.id.user.clone()).collect();
        let prefs = prefs_for(db, &users).await?;

        for rsvp in &rsvps {
            jobs.extend(plan_user_reminders(event, rsvp, &prefs[&rsvp.id.user], now));
        }
    }

    db.insert_calendar_reminders(&jobs).await
}

/// [`sync_calendar_reminders`] for routes: a failure is logged, not
/// returned, as the change itself already went through
pub async fn refresh_calendar_reminders(db: &Database, event: &CalendarEvent, user: Option<&str>) {
    if let Err(error) = sync_calendar_reminders(db, event, user).await {
        warn!("updating reminders for {} failed: {error:?}", event.id);
    }
}

/// Recompute a user's reminders for every upcoming event they answered
pub async fn sync_user_calendar_reminders(db: &Database, user_id: &str) -> Result<()> {
    let now = now_ms();
    for member in db.fetch_all_memberships(user_id).await? {
        let events: Vec<CalendarEvent> = db
            .fetch_calendar_events(&member.id.server, Some(now), None)
            .await?
            .into_iter()
            .filter(|event| event.status == CalendarEventStatus::Confirmed)
            .collect();
        let ids: Vec<String> = events.iter().map(|event| event.id.clone()).collect();
        let answered: HashSet<String> = db
            .fetch_calendar_rsvps(&ids)
            .await?
            .into_iter()
            .filter(|rsvp| rsvp.id.user == user_id)
            .map(|rsvp| rsvp.id.event)
            .collect();

        for event in events.iter().filter(|event| answered.contains(&event.id)) {
            sync_calendar_reminders(db, event, Some(user_id)).await?;
        }
    }
    Ok(())
}

/// Everyone who answered an event: going or maybe, or voted on its dates
pub async fn calendar_participants(db: &Database, event: &CalendarEvent) -> Result<Vec<String>> {
    let ids = [event.id.clone()];
    let mut users: Vec<String> = db
        .fetch_calendar_rsvps(&ids)
        .await?
        .into_iter()
        .filter(|rsvp| rsvp.status != CalendarRsvpStatus::Declined)
        .map(|rsvp| rsvp.id.user)
        .collect();
    for vote in db.fetch_calendar_votes(&ids).await? {
        if !vote.choices.is_empty() && !users.contains(&vote.id.user) {
            users.push(vote.id.user);
        }
    }
    Ok(users)
}

/// Notices about a change to an event, for the people who answered it.
/// Not sent to whoever made the change, to people who turned them off or
/// to anyone set to Busy.
pub async fn prepare_calendar_notice(
    db: &Database,
    event: &CalendarEvent,
    kind: CalendarNotice,
    actor: &str,
    recipients: Vec<String>,
    app: &str,
    now: i64,
) -> Result<Vec<CalendarPush>> {
    let mut users: Vec<String> = recipients
        .into_iter()
        .filter(|user| user != actor)
        .collect();
    users.sort();
    users.dedup();

    let users = not_busy(db, with_flag(db, users).await?).await?;
    let prefs = prefs_for(db, &users).await?;
    let texts = users
        .into_iter()
        .filter(|user| prefs[user].changes)
        .map(|user| {
            let text = notice_text(kind, event, &prefs[&user], now);
            (user, text)
        })
        .collect();

    Ok(grouped(event, app, texts))
}

/// What to push for a reminder that's due; nothing if it's no longer
/// wanted
pub async fn prepare_calendar_reminder(
    db: &Database,
    job: &CalendarReminder,
    app: &str,
    now: i64,
) -> Result<Vec<CalendarPush>> {
    let Ok(event) = db.fetch_calendar_event(&job.event).await else {
        return Ok(vec![]);
    };
    let ids = [event.id.clone()];

    if job.kind == CalendarReminderKind::VoteNudge {
        let defaults = CalendarPrefs::defaults("");
        if !reminder_still_wanted(job, &event, None, &defaults, now) {
            return Ok(vec![]);
        }

        let votes = db.fetch_calendar_votes(&ids).await?;
        let waiting: Vec<String> = db
            .fetch_all_members(&event.server)
            .await?
            .into_iter()
            .map(|member| member.id.user)
            .filter(|user| {
                let vote = votes.iter().find(|vote| &vote.id.user == user);
                needs_vote(&event, vote, now)
            })
            .collect();

        let users = not_busy(db, with_flag(db, waiting).await?).await?;
        let prefs = prefs_for(db, &users).await?;
        let texts = users
            .into_iter()
            .filter(|user| prefs[user].vote_nudge)
            .map(|user| {
                let text = reminder_text(job, &event, &prefs[&user], now);
                (user, text)
            })
            .collect();
        return Ok(grouped(&event, app, texts));
    }

    let Some(user) = &job.user else {
        return Ok(vec![]);
    };
    let rsvp = db
        .fetch_calendar_rsvps(&ids)
        .await?
        .into_iter()
        .find(|rsvp| &rsvp.id.user == user);
    let prefs = db.fetch_calendar_prefs(user).await?;

    if !reminder_still_wanted(job, &event, rsvp.as_ref(), &prefs, now)
        || !flag_enabled(db, user, FeatureFlag::Calendar).await?
    {
        return Ok(vec![]);
    }

    let text = reminder_text(job, &event, &prefs, now);
    Ok(grouped(&event, app, vec![(user.clone(), text)]))
}

/// Queue pushes; failures are logged
pub async fn send_calendar_pushes(amqp: &AMQP, pushes: Vec<CalendarPush>) {
    for push in pushes {
        if let Err(error) = amqp.generic_message(push.users, push.notification).await {
            warn!("queueing a calendar push failed: {error:?}");
        }
    }
}

/// Tell the people who answered an event about a change. For routes:
/// failures are logged, not returned.
pub async fn notify_calendar_change(
    db: &Database,
    amqp: &AMQP,
    event: &CalendarEvent,
    kind: CalendarNotice,
    actor: &str,
    recipients: Vec<String>,
) {
    let app = revolt_config::config().await.hosts.app;
    match prepare_calendar_notice(db, event, kind, actor, recipients, &app, now_ms()).await {
        Ok(pushes) => send_calendar_pushes(amqp, pushes).await,
        Err(error) => warn!("calendar notice for {} failed: {error:?}", event.id),
    }
}
