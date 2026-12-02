use revolt_models::v0::{self, DataEditFeatureFlag, FeatureFlagChange, FeatureFlagRollout};

/// How many edits are kept per flag
const HISTORY_LENGTH: usize = 20;

/// Features that can be turned on for some users before everyone.
///
/// Add a variant (and to `ALL`) to introduce a flag; it starts off for
/// everyone. Remove it once the feature has shipped to everyone and been
/// stable for a while: stored state for unknown keys is ignored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeatureFlag {
    Calendar,
    Tunes,
    TunesRequests,
}

impl FeatureFlag {
    /// Every flag, in the order the admin page shows them
    pub const ALL: &'static [FeatureFlag] = &[
        FeatureFlag::Calendar,
        FeatureFlag::Tunes,
        FeatureFlag::TunesRequests,
    ];

    /// Key used in code, storage and the API
    pub fn key(self) -> &'static str {
        match self {
            FeatureFlag::Calendar => "calendar",
            FeatureFlag::Tunes => "tunes",
            FeatureFlag::TunesRequests => "tunes_requests",
        }
    }

    /// Human readable name
    pub fn name(self) -> &'static str {
        match self {
            FeatureFlag::Calendar => "Calendar & events",
            FeatureFlag::Tunes => "Tunes",
            FeatureFlag::TunesRequests => "Add music to Tunes",
        }
    }

    /// What the flag gates
    pub fn description(self) -> &'static str {
        match self {
            FeatureFlag::Calendar => {
                "Calendar page, event proposals with date voting, RSVPs, potluck sign-ups and reminders."
            }
            FeatureFlag::Tunes => {
                "Tunes page: search Apple Music, see what's in the library and the shared download queue."
            }
            FeatureFlag::TunesRequests => {
                "Who may add releases to the Navidrome library and answer beets' questions about them. Needs Tunes too."
            }
        }
    }

    /// Flags that are meant to stay at Testers for good, as a per-user
    /// permission rather than a rollout
    pub fn permanent(self) -> bool {
        matches!(self, FeatureFlag::TunesRequests)
    }

    /// Look a flag up by its key
    pub fn from_key(key: &str) -> Option<FeatureFlag> {
        FeatureFlag::ALL
            .iter()
            .copied()
            .find(|flag| flag.key() == key)
    }
}

auto_derived!(
    /// Stored rollout of a feature flag
    #[derive(Default)]
    pub struct FeatureFlagState {
        /// Flag key
        #[serde(rename = "_id")]
        pub id: String,
        /// Who the flag is on for
        #[serde(default)]
        pub state: FeatureFlagRollout,
        /// Users the flag is on for while the state is `testers`
        #[serde(default)]
        pub testers: Vec<String>,
        /// Recent edits, oldest first
        #[serde(default)]
        pub history: Vec<FeatureFlagChange>,
    }
);

impl FeatureFlagState {
    /// Whether the flag is on for a user
    pub fn enabled_for(&self, user_id: &str) -> bool {
        match self.state {
            FeatureFlagRollout::Off => false,
            FeatureFlagRollout::Testers => self.testers.iter().any(|id| id == user_id),
            FeatureFlagRollout::Everyone => true,
        }
    }

    /// Apply an edit, recording it in the history; returns whether anything
    /// changed
    pub fn apply(&mut self, edit: &DataEditFeatureFlag, by: &str, at: i64) -> bool {
        let mut change = FeatureFlagChange {
            by: by.to_string(),
            at,
            state: None,
            added: vec![],
            removed: vec![],
        };

        if let Some(state) = edit.state {
            if state != self.state {
                self.state = state;
                change.state = Some(state);
            }
        }

        for id in &edit.add_testers {
            if !self.testers.contains(id) && !change.added.contains(id) {
                self.testers.push(id.clone());
                change.added.push(id.clone());
            }
        }

        for id in &edit.remove_testers {
            if let Some(index) = self.testers.iter().position(|tester| tester == id) {
                self.testers.remove(index);
                change.removed.push(id.clone());
            }
        }

        let changed =
            change.state.is_some() || !change.added.is_empty() || !change.removed.is_empty();

        if changed {
            self.history.push(change);
            let excess = self.history.len().saturating_sub(HISTORY_LENGTH);
            self.history.drain(..excess);
        }

        changed
    }

    /// Admin view of a registered flag
    pub fn into_view(self, flag: FeatureFlag) -> v0::FeatureFlag {
        v0::FeatureFlag {
            key: flag.key().to_string(),
            name: flag.name().to_string(),
            description: flag.description().to_string(),
            permanent: flag.permanent(),
            state: self.state,
            testers: self.testers,
            history: self.history,
        }
    }
}

/// Stored state of a flag, or its default (off) when none is stored
pub fn flag_state(states: &[FeatureFlagState], flag: FeatureFlag) -> FeatureFlagState {
    states
        .iter()
        .find(|state| state.id == flag.key())
        .cloned()
        .unwrap_or_else(|| FeatureFlagState {
            id: flag.key().to_string(),
            ..Default::default()
        })
}

/// Keys of the registered flags that are on for a user
pub fn enabled_flags(states: &[FeatureFlagState], user_id: &str) -> Vec<String> {
    FeatureFlag::ALL
        .iter()
        .filter(|flag| flag_state(states, **flag).enabled_for(user_id))
        .map(|flag| flag.key().to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(rollout: FeatureFlagRollout, testers: &[&str]) -> FeatureFlagState {
        FeatureFlagState {
            id: "calendar".to_string(),
            state: rollout,
            testers: testers.iter().map(|id| id.to_string()).collect(),
            history: vec![],
        }
    }

    #[test]
    fn evaluates_each_rollout() {
        let off = state(FeatureFlagRollout::Off, &["a"]);
        let testers = state(FeatureFlagRollout::Testers, &["a"]);
        let everyone = state(FeatureFlagRollout::Everyone, &[]);

        assert!(!off.enabled_for("a"));
        assert!(testers.enabled_for("a"));
        assert!(!testers.enabled_for("b"));
        assert!(everyone.enabled_for("b"));
    }

    #[test]
    fn missing_flags_are_off_and_unknown_keys_ignored() {
        let unknown = FeatureFlagState {
            id: "retired".to_string(),
            state: FeatureFlagRollout::Everyone,
            ..Default::default()
        };

        assert!(enabled_flags(&[], "a").is_empty());
        assert!(enabled_flags(&[unknown], "a").is_empty());
        assert_eq!(
            enabled_flags(&[state(FeatureFlagRollout::Everyone, &[])], "a"),
            vec!["calendar".to_string()]
        );
    }

    #[test]
    fn keys_round_trip() {
        for flag in FeatureFlag::ALL {
            assert_eq!(FeatureFlag::from_key(flag.key()), Some(*flag));
        }
        assert_eq!(FeatureFlag::from_key("nope"), None);
    }

    #[test]
    fn apply_records_only_real_changes() {
        let mut flag = state(FeatureFlagRollout::Off, &["a"]);

        let noop = DataEditFeatureFlag {
            state: Some(FeatureFlagRollout::Off),
            add_testers: vec!["a".to_string()],
            remove_testers: vec!["z".to_string()],
        };
        assert!(!flag.apply(&noop, "admin", 1));
        assert!(flag.history.is_empty());

        let edit = DataEditFeatureFlag {
            state: Some(FeatureFlagRollout::Testers),
            add_testers: vec!["b".to_string(), "b".to_string()],
            remove_testers: vec!["a".to_string()],
        };
        assert!(flag.apply(&edit, "admin", 2));
        assert_eq!(flag.testers, vec!["b".to_string()]);
        assert_eq!(flag.state, FeatureFlagRollout::Testers);

        let change = &flag.history[0];
        assert_eq!(change.by, "admin");
        assert_eq!(change.at, 2);
        assert_eq!(change.state, Some(FeatureFlagRollout::Testers));
        assert_eq!(change.added, vec!["b".to_string()]);
        assert_eq!(change.removed, vec!["a".to_string()]);
    }

    #[test]
    fn history_keeps_the_latest_edits() {
        let mut flag = state(FeatureFlagRollout::Off, &[]);

        for at in 0..(HISTORY_LENGTH as i64 + 5) {
            let edit = DataEditFeatureFlag {
                add_testers: vec![format!("user{at}")],
                ..Default::default()
            };
            flag.apply(&edit, "admin", at);
        }

        assert_eq!(flag.history.len(), HISTORY_LENGTH);
        assert_eq!(flag.history.first().unwrap().at, 5);
        assert_eq!(flag.history.last().unwrap().at, HISTORY_LENGTH as i64 + 4);
    }

    #[test]
    fn rollout_serializes_lowercase() {
        let json = serde_json::to_string(&FeatureFlagRollout::Everyone).unwrap();
        assert_eq!(json, "\"everyone\"");
    }
}
