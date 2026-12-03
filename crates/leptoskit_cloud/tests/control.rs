//! The control plane on a real port over SQLite: sign-up and personal
//! organisations, API tokens, invitations, membership rules, tenant
//! isolation, projects and environments, the audit log, the CLI's device
//! flow, and operators. The scenarios are in `support/scenarios.rs`, which
//! `postgres.rs` runs on Postgres too; the authorisation matrix is in
//! `authorization.rs`.

#![cfg(not(target_arch = "wasm32"))]

mod support;

use leptoskit_cloud::server::Control;
use support::grants;
use support::scenarios;
use support::waitlist;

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

/// A migrated in-memory SQLite database.
async fn sqlite() -> leptoskit_db::Db {
	leptoskit_db::testing::sqlite_migrated(leptoskit_cloud::MIGRATIONS).await
}

#[tokio::test]
async fn a_grant_outlasts_the_subscriptions_events() {
	let till = support::subscriptions::Till::default();
	let app = support::app_with(sqlite().await, grants::granting(&till)).await;
	grants::a_grant_outlasts_the_subscriptions_events(&app, &till).await;
}

#[tokio::test]
async fn a_grant_that_ends_falls_back() {
	let till = support::subscriptions::Till::default();
	let app = support::app_with(sqlite().await, grants::granting(&till)).await;
	grants::a_grant_that_ends_falls_back(&app, &till).await;
}

#[tokio::test]
async fn granted_usage_stops_at_what_the_plan_includes() {
	let till = support::subscriptions::Till::default();
	let app = support::app_with(sqlite().await, grants::granting(&till)).await;
	grants::granted_usage_stops_at_what_the_plan_includes(&app, &till).await;
}

#[tokio::test]
async fn the_trial_is_given_once() {
	let till = support::subscriptions::Till::default();
	let app = support::app_with(sqlite().await, grants::trialling(&till)).await;
	grants::the_trial_is_given_once(&app, &till).await;
}

#[tokio::test]
async fn an_invite_gives_its_plan_once_and_never_over_another() {
	let till = support::subscriptions::Till::default();
	let app = support::app_with(sqlite().await, grants::trialling_by_invite(&till)).await;
	grants::an_invite_gives_its_plan_once_and_never_over_another(&app, &till).await;
}

#[tokio::test]
async fn metered_overage_skips_unpaid_grants_agreement_plans_and_expired_grants() {
	let till = support::subscriptions::Till::default();
	let solana = support::subscriptions::SolanaTestCluster::new();
	let app = support::app_with(
		sqlite().await,
		grants::metered_granting_and_solana(&till, &solana),
	)
	.await;
	grants::metered_overage_skips_unpaid_grants_agreement_plans_and_expired_grants(
		&app, &till, &solana,
	)
	.await;
}

#[tokio::test]
async fn a_plan_invite_cannot_be_re_redeemed_after_expiry_or_revoke() {
	let till = support::subscriptions::Till::default();
	let app = support::app_with(sqlite().await, grants::trialling_by_invite(&till)).await;
	grants::a_plan_invite_cannot_be_re_redeemed_after_expiry_or_revoke(&app).await;
}

#[tokio::test]
async fn redeeming_without_admission_or_plan_consumes_no_use() {
	let till = support::subscriptions::Till::default();
	let app = support::app_with(sqlite().await, grants::granting(&till)).await;
	grants::redeeming_without_admission_or_plan_consumes_no_use(&app).await;
}

#[tokio::test]
async fn an_expired_unswept_grant_is_not_reported_live_and_settle_clears_it() {
	let till = support::subscriptions::Till::default();
	let app = support::app_with(sqlite().await, grants::granting(&till)).await;
	grants::an_expired_unswept_grant_is_not_reported_live_and_settle_clears_it(&app, &till).await;
}

#[tokio::test]
async fn a_grant_wakes_and_sleeps_an_oversized_environment() {
	let till = support::subscriptions::Till::default();
	let app = support::app_with(sqlite().await, grants::granting_with_scale_limits(&till)).await;
	grants::a_grant_wakes_and_sleeps_an_oversized_environment(&app).await;
}

#[tokio::test]
async fn concurrent_grant_and_invite_mutations_retry_unique_races() {
	let till = support::subscriptions::Till::default();
	let app = support::app_with(sqlite().await, grants::trialling_by_invite(&till)).await;
	grants::concurrent_grant_and_invite_mutations_retry_unique_races(&app).await;
}

#[tokio::test]
async fn an_ended_grant_decides_nothing_before_it_is_swept() {
	let till = support::subscriptions::Till::default();
	let app = support::app_with(sqlite().await, grants::granting_with_scale_limits(&till)).await;
	grants::an_ended_grant_decides_nothing_before_it_is_swept(&app).await;
}

#[tokio::test]
async fn a_backlog_of_ended_grants_is_ended_in_one_sweep() {
	let till = support::subscriptions::Till::default();
	let app = support::app_with(sqlite().await, grants::granting_a_row_a_batch(&till)).await;
	grants::a_backlog_of_ended_grants_is_ended_in_one_sweep(&app).await;
}

#[tokio::test]
async fn usage_on_a_trial_is_not_charged_once_a_subscription_starts() {
	let till = support::subscriptions::Till::default();
	let solana = support::subscriptions::SolanaTestCluster::new();
	let app = support::app_with(
		sqlite().await,
		grants::metered_trial_and_solana(&till, &solana),
	)
	.await;
	grants::usage_on_a_trial_is_not_charged_once_a_subscription_starts(&app, &till, &solana).await;
}

#[tokio::test]
async fn a_cap_raised_under_metered_stripe_comes_down_on_fixed_solana() {
	let till = support::subscriptions::Till::default();
	let solana = support::subscriptions::SolanaTestCluster::new();
	let app = support::app_with(
		sqlite().await,
		grants::metered_stripe_and_fixed_solana(&till, &solana),
	)
	.await;
	grants::a_cap_raised_under_metered_stripe_comes_down_on_fixed_solana(&app, &till, &solana)
		.await;
}

#[tokio::test]
async fn a_paying_organization_never_counts_as_free() {
	let till = support::subscriptions::Till::default();
	let app = support::app_with(sqlite().await, grants::granting(&till)).await;
	grants::a_paying_organization_never_counts_as_free(&app, &till).await;
}

#[tokio::test]
async fn replacing_an_ended_grant_records_its_expiry_once() {
	let till = support::subscriptions::Till::default();
	let app = support::app_with(sqlite().await, grants::granting(&till)).await;
	grants::replacing_an_ended_grant_records_its_expiry_once(&app).await;
}

#[tokio::test]
async fn the_sweeper_puts_right_a_plan_an_earlier_release_wrote() {
	let till = support::subscriptions::Till::default();
	let solana = support::subscriptions::SolanaTestCluster::new();
	let app = support::app_with(
		sqlite().await,
		grants::metered_granting_and_solana(&till, &solana),
	)
	.await;
	grants::the_sweeper_puts_right_a_plan_an_earlier_release_wrote(&app, &till, &solana).await;
}

#[tokio::test]
async fn the_sweeper_records_a_redemption_an_earlier_release_left_out() {
	let till = support::subscriptions::Till::default();
	let app = support::app_with(sqlite().await, grants::granting(&till)).await;
	grants::the_sweeper_records_a_redemption_an_earlier_release_left_out(&app).await;
}

#[tokio::test]
async fn the_months_a_grant_is_held_in_are_recorded() {
	let till = support::subscriptions::Till::default();
	let app = support::app_with(sqlite().await, grants::granting(&till)).await;
	grants::the_months_a_grant_is_held_in_are_recorded(&app).await;
}

#[tokio::test]
async fn enforcement_decides_again_when_it_queues() {
	let till = support::subscriptions::Till::default();
	let app = support::app_with(sqlite().await, grants::granting_with_scale_limits(&till)).await;
	grants::enforcement_decides_again_when_it_queues(&app).await;
}

#[tokio::test]
async fn a_control_plane_asks_about_every_subscription_before_it_exports() {
	let till = support::subscriptions::Till::default();
	let solana = support::subscriptions::SolanaTestCluster::new();
	let app = support::app_with(
		sqlite().await,
		grants::metered_granting_and_solana(&till, &solana),
	)
	.await;
	grants::a_control_plane_asks_about_every_subscription_before_it_exports(&app, &till, &solana)
		.await;
}

#[tokio::test]
async fn an_admission_by_an_earlier_release_is_a_redemption() {
	let till = support::subscriptions::Till::default();
	let app = support::app_with(sqlite().await, grants::trialling_by_invite(&till)).await;
	grants::an_admission_by_an_earlier_release_is_a_redemption(&app).await;
}

#[tokio::test]
async fn the_usage_report_charges_only_what_is_paid() {
	let till = support::subscriptions::Till::default();
	let app = support::app_with(sqlite().await, grants::granting(&till)).await;
	grants::the_usage_report_charges_only_what_is_paid(&app, &till).await;
}

#[tokio::test]
async fn a_grant_put_while_a_reservation_waits_makes_its_quote_stale() {
	let till = support::subscriptions::Till::default();
	let solana = support::subscriptions::SolanaTestCluster::new();
	let held = grants::HeldRpc::new(&solana);
	let app = support::app_with(
		sqlite().await,
		grants::metered_granting_and_held_solana(&till, &solana, &held),
	)
	.await;
	grants::a_grant_put_while_a_reservation_waits_makes_its_quote_stale(&app, &solana, &held).await;
}

#[tokio::test]
async fn a_sweep_records_only_grants_made_by_the_time_it_read() {
	let till = support::subscriptions::Till::default();
	let app = support::app_with(sqlite().await, grants::granting(&till)).await;
	grants::a_sweep_records_only_grants_made_by_the_time_it_read(&app).await;
}

/// The control plane refuses to start with a trial of a plan its catalogue
/// doesn't have, or of no length.
#[tokio::test]
async fn a_trial_needs_a_plan_in_the_catalogue() {
	let storage = tempfile::tempdir().expect("a storage directory");

	for (plan, days) in [("gold", 30), ("pro", 0)] {
		let db = sqlite().await;
		let mut config = support::config(storage.path());
		config.catalogue = Some(grants::catalogue());
		config.trial = Some(leptoskit_cloud::server::Trial {
			plan: plan.to_owned(),
			days,
		});
		let Err(error) = Control::start(&db, config).await else {
			panic!("a trial of `{plan}` for {days} days started");
		};
		assert!(error.to_string().contains("trial"), "{error}");
	}
	// Without a catalogue, nothing is a plan.
	let db = sqlite().await;
	let mut config = support::config(storage.path());
	config.trial = Some(leptoskit_cloud::server::Trial {
		plan: "pro".to_owned(),
		days: 30,
	});
	assert!(Control::start(&db, config).await.is_err());
}

#[tokio::test]
async fn the_plan_grants_migration_keeps_every_plan() {
	let db = leptoskit_db::Db::connect("sqlite::memory:")
		.await
		.expect("an in-memory database");
	grants::the_migration_keeps_every_plan(&db, leptoskit_cloud::MIGRATIONS).await;
}

#[tokio::test]
async fn the_waitlist_is_closed_unless_invite_only() {
	let app = support::app_on(sqlite().await).await;
	waitlist::the_waitlist_is_closed_unless_invite_only(&app).await;
}

#[tokio::test]
async fn people_wait_until_an_operator_lets_them_in() {
	let till = support::subscriptions::Till::default();
	let app = support::app_with(sqlite().await, grants::trialling_by_invite(&till)).await;
	waitlist::people_wait_until_an_operator_lets_them_in(&app).await;
}

#[tokio::test]
async fn an_invite_lets_a_waiting_person_in_too() {
	let till = support::subscriptions::Till::default();
	let app = support::app_with(sqlite().await, grants::trialling_by_invite(&till)).await;
	waitlist::an_invite_lets_a_waiting_person_in_too(&app).await;
}

#[tokio::test]
async fn admitting_someone_already_in_changes_nothing() {
	let till = support::subscriptions::Till::default();
	let app = support::app_with(sqlite().await, grants::trialling_by_invite(&till)).await;
	waitlist::admitting_someone_already_in_changes_nothing(&app).await;
}

#[tokio::test]
async fn an_organisation_invitation_lets_a_waiting_person_in() {
	let till = support::subscriptions::Till::default();
	let app = support::app_with(sqlite().await, grants::trialling_by_invite(&till)).await;
	waitlist::an_organisation_invitation_lets_a_waiting_person_in(&app).await;
}

#[tokio::test]
async fn joining_answers_who_is_in_and_refuses_tokens() {
	let till = support::subscriptions::Till::default();
	let app = support::app_with(sqlite().await, grants::trialling_by_invite(&till)).await;
	waitlist::joining_answers_who_is_in_and_refuses_tokens(&app).await;
}

#[tokio::test]
async fn concurrent_joins_and_admissions_retry_unique_races() {
	let till = support::subscriptions::Till::default();
	let app = support::app_with(sqlite().await, grants::trialling_by_invite(&till)).await;
	waitlist::concurrent_joins_and_admissions_retry_unique_races(&app).await;
}

#[tokio::test]
async fn concurrent_acceptances_of_an_invitation_answer_alike() {
	let till = support::subscriptions::Till::default();
	let app = support::app_with(sqlite().await, grants::trialling_by_invite(&till)).await;
	waitlist::concurrent_acceptances_of_an_invitation_answer_alike(&app).await;
}
