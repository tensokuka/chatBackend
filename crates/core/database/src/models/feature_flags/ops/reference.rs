use revolt_result::Result;

use crate::{FeatureFlagState, ReferenceDb};

use super::AbstractFeatureFlags;

#[async_trait]
impl AbstractFeatureFlags for ReferenceDb {
    async fn fetch_feature_flags(&self) -> Result<Vec<FeatureFlagState>> {
        Ok(self.feature_flags.lock().await.values().cloned().collect())
    }

    async fn set_feature_flag(&self, state: &FeatureFlagState) -> Result<()> {
        self.feature_flags
            .lock()
            .await
            .insert(state.id.clone(), state.clone());
        Ok(())
    }
}
