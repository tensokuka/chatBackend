use revolt_database::{edit_feature_flag, is_flag_admin, Database, FeatureFlag, User};
use revolt_models::v0;
use revolt_result::{create_error, Result};
use rocket::{serde::json::Json, State};

/// Most testers that can be added or removed in one edit
const MAX_TESTERS_PER_EDIT: usize = 100;

/// # Edit Feature Flag
///
/// Change who a feature flag is on for. Only for flag admins.
#[openapi(tag = "Feature Flags")]
#[patch("/<key>", data = "<data>")]
pub async fn edit(
    db: &State<Database>,
    user: User,
    key: String,
    data: Json<v0::DataEditFeatureFlag>,
) -> Result<Json<v0::FeatureFlag>> {
    if !is_flag_admin(db, &user.id).await {
        return Err(create_error!(NotPrivileged));
    }

    let flag = FeatureFlag::from_key(&key).ok_or_else(|| create_error!(NotFound))?;
    let data = data.into_inner();

    if data.add_testers.len() + data.remove_testers.len() > MAX_TESTERS_PER_EDIT {
        return Err(create_error!(InvalidOperation));
    }

    // Testers must be real users; removal accepts any id so stale ones can go
    for id in &data.add_testers {
        db.fetch_user(id).await?;
    }

    edit_feature_flag(db, flag, &data, &user.id).await.map(Json)
}

#[cfg(test)]
mod test {
    use crate::{rocket, util::test::TestHarness};
    use revolt_config::overwrite_config;
    use revolt_models::v0;
    use rocket::http::{ContentType, Header, Status};

    #[rocket::async_test]
    async fn admins_manage_flags_and_others_cannot() {
        // Config is read (and cached) when the harness starts, so the admin
        // server and role get fixed ids up front
        const SERVER: &str = "01FLAGADMINSERVER000000000";
        const ROLE: &str = "01FLAGADMINROLE00000000000";
        overwrite_config(|config| {
            config.features.flags.admin_server = SERVER.to_string();
            config.features.flags.admin_role = ROLE.to_string();
        })
        .await;

        let harness = TestHarness::new().await;
        let (_, owner_session, owner) = harness.new_user().await;
        let (_, admin_session, admin) = harness.new_user().await;
        let (_, member_session, member) = harness.new_user().await;
        let (_, _, tester) = harness.new_user().await;

        let (created, _) = harness.new_server(&owner).await;
        let mut server = created.clone();
        server.id = SERVER.to_string();
        harness.db.insert_server(&server).await.expect("server");

        let mut role = harness.new_role(&created, 1, None).await;
        role.id = ROLE.to_string();
        harness.db.insert_role(SERVER, &role).await.expect("role");

        for user in [&admin, &member] {
            revolt_database::Member::create(&harness.db, &server, user, None)
                .await
                .expect("member");
        }

        harness
            .db
            .update_member(
                &revolt_database::MemberCompositeKey {
                    server: SERVER.to_string(),
                    user: admin.id.clone(),
                },
                &revolt_database::PartialMember {
                    roles: Some(vec![ROLE.to_string()]),
                    ..Default::default()
                },
                vec![],
            )
            .await
            .expect("role");

        let body = json!(v0::DataEditFeatureFlag {
            state: Some(v0::FeatureFlagRollout::Testers),
            add_testers: vec![tester.id.clone()],
            ..Default::default()
        })
        .to_string();

        // Plain members can neither list nor edit
        for request in [
            harness.client.get("/flags"),
            harness
                .client
                .patch("/flags/calendar")
                .header(ContentType::JSON)
                .body(body.clone()),
        ] {
            let response = request
                .header(Header::new("x-session-token", member_session.token.clone()))
                .dispatch()
                .await;
            assert_eq!(response.status(), Status::Forbidden);
        }

        // Unknown flags and unknown users are rejected
        let response = harness
            .client
            .patch("/flags/nope")
            .header(ContentType::JSON)
            .body(body.clone())
            .header(Header::new("x-session-token", admin_session.token.clone()))
            .dispatch()
            .await;
        assert_eq!(response.status(), Status::NotFound);

        let response = harness
            .client
            .patch("/flags/calendar")
            .header(ContentType::JSON)
            .body(
                json!(v0::DataEditFeatureFlag {
                    add_testers: vec!["01NOTAREALUSER0000000000000".to_string()],
                    ..Default::default()
                })
                .to_string(),
            )
            .header(Header::new("x-session-token", admin_session.token.clone()))
            .dispatch()
            .await;
        assert_eq!(response.status(), Status::NotFound);

        // The role holder edits
        let response = harness
            .client
            .patch("/flags/calendar")
            .header(ContentType::JSON)
            .body(body)
            .header(Header::new("x-session-token", admin_session.token.clone()))
            .dispatch()
            .await;
        assert_eq!(response.status(), Status::Ok);
        let flag: v0::FeatureFlag = response.into_json().await.expect("flag");
        assert_eq!(flag.state, v0::FeatureFlagRollout::Testers);
        assert_eq!(flag.testers, vec![tester.id.clone()]);
        assert_eq!(flag.history.len(), 1);
        assert_eq!(flag.history[0].by, admin.id);

        // The owner lists, without holding the role
        let response = harness
            .client
            .get("/flags")
            .header(Header::new("x-session-token", owner_session.token.clone()))
            .dispatch()
            .await;
        assert_eq!(response.status(), Status::Ok);
        let flags: Vec<v0::FeatureFlag> = response.into_json().await.expect("flags");
        assert_eq!(flags.len(), revolt_database::FeatureFlag::ALL.len());
        assert_eq!(flags[0].testers, vec![tester.id.clone()]);

        // And /@me reports admin rights
        let response = harness
            .client
            .get("/flags/@me")
            .header(Header::new("x-session-token", owner_session.token.clone()))
            .dispatch()
            .await;
        let mine: v0::UserFeatureFlags = response.into_json().await.expect("flags");
        assert!(mine.admin);
        assert!(mine.flags.is_empty());
    }
}
