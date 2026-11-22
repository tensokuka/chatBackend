use revolt_result::Result;

use crate::FeatureFlagState;

#[cfg(feature = "mongodb")]
mod mongodb;
mod reference;

#[async_trait]
pub trait AbstractFeatureFlags: Sync + Send {
    /// Fetch the stored state of every feature flag
    async fn fetch_feature_flags(&self) -> Result<Vec<FeatureFlagState>>;

    /// Replace the stored state of a feature flag
    async fn set_feature_flag(&self, state: &FeatureFlagState) -> Result<()>;
}
