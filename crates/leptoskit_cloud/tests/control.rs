//! The control plane on a real port over SQLite: sign-up and personal
//! organisations, API tokens, invitations, membership rules, tenant
//! isolation, projects and environments, the audit log, the CLI's device
//! flow, and operators. The scenarios are in `support/scenarios.rs`, which
//! `postgres.rs` runs on Postgres too; the authorisation matrix is in
//! `authorization.rs`.

#![cfg(not(target_arch = "wasm32"))]

mod support;

use leptoskit_cloud::server::Control;
use support::access;
use support::disabling;
use support::grants;
use support::leaving;
use support::merging;
use support::organizations;
use support::pictures;
use support::scenarios;
use support::sharing;
use support::transfers;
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

#[tokio::test]
async fn deleting_an_account_takes_its_own_organization_and_leaves_others() {
	leaving::deleting_an_account_takes_its_own_organization_and_leaves_others(
		&support::app().await,
	)
	.await;
}

#[tokio::test]
async fn an_account_that_must_hand_things_over_first_says_what() {
	leaving::an_account_that_must_hand_things_over_first_says_what(&support::app().await).await;
}

#[tokio::test]
async fn merging_an_account_retires_its_credentials_and_moves_its_memberships() {
	merging::merging_an_account_retires_its_credentials_and_moves_its_memberships(
		&support::app().await,
	)
	.await;
}

#[tokio::test]
async fn merging_an_account_moves_its_roles_on_projects() {
	merging::merging_an_account_moves_its_roles_on_projects(&support::app().await).await;
}

#[tokio::test]
async fn a_contributor_works_on_the_projects_they_are_given() {
	access::a_contributor_works_on_the_projects_they_are_given(&support::app().await).await;
}

#[tokio::test]
async fn a_projects_admin_says_who_works_on_it() {
	access::a_projects_admin_says_who_works_on_it(&support::app().await).await;
}

#[tokio::test]
async fn an_invitation_brings_its_projects() {
	access::an_invitation_brings_its_projects(&support::app().await).await;
}

#[tokio::test]
async fn a_token_reaches_the_projects_its_maker_does() {
	access::a_token_reaches_the_projects_its_maker_does(&support::app().await).await;
}

#[tokio::test]
async fn pictures_are_set_replaced_and_served() {
	pictures::pictures_are_set_replaced_and_served(&support::app().await).await;
}

#[tokio::test]
async fn every_refused_picture_says_why() {
	pictures::every_refused_picture_says_why(&support::app().await).await;
}

#[tokio::test]
async fn pictures_go_with_what_they_belong_to() {
	pictures::pictures_go_with_what_they_belong_to(&support::app().await).await;
}

#[tokio::test]
async fn a_persons_picture_leaves_with_them() {
	pictures::a_persons_picture_leaves_with_them(&support::app().await).await;
}

#[tokio::test]
async fn a_deploy_offers_a_logo_only_where_there_is_none() {
	pictures::a_deploy_offers_a_logo_only_where_there_is_none(&support::app().await).await;
}

#[tokio::test]
async fn a_transferred_project_keeps_running() {
	transfers::a_transferred_project_keeps_running(&support::app().await).await;
}

#[tokio::test]
async fn only_who_runs_both_ends_transfers_a_project() {
	transfers::only_who_runs_both_ends_transfers_a_project(&support::app().await).await;
}

#[tokio::test]
async fn a_transfer_waits_for_what_is_under_way() {
	transfers::a_transfer_waits_for_what_is_under_way(&support::app().await).await;
}

#[tokio::test]
async fn a_transfer_fits_the_plan_it_goes_to() {
	let till = support::subscriptions::Till::default();
	let app = support::app_with(sqlite().await, grants::granting_with_scale_limits(&till)).await;
	transfers::a_transfer_fits_the_plan_it_goes_to(&app).await;
}

#[tokio::test]
async fn disabling_an_account_stops_its_api_tokens() {
	disabling::disabling_an_account_stops_its_api_tokens(&support::app().await).await;
}

async fn sharing_app() -> support::App {
	let db = leptoskit_db::testing::sqlite_migrated(leptoskit_cloud::MIGRATIONS).await;
	support::app_with(db, |config| config.relay = Some(sharing::RELAY.to_owned())).await
}

#[tokio::test]
async fn a_ticket_lets_an_account_in_at_the_relay() {
	sharing::a_ticket_lets_an_account_in_at_the_relay(&sharing_app().await).await;
}

#[tokio::test]
async fn the_relay_takes_no_other_token() {
	sharing::the_relay_takes_no_other_token(&sharing_app().await).await;
}

#[tokio::test]
async fn a_review_opens_to_who_may_deploy_it() {
	sharing::a_review_opens_to_who_may_deploy_it(&sharing_app().await).await;
}

#[tokio::test]
async fn an_entry_opens_only_its_own_review() {
	sharing::an_entry_opens_only_its_own_review(&sharing_app().await).await;
}

#[tokio::test]
async fn a_cloud_without_a_relay_shares_no_reviews() {
	sharing::a_cloud_without_a_relay_shares_no_reviews(&support::app().await).await;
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
	let app = support::app_with(sqlite().await, scenarios::capped).await;
	scenarios::caps_hold_under_concurrent_creates(&app).await;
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
async fn a_removed_or_demoted_personal_owner_cannot_redeem_an_invite() {
	let till = support::subscriptions::Till::default();
	let app = support::app_with(sqlite().await, grants::trialling_by_invite(&till)).await;
	grants::a_removed_or_demoted_personal_owner_cannot_redeem_an_invite(&app).await;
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
async fn a_deploy_that_fits_starts_an_oversized_environment() {
	let till = support::subscriptions::Till::default();
	let app = support::app_with(sqlite().await, grants::granting_with_scale_limits(&till)).await;
	grants::a_deploy_that_fits_starts_an_oversized_environment(&app).await;
}

#[tokio::test]
async fn each_process_is_brought_within_the_plan_in_turn() {
	let till = support::subscriptions::Till::default();
	let app = support::app_with(sqlite().await, grants::granting_with_scale_limits(&till)).await;
	grants::each_process_is_brought_within_the_plan_in_turn(&app).await;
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

/// A control plane with no price catalogue refuses to start unless its
/// operator opted in to running that way, and a catalogue needs no opt-in.
#[tokio::test]
async fn a_control_plane_needs_a_catalogue_or_the_operators_opt_in() {
	let storage = tempfile::tempdir().expect("a storage directory");

	// Without a catalogue and without the opt-in, it refuses, and says why.
	let db = sqlite().await;
	let mut config = support::config(storage.path());
	config.allow_unpriced = false;
	let Err(error) = Control::start(&db, config).await else {
		panic!("a control plane with no catalogue and no opt-in started");
	};
	assert!(error.to_string().contains("no price catalogue"), "{error}");

	// The opt-in runs it, for local development.
	let db = sqlite().await;
	let config = support::config(storage.path());
	Control::start(&db, config)
		.await
		.expect("the opted-in control plane starts");

	// A catalogue runs it, with no opt-in anywhere.
	let db = sqlite().await;
	let mut config = support::config(storage.path());
	config.allow_unpriced = false;
	config.catalogue = Some(grants::catalogue());
	Control::start(&db, config)
		.await
		.expect("a priced control plane starts");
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

/// The words of an email's HTML without its tags: a long name has places to
/// break inside it, each a tag of its own.
fn words_of(html: &str) -> String {
	let mut words = String::with_capacity(html.len());
	let mut in_tag = false;

	for character in html.chars() {
		match character {
			'<' => in_tag = true,
			'>' => in_tag = false,

			other if !in_tag => words.push(other),
			_ => {}
		}
	}

	words
}

#[tokio::test]
async fn environment_variable_changes_email_all_active_admins_with_warning() {
	use leptoskit_auth::Keys;
	use leptoskit_cloud::server::EnvironmentSnapshot;
	use leptoskit_cloud::server::bootstrap_operator;

	let db = leptoskit_db::testing::sqlite_migrated(leptoskit_cloud::MIGRATIONS).await;
	let admin1 = bootstrap_operator(&db, "admin1@example.test")
		.await
		.expect("admin1");
	let _admin2 = bootstrap_operator(&db, "admin2@example.test")
		.await
		.expect("admin2");
	let disabled_id = bootstrap_operator(&db, "disabled@example.test")
		.await
		.expect("disabled admin");
	assert_ne!(admin1, disabled_id);

	// Disable the third operator account so we verify disabled admins are
	// skipped.
	let disabled_hex = disabled_id.uuid().simple().to_string();
	db.run_script(&format!(
		"UPDATE \"auth_accounts\" SET \"disabled_at\" = '2026-01-01T00:00:00Z' WHERE \"id\" = \
		 X'{disabled_hex}'"
	))
	.await
	.expect("disable account");

	let vault_k1 = Keys::single("k1", [11; 32]);
	let base_env = || {
		EnvironmentSnapshot::from_iter([
			("LEPTOSKIT_CLOUD_ORIGIN", "https://cloud.example.test"),
			(
				"LEPTOSKIT_CLOUD_MAIL_FROM",
				"LeptosKit Cloud <old@example.test>",
			),
			(
				"LEPTOSKIT_CLOUD_SMTP_URL",
				"smtps://cloud:SUPER-SECRET-SMTP-PASS@smtp.example.test:465",
			),
			("LEPTOSKIT_CLOUD_STRIPE_TEST_MODE", "true"),
			("LEPTOSKIT_CLOUD_VAULT_KEYS", "k1:SECRET-VAULT-RING-V1"),
		])
	};

	// 1. First boot creates baseline without spamming admins.
	let first = support::app_with(db.clone(), |config| {
		config.vault = vault_k1.clone();
		config.environment_variables = base_env();
	})
	.await;
	assert_eq!(first.mailbox.messages().len(), 0);

	// 2. Restart with identical environment variables sends zero emails.
	let unchanged = support::app_with(db.clone(), |config| {
		config.vault = vault_k1.clone();
		config.environment_variables = base_env();
	})
	.await;
	assert_eq!(unchanged.mailbox.messages().len(), 0);

	// 3. Restart with 1 added, 1 changed, and 1 removed env var alerts both
	//    active admins.
	let changed_env = EnvironmentSnapshot::from_iter([
		("LEPTOSKIT_CLOUD_ORIGIN", "https://cloud.example.test"),
		(
			"LEPTOSKIT_CLOUD_MAIL_FROM",
			"LeptosKit Cloud <new@example.test>",
		),
		(
			"LEPTOSKIT_CLOUD_SMTP_URL",
			"smtps://cloud:SUPER-SECRET-SMTP-PASS@smtp.example.test:465",
		),
		("LEPTOSKIT_CLOUD_INVITE_ONLY", "true"),
		("LEPTOSKIT_CLOUD_VAULT_KEYS", "k1:SECRET-VAULT-RING-V1"),
	]);
	let changed = support::app_with(db.clone(), |config| {
		config.vault = vault_k1;
		config.environment_variables = changed_env;
	})
	.await;
	let messages = changed.mailbox.messages();
	assert_eq!(messages.len(), 2);
	let mut recipients: Vec<&str> = messages.iter().map(|m| m.to.as_str()).collect();
	recipients.sort_unstable();
	assert_eq!(
		recipients,
		vec!["admin1@example.test", "admin2@example.test"]
	);

	for mail in &messages {
		assert_eq!(
			mail.subject,
			"LeptosKit Cloud: 3 environment variables changed"
		);
		assert!(mail.text.contains("Added: LEPTOSKIT_CLOUD_INVITE_ONLY"));
		assert!(mail.text.contains("Changed: LEPTOSKIT_CLOUD_MAIL_FROM"));
		assert!(
			mail.text
				.contains("Removed: LEPTOSKIT_CLOUD_STRIPE_TEST_MODE")
		);
		assert!(mail.text.contains("Didn't recognise this?"));
		assert!(!mail.text.contains("SUPER-SECRET-SMTP-PASS"));
		assert!(!mail.text.contains("new@example.test"));

		assert!(!mail.text.contains("old@example.test"));
		assert!(!mail.text.contains("SECRET-VAULT-RING-V1"));

		let html = mail.html.as_deref().expect("branded HTML version");
		assert!(html.starts_with("<!DOCTYPE html"));
		assert!(html.contains("Configuration alert"));
		let shown = words_of(html);
		assert!(shown.contains("LEPTOSKIT_CLOUD_INVITE_ONLY"), "{shown}");
		assert!(shown.contains("LEPTOSKIT_CLOUD_MAIL_FROM"), "{shown}");
		assert!(
			shown.contains("LEPTOSKIT_CLOUD_STRIPE_TEST_MODE"),
			"{shown}"
		);
		assert!(
			html.contains("Didn&#x27;t recognise this?") || html.contains("Didn't recognise this?")
		);

		assert!(!html.contains("SUPER-SECRET-SMTP-PASS"));
		assert!(!html.contains("new@example.test"));
	}

	// Verify DB snapshot table and audit log never store raw values.
	let sys = db.system("inspect env monitor state");
	let snapshots = leptoskit_cloud::tables::ControlEnvSnapshot::query()
		.all(&sys)
		.await
		.expect("snapshots");
	assert_eq!(snapshots.len(), 1);
	let snapshot_json = serde_json::to_string(&snapshots[0].fingerprints.0).expect("json");
	assert!(!snapshot_json.contains("SUPER-SECRET-SMTP-PASS"));
	assert!(!snapshot_json.contains("new@example.test"));
	assert!(!snapshot_json.contains("SECRET-VAULT-RING-V1"));

	let audits = leptoskit_cloud::tables::AuditEvent::query()
		.filter(|row| row.action.eq("control.env.changed"))
		.all(&sys)
		.await
		.expect("audit entries");
	assert_eq!(audits.len(), 1);
	let target = audits[0].target.as_deref().expect("audit target");
	assert!(target.contains("+LEPTOSKIT_CLOUD_INVITE_ONLY"));
	assert!(target.contains("~LEPTOSKIT_CLOUD_MAIL_FROM"));
	assert!(target.contains("-LEPTOSKIT_CLOUD_STRIPE_TEST_MODE"));
	assert!(!target.contains("new@example.test"));
}

#[tokio::test]
async fn vault_key_rotation_and_retirement_env_change_alerts() {
	use leptoskit_auth::Keys;
	use leptoskit_cloud::server::EnvironmentSnapshot;
	use leptoskit_cloud::server::bootstrap_operator;

	let db = leptoskit_db::testing::sqlite_migrated(leptoskit_cloud::MIGRATIONS).await;
	bootstrap_operator(&db, "admin@example.test")
		.await
		.expect("admin");

	let vault_k1 = Keys::single("k1", [11; 32]);
	let base_env = EnvironmentSnapshot::from_iter([
		("LEPTOSKIT_CLOUD_ORIGIN", "https://cloud.example.test"),
		(
			"LEPTOSKIT_CLOUD_MAIL_FROM",
			"LeptosKit Cloud <cloud@example.test>",
		),
		("LEPTOSKIT_CLOUD_VAULT_KEYS", "k1:SECRET-VAULT-RING-V1"),
	]);
	let _baseline = support::app_with(db.clone(), |config| {
		config.vault = vault_k1;
		config.environment_variables = base_env.clone();
	})
	.await;

	// Rotating vault keys (k2 prepended while retaining k1) reports ONLY
	// LEPTOSKIT_CLOUD_VAULT_KEYS as changed, not every unchanged variable.
	let k1_b64 =
		base64::Engine::encode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, [11; 32]);
	let k2_b64 =
		base64::Engine::encode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, [22; 32]);
	let rotated_ring = format!("k2:{k2_b64},k1:{k1_b64}");
	let vault_k2_k1 = Keys::parse(&rotated_ring).expect("rotated key ring");
	let mut rotated_env = base_env;
	rotated_env.insert("LEPTOSKIT_CLOUD_VAULT_KEYS", &rotated_ring);

	let rotated = support::app_with(db.clone(), |config| {
		config.vault = vault_k2_k1;
		config.environment_variables = rotated_env.clone();
	})
	.await;
	let rotated_msgs = rotated.mailbox.messages();
	assert_eq!(rotated_msgs.len(), 1);
	assert_eq!(
		rotated_msgs[0].subject,
		"LeptosKit Cloud: Environment variable changed (LEPTOSKIT_CLOUD_VAULT_KEYS)"
	);
	assert!(!rotated_msgs[0].text.contains("LEPTOSKIT_CLOUD_MAIL_FROM"));
	assert!(!rotated_msgs[0].text.contains("previous vault key"));

	// Retiring k2 completely (replacing with k3 alone) still warns admins
	// and flags the retired fingerprint key.
	let vault_k3 = Keys::single("k3", [33; 32]);
	let mut retired_env = rotated_env;
	retired_env.insert("LEPTOSKIT_CLOUD_VAULT_KEYS", "k3:RETIRED-ROTATION");
	let retired = support::app_with(db.clone(), |config| {
		config.vault = vault_k3;
		config.environment_variables = retired_env;
	})
	.await;
	let retired_msgs = retired.mailbox.messages();
	assert_eq!(retired_msgs.len(), 1);
	assert!(retired_msgs[0].text.contains("previous vault key"));
	assert!(
		retired_msgs[0]
			.html
			.as_deref()
			.unwrap()
			.contains("Vault key retired")
	);
}

#[tokio::test]
async fn concurrent_replicas_deduplicate_env_change_alerts() {
	use leptoskit_auth::Keys;
	use leptoskit_cloud::server::EnvironmentSnapshot;
	use leptoskit_cloud::server::bootstrap_operator;

	let db = leptoskit_db::testing::sqlite_migrated(leptoskit_cloud::MIGRATIONS).await;
	bootstrap_operator(&db, "admin@example.test")
		.await
		.expect("admin");
	let vault = Keys::single("k1", [7; 32]);

	// Establish initial baseline.
	let _baseline = support::app_with(db.clone(), |config| {
		config.vault = vault.clone();
		config.environment_variables =
			EnvironmentSnapshot::from_iter([("LEPTOSKIT_CLOUD_MAIL_FROM", "v1@example.test")]);
	})
	.await;

	// Two replicas start concurrently with the exact same env update.
	let updated =
		EnvironmentSnapshot::from_iter([("LEPTOSKIT_CLOUD_MAIL_FROM", "v2@example.test")]);
	let (replica_a, replica_b) = tokio::join!(
		support::app_with(db.clone(), |config| {
			config.vault = vault.clone();
			config.environment_variables = updated.clone();
		}),
		support::app_with(db.clone(), |config| {
			config.vault = vault.clone();
			config.environment_variables = updated.clone();
		})
	);

	let total_alerts = replica_a.mailbox.messages().len() + replica_b.mailbox.messages().len();
	assert_eq!(
		total_alerts, 1,
		"concurrent replicas must deduplicate to a single alert per admin"
	);
}

#[tokio::test]
async fn auths_routes_keep_the_clouds_rules_for_organisations() {
	organizations::auths_routes_keep_the_clouds_rules_for_organisations(&support::app().await)
		.await;
}

#[tokio::test]
async fn auths_member_changes_follow_the_clouds_rules() {
	organizations::auths_member_changes_follow_the_clouds_rules(&support::app().await).await;
}

#[tokio::test]
async fn a_sign_in_policy_holds_for_the_clouds_operations() {
	organizations::a_sign_in_policy_holds_for_the_clouds_operations(&support::app().await).await;
}

#[tokio::test]
async fn operator_pricing_survives_restart_and_preserves_personal_exceptions() {
	use serde_json::Value;
	use serde_json::json;
	use support::As;
	use support::shipping;

	let db = sqlite().await;
	let configure = |config: &mut leptoskit_cloud::server::ControlConfig| {
		config.catalogue = Some(grants::catalogue());
	};
	let app = support::app_with(db.clone(), configure).await;
	let ops = shipping::operator(&app).await;
	let who = As::Session(&ops);
	let org = app.personal(who).await;
	let query = json!({"organization": org});
	let initial = app
		.call("organization_limits", query.clone(), who)
		.await
		.expect(200)
		.json();

	assert_eq!(initial["effective"]["projects"], 1);
	let limits = |overrides: Value| {
		app.call(
			"set_organization_limits",
			json!({
				"id":initial["id"], "previous":{}, "overrides":overrides
			}),
			who,
		)
	};
	limits(json!({"max_replicas":{"set":0}}))
		.await
		.refused(400, "invalid_limits");
	limits(json!({"projects":"unlimited","organizations":{"set":1}}))
		.await
		.expect(200);
	app.call(
		"create_organization",
		json!({"slug":"second","name":"Second"}),
		who,
	)
	.await
	.refused(403, "quota_exceeded");
	app.project(who, &org, "first").await;
	app.project(who, &org, "second").await;
	let saved = app
		.call("operator_catalogue", json!({}), who)
		.await
		.expect(200)
		.json();
	assert!(saved["revision"].is_null());
	let mut catalogue: Value =
		serde_json::from_str(saved["json"].as_str().expect("JSON")).expect("catalogue");
	let save = |catalogue: &Value| {
		app.call(
			"set_price_catalogue",
			json!({"revision":null,"json":catalogue.to_string()}),
			who,
		)
	};
	catalogue["starting_plan"] = json!("missing");
	save(&catalogue).await.refused(400, "invalid_catalogue");
	catalogue["starting_plan"] = json!("sandbox");
	catalogue["plans"][0]["id"] = json!("sandbox");
	catalogue["plans"][0]["limits"]["custom_domains"] = json!(4);
	catalogue["plans"][0]["limits"]["projects"] = json!(0);
	catalogue["plans"][1]["monthly"] = json!(3456);
	catalogue["meters"]["build_minutes_linux"]["minor"] = json!(17);
	let changed = save(&catalogue).await.expect(200).json();
	assert!(changed["revision"].is_string());
	save(&catalogue).await.refused(409, "stale_revision");
	let effective = app
		.call("organization_limits", query.clone(), who)
		.await
		.expect(200)
		.json();
	assert_eq!(effective["plan"], "sandbox");
	assert_eq!(effective["effective"]["custom_domains"], 4);
	assert!(effective["effective"]["projects"].is_null());
	app.call("grant_plan", json!({"organization":org,"plan":"team"}), who)
		.await
		.expect(200);
	let mut retired = catalogue.clone();
	retired["plans"].as_array_mut().expect("plans").remove(2);
	app.call(
		"set_price_catalogue",
		json!({"revision":changed["revision"],"json":retired.to_string()}),
		who,
	)
	.await
	.refused(409, "plan_in_use");
	app.call("revoke_plan_grant", query.clone(), who)
		.await
		.expect(200);
	let plan = app
		.call("subscription", query.clone(), who)
		.await
		.expect(200)
		.json();
	assert_eq!(plan["plan"], "sandbox");
	let other = app.sign_in("other@example.test").await;
	let other = As::Session(&other);
	let other_org = app.personal(other).await;
	app.call(
		"create_project",
		json!({"organization":other_org,"slug":"blocked","name":"Blocked"}),
		other,
	)
	.await
	.refused(403, "quota_exceeded");
	let offered = app.call("plans", json!({}), other).await.expect(200).json();
	assert_eq!(offered["plans"][1]["monthly"], 3456);
	assert!(
		offered["prices"]
			.as_array()
			.expect("prices")
			.iter()
			.any(|price| price["meter"] == "build_minutes_linux" && price["minor"] == 17)
	);

	let restarted = support::app_with(db, configure).await;
	let ops = restarted.sign_in("ops@example.com").await;
	let who = As::Session(&ops);
	let view = restarted
		.call("organization_limits", query.clone(), who)
		.await
		.expect(200)
		.json();
	assert_eq!(view, effective);
	restarted
		.call(
			"set_price_catalogue",
			json!({"revision":changed["revision"],"json":null}),
			who,
		)
		.await
		.expect(200);
	let reset = restarted
		.call("organization_limits", query, who)
		.await
		.expect(200)
		.json();
	assert_eq!(reset["plan"], "hobby");

	assert!(reset["effective"]["projects"].is_null());
	assert_eq!(
		leptoskit_cloud::tables::AuditEvent::query()
			.filter(|row| row.action.eq("pricing.catalogue"))
			.count(&restarted.system())
			.await
			.expect("audit"),
		2
	);
}

#[tokio::test]
async fn changing_one_organisations_scale_limits_affects_environment_updates() {
	use serde_json::json;
	use support::As;
	let app = support::app_with(sqlite().await, |config| {
		config.catalogue = Some(
			leptoskit_cloud::server::catalogue_from_json(
				r#"{
			"currency":"usd", "starting_plan":"sandbox", "plans":[
				{"id":"sandbox","name":"Sandbox","monthly":0,
				 "limits":{"max_size":"xs","max_replicas":1,"require_sleep":true}}
			]
		}"#,
			)
			.expect("sandbox"),
		);
	})
	.await;
	let ops = support::shipping::operator(&app).await;
	let ana = app.sign_in("ana@example.com").await;
	let user = As::Session(&ana);
	let org = app.personal(user).await;
	app.project(user, &org, "notes").await;
	let limits = app
		.call(
			"organization_limits",
			json!({"organization":org}),
			As::Session(&ops),
		)
		.await
		.expect(200)
		.json();
	let update = || {
		app.call(
			"update_environment",
			json!({
				"organization":org,"project":"notes","environment":"production","revision":0,
				"scale":{"app":{"size":"s","min":1,"max":2,"sleep":"never"},"services":{}}
			}),
			user,
		)
	};

	update().await.refused(403, "quota_exceeded");
	app.call(
		"set_organization_limits",
		json!({
			"id":limits["id"], "previous":{},
			"overrides":{"max_size":{"set":"s"},"max_replicas":{"set":2},"require_sleep":false}
		}),
		As::Session(&ops),
	)
	.await
	.expect(200);
	update().await.expect(200);
}

#[tokio::test]
async fn discovery_emits_etag_cache_control_and_304() {
	let app = support::app().await;
	let url = format!("{}{}", app.origin, leptoskit_cloud::server::DISCOVERY_PATH);
	let client = reqwest::Client::new();

	let first = client.get(&url).send().await.expect("discovery request");
	assert_eq!(first.status(), 200);
	let etag = first
		.headers()
		.get("etag")
		.expect("ETag header")
		.to_str()
		.expect("ASCII ETag")
		.to_owned();
	assert_eq!(
		first
			.headers()
			.get("cache-control")
			.expect("Cache-Control header")
			.to_str()
			.expect("ASCII Cache-Control"),
		"public, max-age=300"
	);
	let body = first.bytes().await.expect("discovery body");
	let expected_digest = support::shipping::digest_of(&body);
	let expected_hex = expected_digest
		.strip_prefix("sha256:")
		.expect("sha256 prefix");
	assert_eq!(etag, format!("\"{expected_hex}\""));

	let cached = client
		.get(&url)
		.header("if-none-match", &etag)
		.send()
		.await
		.expect("conditional discovery request");
	assert_eq!(cached.status(), 304);
	assert_eq!(
		cached
			.headers()
			.get("etag")
			.expect("304 ETag")
			.to_str()
			.expect("ASCII"),
		etag
	);
	assert_eq!(
		cached
			.headers()
			.get("cache-control")
			.expect("304 Cache-Control")
			.to_str()
			.expect("ASCII"),
		"public, max-age=300"
	);
	assert!(cached.bytes().await.expect("304 body").is_empty());

	let weak = client
		.get(&url)
		.header("if-none-match", format!("W/{etag}"))
		.send()
		.await
		.expect("weak conditional discovery request");
	assert_eq!(weak.status(), 304);

	let stale = client
		.get(&url)
		.header("if-none-match", "\"00000000\"")
		.send()
		.await
		.expect("mismatched conditional discovery request");
	assert_eq!(stale.status(), 200);
	assert_eq!(stale.bytes().await.expect("refreshed body"), body);
}

#[tokio::test]
async fn collection_requires_confirmation_for_each_new_stream() {
	use serde_json::json;
	use support::As;

	let app = support::app().await;
	let owner = app.sign_in("owner@example.com").await;
	let who = As::Session(&owner);
	let org = app.personal(who).await;
	let created = app.project(who, &org, "notes").await;
	let read = || {
		app.call(
			"project",
			json!({"organization": org, "project": "notes"}),
			who,
		)
	};
	let save = |revision: i64, change: serde_json::Value, confirm: Option<&str>| {
		app.call(
			"set_project_collection",
			json!({
				"organization": org, "project": "notes", "revision": revision,
				"project_id": created["project"]["id"],
				"change": change, "confirm": confirm,
			}),
			who,
		)
	};
	assert_eq!(
		read().await.expect(200).json()["collection"],
		json!({
			"analytics": false, "crashes": false, "pending": true, "retention_days": 90, "revision": 0,
		})
	);

	save(0, json!({"analytics": true}), None)
		.await
		.refused(400, "confirmation_mismatch");
	save(0, json!({"retention_days": 0}), None)
		.await
		.refused(400, "invalid_retention");
	let only_days = save(0, json!({"retention_days": 7}), None).await;
	assert_eq!(only_days.expect(200).json()["pending"], true);
	let crash = save(1, json!({"crashes": true}), Some("notes")).await;
	assert_eq!(
		crash.expect(200).json(),
		json!({
			"analytics": false, "crashes": true, "pending": false, "retention_days": 7, "revision": 2,
		})
	);
	save(2, json!({"analytics": true}), Some("other"))
		.await
		.refused(400, "confirmation_mismatch");
	save(2, json!({"crashes": false}), None).await.expect(200);
	save(2, json!({"crashes": true}), Some("notes"))
		.await
		.refused(409, "stale_revision");
	save(3, json!({"retention_days": 30}), None)
		.await
		.expect(200);
	assert_eq!(
		read().await.expect(200).json()["collection"],
		json!({
			"analytics": false, "crashes": false, "pending": false, "retention_days": 30, "revision": 4,
		})
	);
}

#[tokio::test]
async fn collection_confirmation_cannot_follow_a_reused_project_slug() {
	use serde_json::json;
	use support::As;

	let app = support::app().await;
	let owner = app.sign_in("owner@example.com").await;
	let who = As::Session(&owner);
	let org = app.personal(who).await;
	let original = app.project(who, &org, "notes").await;
	let read = || {
		app.call(
			"project",
			json!({"organization": org, "project": "notes"}),
			who,
		)
	};
	let before = read().await.expect(200).json();
	app.call(
		"create_organization",
		json!({"slug": "studio", "name": "Studio"}),
		who,
	)
	.await
	.expect(200);
	app.call(
		"transfer_project",
		json!({"organization": org, "project": "notes", "to": "studio", "confirm": "notes"}),
		who,
	)
	.await
	.expect(200);

	let replacement = app.project(who, &org, "notes").await;
	assert_ne!(original["project"]["id"], replacement["project"]["id"]);
	assert_eq!(before["collection"]["revision"], 0);
	assert_eq!(
		read().await.expect(200).json()["collection"],
		before["collection"]
	);

	let save = |body| app.call("set_project_collection", body, who);
	let mut request = json!({
		"organization": org, "project": "notes", "revision": 0, "confirm": "notes",
		"change": {"analytics": true, "crashes": true},
	});
	// A client without the required ID must fetch the project again.
	save(request.clone()).await.expect(400);
	request["project_id"] = original["project"]["id"].clone();
	save(request.clone()).await.refused(409, "stale_revision");
	let mut retention = request.clone();
	retention["change"] = json!({"retention_days": 1});
	save(retention).await.refused(409, "stale_revision");
	assert_eq!(
		read().await.expect(200).json()["collection"],
		before["collection"]
	);

	request["project_id"] = replacement["project"]["id"].clone();
	request["confirm"] = json!(null);
	save(request.clone())
		.await
		.refused(400, "confirmation_mismatch");
	request["confirm"] = json!("notes");
	assert_eq!(save(request).await.expect(200).json()["analytics"], true);
}

/// Let the policy change while the collector waits on a real request body.
/// The change itself must be able to finish before we deliver the event.
#[cfg(feature = "managed-analytics")]
async fn during_capture(routes: &leptoskit_axum::axum::Router, change: impl Future<Output = ()>) {
	use leptoskit_axum::axum::body::Body;
	use leptoskit_axum::axum::http::Request;
	use leptoskit_axum::tower::ServiceExt as _;
	use tokio::sync::oneshot;

	let (reading, started) = oneshot::channel();
	let (resume, paused) = oneshot::channel();
	let body = Body::from_stream(futures::stream::once(async move {
		reading.send(()).unwrap();
		paused.await.unwrap();
		Ok::<_, std::convert::Infallible>(r#"{"batch":[{"event":"late","distinct_id":"visitor"}]}"#)
	}));
	let request = Request::post("/_leptoskit/services/analytics/api/capture")
		.header("content-type", "application/json")
		.body(body)
		.unwrap();
	let capture = tokio::spawn(routes.clone().oneshot(request));
	started.await.unwrap();
	tokio::time::timeout(std::time::Duration::from_secs(20), change)
		.await
		.expect("an untrusted body cannot hold the policy lock");
	resume.send(()).unwrap();
	assert_eq!(capture.await.unwrap().unwrap().status(), 403);
}

#[cfg(feature = "managed-analytics")]
#[tokio::test]
async fn collection_changes_reach_the_live_managed_collector() {
	use leptoskit_analytics::service;
	use leptoskit_rpc::server::Anonymous;
	use serde_json::json;
	use support::As;

	let app = support::app().await;
	let owner = app.sign_in("owner@example.com").await;
	let who = As::Session(&owner);
	let org = app.personal(who).await;
	let project = app.project(who, &org, "notes").await;
	let id = leptoskit_db::Id::parse(project["project"]["id"].as_str().unwrap()).unwrap();
	let events = leptoskit_db::testing::sqlite_migrated(service::MIGRATIONS).await;
	let (routes, _live) = leptoskit_cloud::server::projects::analytics_routes(
		app.system(),
		id,
		events.clone(),
		None,
		service::IngestConfig::default(),
		Anonymous,
	);

	let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
	let address = listener.local_addr().unwrap();
	let serving = routes.clone();
	tokio::spawn(async move {
		leptoskit_axum::axum::serve(listener, serving)
			.await
			.unwrap();
	});
	let post = |path: &str| {
		reqwest::Client::new().post(format!(
			"http://{address}/_leptoskit/services/analytics/{path}"
		))
	};
	let capture =
		|| post("api/capture").json(&json!({"batch": [{"event":"opened","distinct_id":"guest"}]}));
	let crash = || {
		post("v1/crashes").json(&json!({"reports": [{
			"id":"11111111-1111-1111-1111-111111111111", "session":"22222222-2222-2222-2222-222222222222",
			"ago":0, "kind":"panic", "error":"panic", "frames":[], "version":"1.0", "platform":"web", "times":1
		}]}))
	};
	assert_eq!(crash().send().await.unwrap().status(), 403);
	assert_eq!(capture().send().await.unwrap().status(), 403);
	let save = |revision: i64, analytics: bool, crashes: bool| {
		app.call(
			"set_project_collection",
			json!({"organization":org, "project":"notes", "revision":revision, "confirm":"notes",
			"project_id":project["project"]["id"],
			"change":{"analytics":analytics, "crashes":crashes}}),
			who,
		)
	};
	save(0, false, true).await.expect(200);
	let stored = crash()
		.send()
		.await
		.unwrap()
		.json::<serde_json::Value>()
		.await
		.unwrap();
	assert_eq!(stored["stored"], 1, "{stored}");
	assert_eq!(capture().send().await.unwrap().status(), 403);
	assert_eq!(service::managed::usage(&events).await.unwrap(), 0);
	save(1, true, false).await.expect(200);
	assert_eq!(crash().send().await.unwrap().status(), 403);
	assert_eq!(capture().send().await.unwrap().status(), 200);
	assert_eq!(service::managed::usage(&events).await.unwrap(), 1);
	during_capture(&routes, async {
		save(2, false, false).await.expect(200);
	})
	.await;
	assert_eq!(capture().send().await.unwrap().status(), 403);
	save(3, true, true).await.expect(200);
	during_capture(&routes, async {
		save(4, false, false).await.expect(200);
		save(5, true, true).await.expect(200);
	})
	.await;
	assert_eq!(service::managed::usage(&events).await.unwrap(), 1);
	app.call(
		"create_organization",
		json!({"slug": "studio", "name": "Studio"}),
		who,
	)
	.await
	.expect(200);
	during_capture(&routes, async {
		app.call(
			"transfer_project",
			json!({"organization": org, "project": "notes", "to": "studio", "confirm": "notes"}),
			who,
		)
		.await
		.expect(200);
		assert_eq!(capture().send().await.unwrap().status(), 403);
		assert_eq!(crash().send().await.unwrap().status(), 403);
		app.call(
			"set_project_collection",
			json!({"organization":"studio", "project":"notes", "revision":7, "confirm":"notes",
				"project_id":project["project"]["id"], "change":{"analytics":true}}),
			who,
		)
		.await
		.expect(200);
	})
	.await;
	assert_eq!(service::managed::usage(&events).await.unwrap(), 1);
	assert_eq!(capture().send().await.unwrap().status(), 200);
	assert_eq!(service::managed::usage(&events).await.unwrap(), 2);
}

#[tokio::test]
async fn collection_migration_leaves_existing_projects_off() {
	use leptoskit_cloud::MIGRATIONS;
	use leptoskit_cloud::tables::Project;

	let before = MIGRATIONS
		.iter()
		.position(|migration| migration.name.ends_with("_collection"))
		.unwrap();
	let db = leptoskit_db::testing::sqlite_migrated(&MIGRATIONS[..before]).await;
	let system = db.system("collection migration fixture");
	system.run_script(
		"INSERT INTO auth_organizations (id, slug, name, created_at, updated_at)
		 VALUES (zeroblob(16), 'team', 'Team', '2026-01-01T00:00:00.000Z', '2026-01-01T00:00:00.000Z');
		 INSERT INTO projects (id, organization_id, slug, name, region, detected_targets, detected_variables, created_at)
		 VALUES (zeroblob(16), zeroblob(16), 'notes', 'Notes', 'eu-central', '[]', '[]', '2026-01-01T00:00:00.000Z');"
	).await.unwrap();
	db.migrate(MIGRATIONS).await.unwrap();
	let project = Project::query().one(&system).await.unwrap();

	assert!(!project.collection_pending);
	assert!(!project.collect_analytics);
	assert!(!project.collect_crashes);
	assert_eq!(project.analytics_retention_days, 90);
}
