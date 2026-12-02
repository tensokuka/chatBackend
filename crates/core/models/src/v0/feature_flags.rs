auto_derived!(
    /// Who a feature flag is turned on for
    #[derive(Copy, Default)]
    #[serde(rename_all = "lowercase")]
    pub enum FeatureFlagRollout {
        /// Nobody
        #[default]
        Off,
        /// Only the listed testers
        Testers,
        /// Every user
        Everyone,
    }

    /// One edit made to a feature flag
    pub struct FeatureFlagChange {
        /// Id of the user who made the edit
        pub by: String,
        /// When it was made, in Unix milliseconds
        pub at: i64,
        /// New rollout, if it changed
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub state: Option<FeatureFlagRollout>,
        /// Testers added
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        pub added: Vec<String>,
        /// Testers removed
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        pub removed: Vec<String>,
    }

    /// Feature flags turned on for the current user
    pub struct UserFeatureFlags {
        /// Keys of the flags that are on
        pub flags: Vec<String>,
        /// Whether the user may manage feature flags
        pub admin: bool,
    }

    /// A feature flag and its rollout, as seen by flag admins
    pub struct FeatureFlag {
        /// Key used in code and the API
        pub key: String,
        /// Human readable name
        pub name: String,
        /// What the flag gates
        pub description: String,
        /// Meant to stay at testers for good: a per-user permission
        #[serde(default)]
        pub permanent: bool,
        /// Current rollout
        pub state: FeatureFlagRollout,
        /// Users the flag is on for while the state is `testers`
        pub testers: Vec<String>,
        /// Recent changes, oldest first
        pub history: Vec<FeatureFlagChange>,
    }

    /// Changes to a feature flag
    #[derive(Default)]
    pub struct DataEditFeatureFlag {
        /// New rollout
        #[serde(skip_serializing_if = "Option::is_none")]
        pub state: Option<FeatureFlagRollout>,
        /// Users to add as testers
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        pub add_testers: Vec<String>,
        /// Users to remove as testers
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        pub remove_testers: Vec<String>,
    }
);
