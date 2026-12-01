use revolt_database::{Database, User, user_feature_flags};
use revolt_models::v0;
use revolt_result::Result;
use rocket::{State, serde::json::Json};

/// # Fetch My Feature Flags
///
/// Fetch the feature flags turned on for the current user, and whether they
/// may manage feature flags.
#[openapi(tag = "Feature Flags")]
#[get("/@me")]
pub async fn fetch(db: &State<Database>, user: User) -> Result<Json<v0::UserFeatureFlags>> {
    user_feature_flags(db, &user.id).await.map(Json)
}

#[cfg(test)]
mod test {
    use crate::{
        rocket,
        util::test::{PubSubTestHelper, TestHarness},
    };
    use revolt_database::{FeatureFlag, edit_feature_flag, events::client::EventV1};
    use revolt_models::v0;
    use rocket::http::{Header, Status};

    #[rocket::async_test]
    async fn lists_only_flags_on_for_the_user() {
        let harness = TestHarness::new().await;
        let (_, session, user) = harness.new_user().await;
        let (_, other_session, _) = harness.new_user().await;

        // User events go to the private "{id}!" topic
        let mut events = PubSubTestHelper::new(&format!("{}!", user.id)).await;

        edit_feature_flag(
            &harness.db,
            FeatureFlag::Calendar,
            &v0::DataEditFeatureFlag {
                state: Some(v0::FeatureFlagRollout::Testers),
                add_testers: vec![user.id.clone()],
                ..Default::default()
            },
            &user.id,
        )
        .await
        .expect("edit");

        let event = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            events.wait_for_event(|event| matches!(event, EventV1::FeatureFlags { .. })),
        )
        .await
        .expect("FeatureFlags event for the new tester");
        let EventV1::FeatureFlags { flags } = event else {
            unreachable!()
        };
        assert_eq!(flags, vec!["calendar".to_string()]);

        let response = harness
            .client
            .get("/flags/@me")
            .header(Header::new("x-session-token", session.token.to_string()))
            .dispatch()
            .await;
        assert_eq!(response.status(), Status::Ok);
        let flags: v0::UserFeatureFlags = response.into_json().await.expect("flags");
        assert_eq!(flags.flags, vec!["calendar".to_string()]);
        assert!(!flags.admin);

        let response = harness
            .client
            .get("/flags/@me")
            .header(Header::new(
                "x-session-token",
                other_session.token.to_string(),
            ))
            .dispatch()
            .await;
        let flags: v0::UserFeatureFlags = response.into_json().await.expect("flags");
        assert!(flags.flags.is_empty());
    }
}
