//! The control plane on a real port over SQLite: sign-up and personal
//! organisations, API tokens, invitations, membership rules, tenant
//! isolation, projects and environments, the audit log, the CLI's device
//! flow, and operators. The scenarios are in `support/scenarios.rs`, which
//! `postgres.rs` runs on Postgres too; the authorisation matrix is in
//! `authorization.rs`.

#![cfg(not(target_arch = "wasm32"))]

mod support;

use support::scenarios;

#[tokio::test]
async fn a_personal_organization_is_made_once() {
	scenarios::a_personal_organization_is_made_once(&support::app().await).await;
}

#[tokio::test]
async fn anonymous_callers_reach_nothing() {
	scenarios::anonymous_callers_reach_nothing(&support::app().await).await;
}

#[tokio::test]
async fn tokens_are_shown_once_and_stop_when_revoked() {
	scenarios::tokens_are_shown_once_and_stop_when_revoked(&support::app().await).await;
}

#[tokio::test]
async fn tokens_are_never_stronger_than_their_maker() {
	scenarios::tokens_are_never_stronger_than_their_maker(&support::app().await).await;
}

#[tokio::test]
async fn invitations_work_once_for_their_address() {
	scenarios::invitations_work_once_for_their_address(&support::app().await).await;
}

#[tokio::test]
async fn an_organization_keeps_an_owner() {
	scenarios::an_organization_keeps_an_owner(&support::app().await).await;
}

#[tokio::test]
async fn tenants_are_isolated() {
	scenarios::tenants_are_isolated(&support::app().await).await;
}

#[tokio::test]
async fn projects_and_environments() {
	scenarios::projects_and_environments(&support::app().await).await;
}

#[tokio::test]
async fn the_audit_log_names_the_actor_and_no_secrets() {
	scenarios::the_audit_log_names_the_actor_and_no_secrets(&support::app().await).await;
}

#[tokio::test]
async fn the_cli_signs_in_with_the_device_flow() {
	scenarios::the_cli_signs_in_with_the_device_flow(&support::app().await).await;
}

#[tokio::test]
async fn operators_are_granted_on_the_command_line() {
	scenarios::operators_are_granted_on_the_command_line(&support::app().await).await;
}

/// The CLI's client is registered once, however often the server starts.
#[tokio::test]
async fn the_cli_client_is_registered_once() {
	let db = leptoskit_db::testing::sqlite_migrated(leptoskit_cloud::MIGRATIONS).await;
	let first = support::app_on(db.clone()).await;
	let second = support::app_on(db).await;
	assert_eq!(
		first.control.cli_client_id(),
		second.control.cli_client_id()
	);
	let clients = second.control.idp().clients().await.expect("clients");
	assert_eq!(clients.len(), 1);
	assert_eq!(clients[0].name, leptoskit_cloud::server::CLI_CLIENT_NAME);
	assert!(clients[0].first_party);
}

#[tokio::test]
async fn tokens_never_grant_membership() {
	scenarios::tokens_never_grant_membership(&support::app().await).await;
}

#[tokio::test]
async fn an_invitation_needs_its_inviters_authority() {
	scenarios::an_invitation_needs_its_inviters_authority(&support::app().await).await;
}

#[tokio::test]
async fn replacing_an_invitation_needs_authority_over_it() {
	scenarios::replacing_an_invitation_needs_authority_over_it(&support::app().await).await;
}

#[tokio::test]
async fn an_organisation_mails_an_address_a_few_times_an_hour() {
	scenarios::an_organisation_mails_an_address_a_few_times_an_hour(&support::app().await).await;
}

#[tokio::test]
async fn personal_organizations_cannot_be_squatted() {
	scenarios::personal_organizations_cannot_be_squatted(&support::app().await).await;
}

#[tokio::test]
async fn token_secrets_are_never_stored() {
	scenarios::token_secrets_are_never_stored(&support::app().await).await;
}

#[tokio::test]
async fn the_last_owner_stays_under_concurrent_changes() {
	scenarios::the_last_owner_stays_under_concurrent_changes(&support::app().await).await;
}

#[tokio::test]
async fn caps_hold_under_concurrent_creates() {
	scenarios::caps_hold_under_concurrent_creates(&support::app().await).await;
}

#[tokio::test]
async fn a_members_tokens_follow_their_role() {
	scenarios::a_members_tokens_follow_their_role(&support::app().await).await;
}

#[tokio::test]
async fn an_owner_renames_an_organisation() {
	scenarios::an_owner_renames_an_organisation(&support::app().await).await;
}

async fn invite_only_app() -> support::App {
	let db = leptoskit_db::testing::sqlite_migrated(leptoskit_cloud::MIGRATIONS).await;
	support::app_with(db, |config| config.invite_only = true).await
}

#[tokio::test]
async fn invite_only_gates_uninvited_accounts_and_admits_operators() {
	support::invites::invite_only_gates_uninvited_accounts_and_admits_operators(
		&invite_only_app().await,
	)
	.await;
}

#[tokio::test]
async fn single_use_and_cohort_invites_with_secret_hygiene() {
	support::invites::single_use_and_cohort_invites_with_secret_hygiene(&invite_only_app().await)
		.await;
}

#[tokio::test]
async fn email_restricted_expired_and_revoked_invites() {
	support::invites::email_restricted_expired_and_revoked_invites(&invite_only_app().await).await;
}

#[tokio::test]
async fn org_invitation_auto_admits_in_invite_only_mode() {
	support::invites::org_invitation_auto_admits_in_invite_only_mode(&invite_only_app().await)
		.await;
}
