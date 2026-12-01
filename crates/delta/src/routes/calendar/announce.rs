use revolt_config::config;
use revolt_database::{
    AMQP, Database, Message, User,
    util::{idempotency::IdempotencyKey, permissions::DatabasePermissionQuery},
};
use revolt_models::v0::{self, CalendarEvent};
use revolt_permissions::{ChannelPermission, PermissionQuery, calculate_channel_permissions};
use revolt_result::Result;
use ulid::Ulid;

/// What happened to an event
#[derive(Clone, Copy)]
pub enum Announcement {
    Created,
    Proposed,
    Confirmed,
    Reopened,
    Cancelled,
}

/// Stop a title from being read as markdown or a mention
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(
            c,
            '\\' | '*' | '_' | '~' | '`' | '|' | '<' | '>' | '[' | ']' | '#' | '@' | ':'
        ) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// The message posted for an announcement
pub fn announcement_text(kind: Announcement, event: &CalendarEvent, app: &str) -> String {
    let title = escape(&event.title);
    let url = format!("{}/calendar/event/{}", app.trim_end_matches('/'), event.id);
    let line = match kind {
        Announcement::Created => format!("📅 New event: **{title}**"),
        Announcement::Proposed => format!("📅 Let's find a date for **{title}**. Vote here:"),
        Announcement::Confirmed => format!("📅 **{title}** is on! Let us know if you're coming:"),
        Announcement::Reopened => format!("📅 **{title}** needs a new date. Vote again:"),
        Announcement::Cancelled => format!("📅 **{title}** is cancelled."),
    };
    format!("{line}\n{url}")
}

/// Post an announcement in the server's events channel as `user`, if the
/// event is announced, a channel is set and they may post there. Never
/// fails the request that triggered it.
pub async fn announce(
    db: &Database,
    amqp: &AMQP,
    user: &User,
    event: &CalendarEvent,
    kind: Announcement,
) {
    if !event.announce {
        return;
    }

    if let Err(error) = try_announce(db, amqp, user, event, kind).await {
        warn!("calendar announcement for {} failed: {error:?}", event.id);
    }
}

async fn try_announce(
    db: &Database,
    amqp: &AMQP,
    user: &User,
    event: &CalendarEvent,
    kind: Announcement,
) -> Result<()> {
    let settings = db.fetch_calendar_settings(&event.server).await?;
    let Some(channel_id) = settings.events_channel else {
        return Ok(());
    };

    let channel = db.fetch_channel(&channel_id).await?;
    if channel.server() != Some(event.server.as_str()) {
        return Ok(());
    }

    let mut query = DatabasePermissionQuery::new(db, user).channel(&channel);
    let permissions = calculate_channel_permissions(&mut query).await;
    if !permissions.has_channel_permission(ChannelPermission::SendMessage) {
        return Ok(());
    }

    query.are_we_a_member().await;
    let member: Option<v0::Member> = query
        .member_ref()
        .as_ref()
        .map(|member| member.clone().into_owned().into());
    let author: v0::User = user.clone().into(db, Some(user)).await;
    let model_user = user
        .clone()
        .into_known_static(revolt_presence::is_online(&user.id).await)
        .await;

    let content = announcement_text(kind, event, &config().await.hosts.app);
    Message::create_from_api(
        db,
        Some(amqp),
        channel,
        v0::DataMessageSend {
            nonce: None,
            content: Some(content),
            attachments: None,
            replies: None,
            embeds: None,
            masquerade: None,
            interactions: None,
            flags: None,
        },
        v0::MessageAuthor::User(&author),
        Some(model_user),
        member,
        user.limits().await,
        IdempotencyKey::unchecked_from_string(Ulid::new().to_string()),
        false,
        false,
    )
    .await
    .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_are_escaped() {
        let event = CalendarEvent {
            id: "E".into(),
            server: "S".into(),
            creator: "C".into(),
            co_hosts: vec![],
            title: "**Big** @everyone".into(),
            description: String::new(),
            location: None,
            timezone: "UTC".into(),
            all_day: false,
            status: Default::default(),
            slots: vec![],
            allow_suggestions: false,
            vote_deadline: None,
            confirmed_slot: None,
            announce: true,
            start: None,
            end: None,
            capacity: None,
            allow_guests: false,
            sequence: 0,
            created_at: 0,
            updated_at: 0,
        };
        assert_eq!(
            announcement_text(Announcement::Created, &event, "https://chat.example/"),
            "📅 New event: **\\*\\*Big\\*\\* \\@everyone**\nhttps://chat.example/calendar/event/E"
        );
    }
}
