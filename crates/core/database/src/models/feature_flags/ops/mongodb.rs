use bson::{Document, to_document};
use mongodb::options::ReplaceOptions;
use revolt_result::Result;

use crate::{FeatureFlagState, MongoDb};

use super::AbstractFeatureFlags;

static COL: &str = "feature_flags";

#[async_trait]
impl AbstractFeatureFlags for MongoDb {
    async fn fetch_feature_flags(&self) -> Result<Vec<FeatureFlagState>> {
        query!(self, find, COL, doc! {})
    }

    async fn set_feature_flag(&self, state: &FeatureFlagState) -> Result<()> {
        let document =
            to_document(state).map_err(|_| create_database_error!("to_document", COL))?;
        self.col::<Document>(COL)
            .replace_one(doc! { "_id": &state.id }, document)
            .with_options(ReplaceOptions::builder().upsert(true).build())
            .await
            .map(|_| ())
            .map_err(|_| create_database_error!("replace_one", COL))
    }
}
