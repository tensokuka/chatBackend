use std::{collections::HashMap, sync::Arc};

use futures::lock::Mutex;
use revolt_models::v0::{
    CalendarEvent, CalendarPrefs, CalendarRsvp, CalendarRsvpKey, CalendarSettings, CalendarVote,
};

use crate::{
    Account, AccountInvite, AuditLogEntry, Bot, CalendarReminder, Channel, ChannelCompositeKey,
    ChannelUnread, DiscoverBan, DiscoverRequest, DiscoverRequestType, Emoji, FeatureFlagState,
    File, FileHash, Invite, MFATicket, Member, MemberCompositeKey, Message, NotificationPrefs,
    PolicyChange, RatelimitEvent, Report, Server, ServerBan, Session, Snapshot, User, UserSettings,
    Webhook,
};

database_derived!(
    /// Reference implementation
    #[derive(Default, Debug)]
    pub struct ReferenceDb {
        pub audit_logs: Arc<Mutex<HashMap<String, AuditLogEntry>>>,
        pub bots: Arc<Mutex<HashMap<String, Bot>>>,
        pub calendar_events: Arc<Mutex<HashMap<String, CalendarEvent>>>,
        pub calendar_rsvps: Arc<Mutex<HashMap<CalendarRsvpKey, CalendarRsvp>>>,
        pub calendar_settings: Arc<Mutex<HashMap<String, CalendarSettings>>>,
        pub calendar_votes: Arc<Mutex<HashMap<CalendarRsvpKey, CalendarVote>>>,
        pub calendar_prefs: Arc<Mutex<HashMap<String, CalendarPrefs>>>,
        pub calendar_reminders: Arc<Mutex<HashMap<String, CalendarReminder>>>,
        pub channels: Arc<Mutex<HashMap<String, Channel>>>,
        pub channel_invites: Arc<Mutex<HashMap<String, Invite>>>,
        pub channel_unreads: Arc<Mutex<HashMap<ChannelCompositeKey, ChannelUnread>>>,
        pub channel_webhooks: Arc<Mutex<HashMap<String, Webhook>>>,
        pub emojis: Arc<Mutex<HashMap<String, Emoji>>>,
        pub feature_flags: Arc<Mutex<HashMap<String, FeatureFlagState>>>,
        pub discover_requests: Arc<Mutex<HashMap<(DiscoverRequestType, String), DiscoverRequest>>>,
        pub discover_bans: Arc<Mutex<HashMap<String, DiscoverBan>>>,
        pub file_hashes: Arc<Mutex<HashMap<String, FileHash>>>,
        pub files: Arc<Mutex<HashMap<String, File>>>,
        pub messages: Arc<Mutex<HashMap<String, Message>>>,
        pub notification_prefs: Arc<Mutex<HashMap<String, NotificationPrefs>>>,
        pub policy_changes: Arc<Mutex<HashMap<String, PolicyChange>>>,
        pub ratelimit_events: Arc<Mutex<HashMap<String, RatelimitEvent>>>,
        pub user_settings: Arc<Mutex<HashMap<String, UserSettings>>>,
        pub users: Arc<Mutex<HashMap<String, User>>>,
        pub server_bans: Arc<Mutex<HashMap<MemberCompositeKey, ServerBan>>>,
        pub server_members: Arc<Mutex<HashMap<MemberCompositeKey, Member>>>,
        pub servers: Arc<Mutex<HashMap<String, Server>>>,
        pub safety_reports: Arc<Mutex<HashMap<String, Report>>>,
        pub safety_snapshots: Arc<Mutex<HashMap<String, Snapshot>>>,
        pub accounts: Arc<Mutex<HashMap<String, Account>>>,
        pub account_invites: Arc<Mutex<HashMap<String, AccountInvite>>>,
        pub sessions: Arc<Mutex<HashMap<String, Session>>>,
        pub tickets: Arc<Mutex<HashMap<String, MFATicket>>>,
    }
);
