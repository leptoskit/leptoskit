//! The core of `control.rs` on a private, throwaway Postgres: started from
//! local binaries, no credentials, no network. Postgres aborts a
//! transaction on a unique violation, so the races (personal organisations
//! made at once) and the conflicts (taken slugs, stale revisions) take
//! different paths than on SQLite.
//!
//! Without Postgres binaries the tests are skipped, unless
//! `LEPTOSKIT_REQUIRE_POSTGRES` is set, as the database crate's own tests
//! are.

#![cfg(not(target_arch = "wasm32"))]

mod support;

#[path = "support/postgres.rs"]
mod postgres;

use support::App;
use support::access;
use support::leaving;
use support::merging;
use support::organizations;
use support::pictures;
use support::scenarios;
use support::transfers;

/// A control plane over a fresh, migrated database on its own Postgres,
/// which stops when the returned guard drops, or `None` when there is no
/// Postgres to run on.
async fn app() -> Option<(postgres::Postgres, App)> {
	configured(|_| {}).await
}

async fn configured(
	configure: impl FnOnce(&mut leptoskit_cloud::server::ControlConfig),
) -> Option<(postgres::Postgres, App)> {
	let server = postgres::Postgres::start()?;
	let url = server.database();
	let db = leptoskit_db::Db::connect(&url).await.expect("connect");
	db.migrate(leptoskit_cloud::POSTGRES_MIGRATIONS)
		.await
		.expect("the Postgres migrations apply");
	Some((server, support::app_with(db, configure).await))
}

#[tokio::test]
async fn a_personal_organization_is_made_once() {
	if let Some((_postgres, app)) = app().await {
		scenarios::a_personal_organization_is_made_once(&app).await;
	}
}

#[tokio::test]
async fn pictures_are_set_replaced_and_served() {
	if let Some((_postgres, app)) = app().await {
		pictures::pictures_are_set_replaced_and_served(&app).await;
	}
}

#[tokio::test]
async fn every_refused_picture_says_why() {
	if let Some((_postgres, app)) = app().await {
		pictures::every_refused_picture_says_why(&app).await;
	}
}

#[tokio::test]
async fn pictures_go_with_what_they_belong_to() {
	if let Some((_postgres, app)) = app().await {
		pictures::pictures_go_with_what_they_belong_to(&app).await;
	}
}

#[tokio::test]
async fn a_persons_picture_leaves_with_them() {
	if let Some((_postgres, app)) = app().await {
		pictures::a_persons_picture_leaves_with_them(&app).await;
	}
}

#[tokio::test]
async fn a_deploy_offers_a_logo_only_where_there_is_none() {
	if let Some((_postgres, app)) = app().await {
		pictures::a_deploy_offers_a_logo_only_where_there_is_none(&app).await;
	}
}

#[tokio::test]
async fn deleting_an_account_takes_its_own_organization_and_leaves_others() {
	if let Some((_postgres, app)) = app().await {
		leaving::deleting_an_account_takes_its_own_organization_and_leaves_others(&app).await;
	}
}

#[tokio::test]
async fn an_account_that_must_hand_things_over_first_says_what() {
	if let Some((_postgres, app)) = app().await {
		leaving::an_account_that_must_hand_things_over_first_says_what(&app).await;
	}
}

#[tokio::test]
async fn tokens_are_shown_once_and_stop_when_revoked() {
	if let Some((_postgres, app)) = app().await {
		scenarios::tokens_are_shown_once_and_stop_when_revoked(&app).await;
	}
}

#[tokio::test]
async fn tokens_are_never_stronger_than_their_maker() {
	if let Some((_postgres, app)) = app().await {
		scenarios::tokens_are_never_stronger_than_their_maker(&app).await;
	}
}

#[tokio::test]
async fn invitations_work_once_for_their_address() {
	if let Some((_postgres, app)) = app().await {
		scenarios::invitations_work_once_for_their_address(&app).await;
	}
}

#[tokio::test]
async fn an_organization_keeps_an_owner() {
	if let Some((_postgres, app)) = app().await {
		scenarios::an_organization_keeps_an_owner(&app).await;
	}
}

#[tokio::test]
async fn tenants_are_isolated() {
	if let Some((_postgres, app)) = app().await {
		scenarios::tenants_are_isolated(&app).await;
	}
}

#[tokio::test]
async fn projects_and_environments() {
	if let Some((_postgres, app)) = app().await {
		scenarios::projects_and_environments(&app).await;
	}
}

#[tokio::test]
async fn the_cli_signs_in_with_the_device_flow() {
	if let Some((_postgres, app)) = app().await {
		scenarios::the_cli_signs_in_with_the_device_flow(&app).await;
	}
}

#[tokio::test]
async fn a_contributor_works_on_the_projects_they_are_given() {
	if let Some((_postgres, app)) = app().await {
		access::a_contributor_works_on_the_projects_they_are_given(&app).await;
	}
}

#[tokio::test]
async fn a_projects_admin_says_who_works_on_it() {
	if let Some((_postgres, app)) = app().await {
		access::a_projects_admin_says_who_works_on_it(&app).await;
	}
}

#[tokio::test]
async fn an_invitation_brings_its_projects() {
	if let Some((_postgres, app)) = app().await {
		access::an_invitation_brings_its_projects(&app).await;
	}
}

#[tokio::test]
async fn a_transferred_project_keeps_running() {
	if let Some((_postgres, app)) = app().await {
		transfers::a_transferred_project_keeps_running(&app).await;
	}
}

#[tokio::test]
async fn only_who_runs_both_ends_transfers_a_project() {
	if let Some((_postgres, app)) = app().await {
		transfers::only_who_runs_both_ends_transfers_a_project(&app).await;
	}
}

#[tokio::test]
async fn a_transfer_waits_for_what_is_under_way() {
	if let Some((_postgres, app)) = app().await {
		transfers::a_transfer_waits_for_what_is_under_way(&app).await;
	}
}

#[tokio::test]
async fn a_token_reaches_the_projects_its_maker_does() {
	if let Some((_postgres, app)) = app().await {
		access::a_token_reaches_the_projects_its_maker_does(&app).await;
	}
}

#[tokio::test]
async fn merging_an_account_moves_its_roles_on_projects() {
	if let Some((_postgres, app)) = app().await {
		merging::merging_an_account_moves_its_roles_on_projects(&app).await;
	}
}

#[tokio::test]
async fn tokens_never_grant_membership() {
	if let Some((_postgres, app)) = app().await {
		scenarios::tokens_never_grant_membership(&app).await;
	}
}

#[tokio::test]
async fn an_invitation_needs_its_inviters_authority() {
	if let Some((_postgres, app)) = app().await {
		scenarios::an_invitation_needs_its_inviters_authority(&app).await;
	}
}

#[tokio::test]
async fn replacing_an_invitation_needs_authority_over_it() {
	if let Some((_postgres, app)) = app().await {
		scenarios::replacing_an_invitation_needs_authority_over_it(&app).await;
	}
}

#[tokio::test]
async fn an_organisation_mails_an_address_a_few_times_an_hour() {
	if let Some((_postgres, app)) = app().await {
		scenarios::an_organisation_mails_an_address_a_few_times_an_hour(&app).await;
	}
}

#[tokio::test]
async fn personal_organizations_cannot_be_squatted() {
	if let Some((_postgres, app)) = app().await {
		scenarios::personal_organizations_cannot_be_squatted(&app).await;
	}
}

#[tokio::test]
async fn token_secrets_are_never_stored() {
	if let Some((_postgres, app)) = app().await {
		scenarios::token_secrets_are_never_stored(&app).await;
	}
}

#[tokio::test]
async fn the_last_owner_stays_under_concurrent_changes() {
	if let Some((_postgres, app)) = app().await {
		scenarios::the_last_owner_stays_under_concurrent_changes(&app).await;
	}
}

#[tokio::test]
async fn caps_hold_under_concurrent_creates() {
	if let Some((_postgres, app)) = configured(scenarios::capped).await {
		scenarios::caps_hold_under_concurrent_creates(&app).await;
	}
}

#[tokio::test]
async fn a_members_tokens_follow_their_role() {
	if let Some((_postgres, app)) = app().await {
		scenarios::a_members_tokens_follow_their_role(&app).await;
	}
}

#[tokio::test]
async fn an_owner_renames_an_organisation() {
	if let Some((_postgres, app)) = app().await {
		scenarios::an_owner_renames_an_organisation(&app).await;
	}
}

/// The shipping scenarios on Postgres: its serializable transactions
/// refuse the claim races and the in-flight races differently.
mod shipping {
	use super::app;
	use super::support::shipping;

	#[tokio::test]
	async fn a_deployment_goes_live() {
		if let Some((_postgres, app)) = app().await {
			shipping::a_deployment_goes_live(&app).await;
		}
	}

	#[tokio::test]
	async fn a_rollback_refuses_a_database_the_live_release_changed() {
		if let Some((_postgres, app)) = app().await {
			shipping::a_rollback_refuses_a_database_the_live_release_changed(&app).await;
		}
	}

	#[tokio::test]
	async fn a_failed_release_puts_the_live_one_back() {
		if let Some((_postgres, app)) = app().await {
			shipping::a_failed_release_puts_the_live_one_back(&app).await;
		}
	}

	#[tokio::test]
	async fn the_cluster_reports_what_it_runs() {
		if let Some((_postgres, app)) = app().await {
			shipping::the_cluster_reports_what_it_runs(&app).await;
		}
	}

	#[tokio::test]
	async fn a_printed_secret_is_hidden_from_the_runtime_logs() {
		if let Some((_postgres, app)) = app().await {
			shipping::a_printed_secret_is_hidden_from_the_runtime_logs(&app).await;
		}
	}

	#[tokio::test]
	async fn a_report_from_another_cluster_opens_no_secret() {
		if let Some((_postgres, app)) = app().await {
			shipping::a_report_from_another_cluster_opens_no_secret(&app).await;
		}
	}

	#[tokio::test]
	async fn a_clean_heartbeat_skips_the_vault_while_diagnostics_redact() {
		if let Some((_postgres, app)) = app().await {
			shipping::a_clean_heartbeat_skips_the_vault_while_diagnostics_redact(&app).await;
		}
	}

	#[tokio::test]
	async fn cluster_environments_batches_and_paginates_without_removing() {
		if let Some((_postgres, app)) = app().await {
			shipping::cluster_environments_batches_and_paginates_without_removing(&app).await;
		}
	}

	#[tokio::test]
	async fn a_lapsed_build_is_retried_then_abandoned() {
		if let Some((_postgres, app)) = app().await {
			shipping::a_lapsed_build_is_retried_then_abandoned(&app).await;
		}
	}

	#[tokio::test]
	async fn a_build_is_named_by_ids_whatever_its_slug_becomes() {
		if let Some((_postgres, app)) = app().await {
			shipping::a_build_is_named_by_ids_whatever_its_slug_becomes(&app).await;
		}
	}

	#[tokio::test]
	async fn a_rename_waits_for_deployments_and_keeps_hostnames() {
		if let Some((_postgres, app)) = app().await {
			shipping::a_rename_waits_for_deployments_and_keeps_hostnames(&app).await;
		}
	}

	#[tokio::test]
	async fn a_lapsed_release_waits_for_reconciliation() {
		if let Some((_postgres, app)) = app().await {
			shipping::a_lapsed_release_waits_for_reconciliation(&app).await;
		}
	}

	#[tokio::test]
	async fn cancelling_stops_a_deployment() {
		if let Some((_postgres, app)) = app().await {
			shipping::cancelling_stops_a_deployment(&app).await;
		}
	}

	#[tokio::test]
	async fn uploads_are_verified_per_organization() {
		if let Some((_postgres, app)) = app().await {
			shipping::uploads_are_verified_per_organization(&app).await;
		}
	}

	#[tokio::test]
	async fn deploying_needs_a_cluster() {
		if let Some((_postgres, app)) = app().await {
			shipping::deploying_needs_a_cluster(&app).await;
		}
	}

	#[tokio::test]
	async fn workers_pair_once_and_can_be_revoked() {
		if let Some((_postgres, app)) = app().await {
			shipping::workers_pair_once_and_can_be_revoked(&app).await;
		}
	}

	#[tokio::test]
	async fn a_notifications_code_pairs_one_worker_per_shard() {
		if let Some((_postgres, app)) = app().await {
			shipping::a_notifications_code_pairs_one_worker_per_shard(&app).await;
		}
	}

	#[tokio::test]
	async fn deleting_an_environment_tears_it_down() {
		if let Some((_postgres, app)) = app().await {
			shipping::deleting_an_environment_tears_it_down(&app).await;
		}
	}

	#[tokio::test]
	async fn build_logs_are_ordered_paged_and_expire() {
		if let Some((_postgres, app)) = app().await {
			shipping::build_logs_are_ordered_paged_and_expire(&app).await;
		}
	}

	#[tokio::test]
	async fn a_build_that_forgets_migrations_fails() {
		if let Some((_postgres, app)) = app().await {
			shipping::a_build_that_forgets_migrations_fails(&app).await;
		}
	}

	#[tokio::test]
	async fn an_oversized_build_report_is_held_to_its_bounds() {
		if let Some((_postgres, app)) = app().await {
			shipping::an_oversized_build_report_is_held_to_its_bounds(&app).await;
		}
	}

	#[tokio::test]
	async fn races_have_one_winner() {
		if let Some((_postgres, app)) = app().await {
			shipping::races_have_one_winner(&app).await;
		}
	}
}

/// What Control 2's security review found (`support/review.rs`), on
/// Postgres.
mod review {
	use super::app;
	use super::postgres;
	use super::support;
	use super::support::review;

	#[tokio::test]
	async fn an_upload_keeps_the_size_it_was_begun_with() {
		if let Some((_postgres, app)) = app().await {
			review::an_upload_keeps_the_size_it_was_begun_with(&app).await;
		}
	}

	#[tokio::test]
	async fn a_full_queue_never_hides_a_job_a_worker_may_take() {
		if let Some((_postgres, app)) = app().await {
			review::a_full_queue_never_hides_a_job_a_worker_may_take(&app).await;
		}
	}

	#[tokio::test]
	async fn a_build_attempt_has_a_deadline() {
		if let Some((_postgres, app)) = app().await {
			review::a_build_attempt_has_a_deadline(&app).await;
		}
	}

	#[tokio::test]
	async fn an_expired_lease_holds_nothing() {
		if let Some((_postgres, app)) = app().await {
			review::an_expired_lease_holds_nothing(&app).await;
		}
	}

	#[tokio::test]
	async fn a_build_cannot_name_another_repository() {
		if let Some((_postgres, app)) = app().await {
			review::a_build_cannot_name_another_repository(&app).await;
		}
	}

	#[tokio::test]
	async fn rollback_waits_for_a_certain_schema() {
		if let Some((_postgres, app)) = app().await {
			review::rollback_waits_for_a_certain_schema(&app).await;
		}
	}

	#[tokio::test]
	async fn the_largest_status_report_reads_back() {
		if let Some((_postgres, app)) = app().await {
			review::the_largest_status_report_reads_back(&app).await;
		}
	}

	#[tokio::test]
	async fn a_failed_teardown_stays_actionable() {
		if let Some((_postgres, app)) = app().await {
			review::a_failed_teardown_stays_actionable(&app).await;
		}
	}

	#[tokio::test]
	async fn a_swept_archive_never_takes_its_replacement() {
		if let Some((_postgres, app)) = app().await {
			review::a_swept_archive_never_takes_its_replacement(&app).await;
		}
	}

	#[tokio::test]
	async fn logs_hide_split_secrets_and_control_characters() {
		if let Some((_postgres, app)) = app().await {
			review::logs_hide_split_secrets_and_control_characters(&app).await;
		}
	}

	#[tokio::test]
	async fn a_release_is_reported_after_its_lease() {
		if let Some((_postgres, app)) = app().await {
			review::a_release_is_reported_after_its_lease(&app).await;
		}
	}

	#[tokio::test]
	async fn a_removal_that_then_works_is_done() {
		if let Some((_postgres, app)) = app().await {
			review::a_removal_that_then_works_is_done(&app).await;
		}
	}

	#[tokio::test]
	async fn a_builds_steps_are_bounded() {
		if let Some((_postgres, app)) = app().await {
			review::a_builds_steps_are_bounded(&app).await;
		}
	}

	#[tokio::test]
	async fn build_logs_are_capped() {
		let Some(server) = postgres::Postgres::start() else {
			return;
		};
		let db = leptoskit_db::Db::connect(&server.database())
			.await
			.expect("connect");
		db.migrate(leptoskit_cloud::POSTGRES_MIGRATIONS)
			.await
			.expect("the Postgres migrations apply");
		let app = support::app_with(db, |config| review::settings(&mut config.shipping)).await;
		review::build_logs_are_capped(&app).await;
	}
}

/// Variables and the secrets vault (`support/config.rs`), on Postgres.
mod config {
	use super::app;
	use super::support::config;
	use super::support::previews;

	#[tokio::test]
	async fn a_pipeline_makes_and_removes_a_preview() {
		if let Some((_postgres, app)) = app().await {
			previews::a_pipeline_makes_and_removes_a_preview(&app).await;
		}
	}

	#[tokio::test]
	async fn previews_keep_away_from_other_environments() {
		if let Some((_postgres, app)) = app().await {
			previews::previews_keep_away_from_other_environments(&app).await;
		}
	}

	#[tokio::test]
	async fn variables_and_secrets_reach_the_release() {
		if let Some((_postgres, app)) = app().await {
			config::variables_and_secrets_reach_the_release(&app).await;
		}
	}

	#[tokio::test]
	async fn names_and_values_are_checked() {
		if let Some((_postgres, app)) = app().await {
			config::names_and_values_are_checked(&app).await;
		}
	}

	#[tokio::test]
	async fn configuration_is_the_tenants_alone() {
		if let Some((_postgres, app)) = app().await {
			config::configuration_is_the_tenants_alone(&app).await;
		}
	}

	#[tokio::test]
	async fn a_release_always_finds_its_secrets() {
		if let Some((_postgres, app)) = app().await {
			config::a_release_always_finds_its_secrets(&app).await;
		}
	}

	#[tokio::test]
	async fn a_failed_release_keeps_no_secret_value() {
		if let Some((_postgres, app)) = app().await {
			config::a_failed_release_keeps_no_secret_value(&app).await;
		}
	}

	#[tokio::test]
	async fn a_copied_secret_opens_nowhere_else() {
		if let Some((_postgres, app)) = app().await {
			config::a_copied_secret_opens_nowhere_else(&app).await;
		}
	}

	#[tokio::test]
	async fn first_secrets_race_to_one_key() {
		if let Some((_postgres, app)) = app().await {
			config::first_secrets_race_to_one_key(&app).await;
		}
	}

	#[tokio::test]
	async fn configuration_has_a_size() {
		if let Some((_postgres, app)) = app().await {
			config::configuration_has_a_size(&app).await;
		}
	}

	#[tokio::test]
	async fn a_removed_secret_never_comes_back() {
		if let Some((_postgres, app)) = app().await {
			config::a_removed_secret_never_comes_back(&app).await;
		}
	}

	#[tokio::test]
	async fn a_wake_refuses_a_secret_unset_while_suspended() {
		if let Some((_postgres, app)) = app().await {
			config::a_wake_refuses_a_secret_unset_while_suspended(&app).await;
		}
	}
}

/// Custom domains (`support/domains.rs`), on Postgres.
mod domains {
	use super::app;
	use super::support::domains;

	#[tokio::test]
	async fn a_verified_domain_reaches_the_release() {
		if let Some((_postgres, app)) = app().await {
			domains::a_verified_domain_reaches_the_release(&app).await;
		}
	}

	#[tokio::test]
	async fn domains_are_checked_and_the_tenants_alone() {
		if let Some((_postgres, app)) = app().await {
			domains::domains_are_checked_and_the_tenants_alone(&app).await;
		}
	}

	#[tokio::test]
	async fn a_hostname_is_one_environments() {
		if let Some((_postgres, app)) = app().await {
			domains::a_hostname_is_one_environments(&app).await;
		}
	}

	#[tokio::test]
	async fn verifying_races_to_one_holder() {
		if let Some((_postgres, app)) = app().await {
			domains::verifying_races_to_one_holder(&app).await;
		}
	}

	#[tokio::test]
	async fn a_detached_domain_is_held_until_it_stops_serving() {
		if let Some((_postgres, app)) = app().await {
			domains::a_detached_domain_is_held_until_it_stops_serving(&app).await;
		}
	}

	#[tokio::test]
	async fn a_hostname_is_held_while_the_cluster_may_route_it() {
		if let Some((_postgres, app)) = app().await {
			domains::a_hostname_is_held_while_the_cluster_may_route_it(&app).await;
		}
	}

	#[tokio::test]
	async fn a_resume_release_leaves_out_a_domain_detached_while_suspended() {
		if let Some((_postgres, app)) = app().await {
			domains::a_resume_release_leaves_out_a_domain_detached_while_suspended(&app).await;
		}
	}
}

/// Managed analytics (`support/analytics.rs`), on Postgres.
mod analytics {
	use super::app;
	use super::support::analytics;

	#[tokio::test]
	async fn an_app_with_analytics_is_served_by_the_collector() {
		if let Some((_postgres, app)) = app().await {
			analytics::an_app_with_analytics_is_served_by_the_collector(&app).await;
		}
	}

	#[tokio::test]
	async fn a_collector_is_told_what_it_may_collect_and_where() {
		if let Some((_postgres, app)) = app().await {
			analytics::a_collector_is_told_what_it_may_collect_and_where(&app).await;
		}
	}

	#[tokio::test]
	async fn an_analytics_tenant_outlives_the_releases_that_use_it() {
		if let Some((_postgres, app)) = app().await {
			analytics::an_analytics_tenant_outlives_the_releases_that_use_it(&app).await;
		}
	}

	#[tokio::test]
	async fn a_rolled_back_or_rescaled_release_keeps_its_analytics() {
		if let Some((_postgres, app)) = app().await {
			analytics::a_rolled_back_or_rescaled_release_keeps_its_analytics(&app).await;
		}
	}

	#[tokio::test]
	async fn a_collector_serves_only_its_own_cluster() {
		if let Some((_postgres, app)) = app().await {
			analytics::a_collector_serves_only_its_own_cluster(&app).await;
		}
	}

	#[tokio::test]
	async fn revoking_a_worker_gives_its_analytics_tenants_new_values() {
		if let Some((_postgres, app)) = app().await {
			analytics::revoking_a_worker_gives_its_analytics_tenants_new_values(&app).await;
		}
	}

	#[tokio::test]
	async fn a_copied_analytics_value_opens_nowhere_else() {
		if let Some((_postgres, app)) = app().await {
			analytics::a_copied_analytics_value_opens_nowhere_else(&app).await;
		}
	}

	#[tokio::test]
	async fn analytics_move_with_their_project() {
		if let Some((_postgres, app)) = app().await {
			analytics::analytics_move_with_their_project(&app).await;
		}
	}

	#[tokio::test]
	async fn a_deleted_project_names_its_analytics_databases() {
		if let Some((_postgres, app)) = app().await {
			analytics::a_deleted_project_names_its_analytics_databases(&app).await;
		}
	}

	#[tokio::test]
	async fn counted_analytics_are_never_billed() {
		let Some(server) = super::postgres::Postgres::start() else {
			return;
		};
		let db = leptoskit_db::Db::connect(&server.database())
			.await
			.expect("connect");
		db.migrate(leptoskit_cloud::POSTGRES_MIGRATIONS)
			.await
			.expect("the Postgres migrations apply");
		let app = super::support::app_with(db, |config| {
			config.catalogue = Some(super::support::billing::catalogue());
		})
		.await;
		analytics::counted_analytics_are_never_billed(&app).await;
	}
}

/// Hosted notifications (`support/notifications.rs`), on Postgres.
mod notifications {
	use super::app;
	use super::support::notifications;

	#[tokio::test]
	async fn an_app_with_notifications_is_served_by_the_hub() {
		if let Some((_postgres, app)) = app().await {
			notifications::an_app_with_notifications_is_served_by_the_hub(&app).await;
		}
	}

	#[tokio::test]
	async fn a_tenant_lives_with_its_releases_and_its_environment() {
		if let Some((_postgres, app)) = app().await {
			notifications::a_tenant_lives_with_its_releases_and_its_environment(&app).await;
		}
	}

	#[tokio::test]
	async fn revoking_a_worker_gives_its_tenants_new_values() {
		if let Some((_postgres, app)) = app().await {
			notifications::revoking_a_worker_gives_its_tenants_new_values(&app).await;
		}
	}

	#[tokio::test]
	async fn a_tenants_web_push_key_is_made_once() {
		if let Some((_postgres, app)) = app().await {
			notifications::a_tenants_web_push_key_is_made_once(&app).await;
		}
	}

	#[tokio::test]
	async fn a_tenants_own_web_push_key_is_the_only_one() {
		if let Some((_postgres, app)) = app().await {
			notifications::a_tenants_own_web_push_key_is_the_only_one(&app).await;
		}
	}

	#[tokio::test]
	async fn an_organizations_apple_key_pushes_to_its_own_apps_only() {
		if let Some((_postgres, app)) = app().await {
			notifications::an_organizations_apple_key_pushes_to_its_own_apps_only(&app).await;
		}
	}

	#[tokio::test]
	async fn an_app_with_an_apple_key_or_team_of_its_own_gets_no_other() {
		if let Some((_postgres, app)) = app().await {
			notifications::an_app_with_an_apple_key_or_team_of_its_own_gets_no_other(&app).await;
		}
	}

	#[tokio::test]
	async fn a_hub_serves_only_its_own_cluster() {
		if let Some((_postgres, app)) = app().await {
			notifications::a_hub_serves_only_its_own_cluster(&app).await;
		}
	}

	#[tokio::test]
	async fn a_free_plan_stops_pushing_at_its_allowance() {
		let Some(server) = super::postgres::Postgres::start() else {
			return;
		};
		let db = leptoskit_db::Db::connect(&server.database())
			.await
			.expect("connect");
		db.migrate(leptoskit_cloud::POSTGRES_MIGRATIONS)
			.await
			.expect("the Postgres migrations apply");
		let app = super::support::app_with(db, |config| {
			config.catalogue = Some(notifications::catalogue());
		})
		.await;
		notifications::a_free_plan_stops_pushing_at_its_allowance(&app).await;
	}

	#[tokio::test]
	async fn an_unpaid_grant_stops_pushing_at_its_allowance() {
		let Some(server) = super::postgres::Postgres::start() else {
			return;
		};
		let db = leptoskit_db::Db::connect(&server.database())
			.await
			.expect("connect");
		db.migrate(leptoskit_cloud::POSTGRES_MIGRATIONS)
			.await
			.expect("the Postgres migrations apply");
		let app = super::support::app_with(db, |config| {
			config.catalogue = Some(notifications::catalogue());
		})
		.await;
		notifications::an_unpaid_grant_stops_pushing_at_its_allowance(&app).await;
	}

	#[tokio::test]
	async fn a_plan_that_includes_no_pushes_stops_them_from_the_start_of_the_month() {
		let Some(server) = super::postgres::Postgres::start() else {
			return;
		};
		let db = leptoskit_db::Db::connect(&server.database())
			.await
			.expect("connect");
		db.migrate(leptoskit_cloud::POSTGRES_MIGRATIONS)
			.await
			.expect("the Postgres migrations apply");
		let app = super::support::app_with(db, |config| {
			config.catalogue = Some(notifications::catalogue_with_no_pushes_in_pro());
		})
		.await;
		notifications::a_plan_that_includes_no_pushes_stops_them_from_the_start_of_the_month(&app)
			.await;
	}

	#[tokio::test]
	async fn a_plan_the_catalogue_dropped_stops_pushes() {
		let Some(server) = super::postgres::Postgres::start() else {
			return;
		};
		let db = leptoskit_db::Db::connect(&server.database())
			.await
			.expect("connect");
		db.migrate(leptoskit_cloud::POSTGRES_MIGRATIONS)
			.await
			.expect("the Postgres migrations apply");
		let app = super::support::app_with(db, |config| {
			config.catalogue = Some(notifications::catalogue_with_hobby_alone());
		})
		.await;
		notifications::a_plan_the_catalogue_dropped_stops_pushes(&app).await;
	}
}

/// Managed Postgres databases (`support/databases.rs`), on Postgres.
mod databases {
	use super::app;
	use super::support::databases;

	#[tokio::test]
	async fn a_postgres_app_gets_a_database() {
		if let Some((_postgres, app)) = app().await {
			databases::a_postgres_app_gets_a_database(&app).await;
		}
	}

	#[tokio::test]
	async fn a_database_password_opens_nowhere_else() {
		if let Some((_postgres, app)) = app().await {
			databases::a_database_password_opens_nowhere_else(&app).await;
		}
	}

	#[tokio::test]
	async fn a_rollback_finds_its_database_where_it_is_now() {
		if let Some((_postgres, app)) = app().await {
			databases::a_rollback_finds_its_database_where_it_is_now(&app).await;
		}
	}

	#[tokio::test]
	async fn a_deleted_environment_takes_its_database() {
		if let Some((_postgres, app)) = app().await {
			databases::a_deleted_environment_takes_its_database(&app).await;
		}
	}

	#[tokio::test]
	async fn a_clusters_postgres_is_checked() {
		if let Some((_postgres, app)) = app().await {
			databases::a_clusters_postgres_is_checked(&app).await;
		}
	}

	#[tokio::test]
	async fn a_failed_release_does_not_print_the_password() {
		if let Some((_postgres, app)) = app().await {
			databases::a_failed_release_does_not_print_the_password(&app).await;
		}
	}

	#[tokio::test]
	async fn a_shared_database_routes_through_the_pooler_and_carries_its_quota() {
		if let Some((_postgres, app)) = app().await {
			databases::a_shared_database_routes_through_the_pooler_and_carries_its_quota(&app)
				.await;
		}
	}

	#[tokio::test]
	async fn a_shared_database_carries_the_extensions_its_app_needs() {
		if let Some((_postgres, app)) = app().await {
			databases::a_shared_database_carries_the_extensions_its_app_needs(&app).await;
		}
	}

	#[tokio::test]
	async fn a_dedicated_database_is_planned_leased_and_removed_with_its_namespace() {
		if let Some((_postgres, app)) = app().await {
			databases::a_dedicated_database_is_planned_leased_and_removed_with_its_namespace(&app)
				.await;
		}
	}

	#[tokio::test]
	async fn a_database_tier_change_is_refused_and_leaves_nothing_behind() {
		if let Some((_postgres, app)) = app().await {
			databases::a_database_tier_change_is_refused_and_leaves_nothing_behind(&app).await;
		}
	}
}

/// Backups and restores (`support/backups.rs`), on Postgres.
mod backups {
	use super::app;
	use super::support::backups;

	#[tokio::test]
	async fn a_backup_is_taken_and_listed() {
		if let Some((_postgres, app)) = app().await {
			backups::a_backup_is_taken_and_listed(&app).await;
		}
	}

	#[tokio::test]
	async fn a_backup_is_restored() {
		if let Some((_postgres, app)) = app().await {
			backups::a_backup_is_restored(&app).await;
		}
	}

	#[tokio::test]
	async fn a_quiet_worker_fails_a_backup_and_leaves_a_restore_unknown() {
		if let Some((_postgres, app)) = app().await {
			backups::a_quiet_worker_fails_a_backup_and_leaves_a_restore_unknown(&app).await;
		}
	}

	#[tokio::test]
	async fn a_deleted_environment_takes_its_backups() {
		if let Some((_postgres, app)) = app().await {
			backups::a_deleted_environment_takes_its_backups(&app).await;
		}
	}
}

/// Usage, the spend cap and plans' limits (`support/billing.rs`), on
/// Postgres, with the tests' price catalogue.
mod billing {
	use super::postgres;
	use super::support;
	use super::support::App;
	use super::support::billing;

	async fn app() -> Option<(postgres::Postgres, App)> {
		let server = postgres::Postgres::start()?;
		let db = leptoskit_db::Db::connect(&server.database())
			.await
			.expect("connect");
		db.migrate(leptoskit_cloud::POSTGRES_MIGRATIONS)
			.await
			.expect("the Postgres migrations apply");
		let app =
			support::app_with(db, |config| config.catalogue = Some(billing::catalogue())).await;
		Some((server, app))
	}

	#[tokio::test]
	async fn an_estimate_prices_a_table() {
		if let Some((_postgres, app)) = app().await {
			billing::an_estimate_prices_a_table(&app).await;
		}
	}

	#[tokio::test]
	async fn usage_is_counted_priced_and_capped() {
		if let Some((_postgres, app)) = app().await {
			billing::usage_is_counted_priced_and_capped(&app).await;
		}
	}

	#[tokio::test]
	async fn a_zero_byte_sweep_keeps_the_meter_moving() {
		if let Some((_postgres, app)) = app().await {
			billing::a_zero_byte_sweep_keeps_the_meter_moving(&app).await;
		}
	}

	#[tokio::test]
	async fn a_plans_limits_are_counted() {
		if let Some((_postgres, app)) = app().await {
			billing::a_plans_limits_are_counted(&app).await;
		}
	}

	#[tokio::test]
	async fn a_build_whose_lease_ran_out_is_counted() {
		if let Some((_postgres, app)) = app().await {
			billing::a_build_whose_lease_ran_out_is_counted(&app).await;
		}
	}

	#[tokio::test]
	async fn all_resources_are_metered_across_reports_and_sweeps() {
		let Some(server) = postgres::Postgres::start() else {
			return;
		};
		let db = leptoskit_db::Db::connect(&server.database())
			.await
			.expect("connect");
		db.migrate(leptoskit_cloud::POSTGRES_MIGRATIONS)
			.await
			.expect("the Postgres migrations apply");
		let app = support::app_with(db, |config| {
			config.catalogue = Some(billing::full_catalogue());
		})
		.await;
		billing::all_resources_are_metered_across_reports_and_sweeps(&app).await;
	}

	#[tokio::test]
	async fn spend_cap_automatically_sleeps_and_resumes_environments() {
		if let Some((_postgres, app)) = app().await {
			billing::spend_cap_automatically_sleeps_and_resumes_environments(&app).await;
		}
	}

	#[tokio::test]
	async fn a_failed_resume_retries_only_when_eligible() {
		if let Some((_postgres, app)) = app().await {
			billing::a_failed_resume_retries_only_when_eligible(&app).await;
		}
	}

	#[tokio::test]
	async fn a_cap_raised_while_metered_billing_was_on_stops_when_metering_is_off() {
		let Some(server) = postgres::Postgres::start() else {
			return;
		};
		let till = support::subscriptions::Till::default();
		let db = leptoskit_db::Db::connect(&server.database())
			.await
			.expect("connect");
		db.migrate(leptoskit_cloud::POSTGRES_MIGRATIONS)
			.await
			.expect("the Postgres migrations apply");
		let app =
			support::app_with(db, support::subscriptions::taking_metered_payment(&till)).await;
		billing::a_cap_raised_while_metered_billing_was_on_stops_when_metering_is_off(&app, &till)
			.await;
	}

	/// A scale edit can't wake an environment the spend cap put to sleep; the
	/// sweep's resume does, once the cap no longer holds.
	#[tokio::test]
	async fn a_scale_edit_cannot_wake_a_spend_cap_suspended_environment() {
		if let Some((_postgres, app)) = app().await {
			billing::a_scale_edit_cannot_wake_a_spend_cap_suspended_environment(&app).await;
		}
	}
}

/// Subscriptions and the provider's events (`support/subscriptions.rs`), on
/// Postgres.
mod limits {
	use super::postgres;
	use super::support;
	use super::support::limits;
	use super::support::subscriptions::Till;

	async fn db() -> Option<(postgres::Postgres, leptoskit_db::Db)> {
		let server = postgres::Postgres::start()?;
		let db = leptoskit_db::Db::connect(&server.database())
			.await
			.expect("connect");
		db.migrate(leptoskit_cloud::POSTGRES_MIGRATIONS)
			.await
			.expect("the Postgres migrations apply");
		Some((server, db))
	}

	#[tokio::test]
	async fn a_caller_who_asks_too_often_waits() {
		if let Some((_postgres, db)) = db().await {
			let app = support::app_with(db, limits::slow).await;
			limits::a_caller_who_asks_too_often_waits(&app).await;
		}
	}

	#[tokio::test]
	async fn payment_pages_are_handed_out_slowly() {
		if let Some((_postgres, db)) = db().await {
			let till = Till::default();
			let app = support::app_with(db, limits::two_pages(&till)).await;
			limits::payment_pages_are_handed_out_slowly(&app, &till).await;
		}
	}
}

mod subscriptions {
	use super::postgres;
	use super::support;
	use super::support::subscriptions;

	#[tokio::test]
	async fn a_plan_follows_the_providers_subscription() {
		let Some(server) = postgres::Postgres::start() else {
			return;
		};
		let db = leptoskit_db::Db::connect(&server.database())
			.await
			.expect("connect");
		db.migrate(leptoskit_cloud::POSTGRES_MIGRATIONS)
			.await
			.expect("the Postgres migrations apply");
		let till = subscriptions::Till::default();
		let app = support::app_with(db, subscriptions::taking_payment(&till)).await;
		subscriptions::a_plan_follows_the_providers_subscription(&app, &till).await;
	}

	#[tokio::test]
	async fn a_missed_event_is_caught_up_with() {
		let Some(server) = postgres::Postgres::start() else {
			return;
		};
		let db = leptoskit_db::Db::connect(&server.database())
			.await
			.expect("connect");
		db.migrate(leptoskit_cloud::POSTGRES_MIGRATIONS)
			.await
			.expect("the Postgres migrations apply");
		let till = subscriptions::Till::default();
		let app = support::app_with(db, subscriptions::taking_payment(&till)).await;
		subscriptions::a_missed_event_is_caught_up_with(&app, &till).await;
	}

	#[tokio::test]
	async fn an_own_cap_is_held_to_the_plan_the_organisation_moves_to() {
		let Some(server) = postgres::Postgres::start() else {
			return;
		};
		let db = leptoskit_db::Db::connect(&server.database())
			.await
			.expect("connect");
		db.migrate(leptoskit_cloud::POSTGRES_MIGRATIONS)
			.await
			.expect("the Postgres migrations apply");
		let till = subscriptions::Till::default();
		let app = support::app_with(db, subscriptions::taking_payment_for_two_plans(&till)).await;
		subscriptions::an_own_cap_is_held_to_the_plan_the_organisation_moves_to(&app, &till).await;
	}

	#[tokio::test]
	async fn metered_usage_exports_to_provider_and_allows_raising_spend_cap() {
		let Some(server) = postgres::Postgres::start() else {
			return;
		};
		let db = leptoskit_db::Db::connect(&server.database())
			.await
			.expect("connect");
		db.migrate(leptoskit_cloud::POSTGRES_MIGRATIONS)
			.await
			.expect("the Postgres migrations apply");
		let till = subscriptions::Till::default();
		let app = support::app_with(db, subscriptions::taking_metered_payment(&till)).await;
		subscriptions::metered_usage_exports_to_provider_and_allows_raising_spend_cap(&app, &till)
			.await;
	}

	#[tokio::test]
	async fn plan_downgrade_suspends_oversized_environments_and_upgrade_resumes() {
		let Some(server) = postgres::Postgres::start() else {
			return;
		};
		let db = leptoskit_db::Db::connect(&server.database())
			.await
			.expect("connect");
		db.migrate(leptoskit_cloud::POSTGRES_MIGRATIONS)
			.await
			.expect("the Postgres migrations apply");
		let till = subscriptions::Till::default();
		let app =
			support::app_with(db, subscriptions::taking_payment_with_scale_limits(&till)).await;
		subscriptions::plan_downgrade_suspends_oversized_environments_and_upgrade_resumes(
			&app, &till,
		)
		.await;
	}

	#[tokio::test]
	async fn solana_autonomous_agent_lifecycle_and_dual_provider_rules() {
		let Some(server) = postgres::Postgres::start() else {
			return;
		};
		let db = leptoskit_db::Db::connect(&server.database())
			.await
			.expect("connect");
		db.migrate(leptoskit_cloud::POSTGRES_MIGRATIONS)
			.await
			.expect("the Postgres migrations apply");
		let till = subscriptions::Till::default();
		let solana = subscriptions::SolanaTestCluster::new();
		let app = support::app_with(
			db,
			subscriptions::taking_dual_stripe_and_solana_payments(&till, &solana),
		)
		.await;
		subscriptions::solana_autonomous_agent_lifecycle_and_dual_provider_rules(
			&app, &till, &solana,
		)
		.await;
	}

	#[tokio::test]
	async fn solana_collector_and_metered_overages_with_spend_cap_enforcement() {
		let Some(server) = postgres::Postgres::start() else {
			return;
		};
		let db = leptoskit_db::Db::connect(&server.database())
			.await
			.expect("connect");
		db.migrate(leptoskit_cloud::POSTGRES_MIGRATIONS)
			.await
			.expect("the Postgres migrations apply");
		let solana = subscriptions::SolanaTestCluster::new();
		let app = support::app_with(
			db,
			subscriptions::taking_solana_payments_with_overages(&solana),
		)
		.await;
		subscriptions::solana_collector_and_metered_overages_with_spend_cap_enforcement(
			&app, &solana,
		)
		.await;
	}

	#[tokio::test]
	async fn a_collection_records_to_its_organisation_after_the_slug_changes_hands() {
		let Some(server) = postgres::Postgres::start() else {
			return;
		};
		let db = leptoskit_db::Db::connect(&server.database())
			.await
			.expect("connect");
		db.migrate(leptoskit_cloud::POSTGRES_MIGRATIONS)
			.await
			.expect("the Postgres migrations apply");
		let solana = subscriptions::SolanaTestCluster::new();
		let app = support::app_with(
			db,
			subscriptions::taking_solana_payments_with_overages(&solana),
		)
		.await;
		subscriptions::a_collection_records_to_its_organisation_after_the_slug_changes_hands(
			&app, &solana,
		)
		.await;
	}
}

/// Publishing on Postgres.
mod publishing {
	use super::app;
	use super::support::publishing;

	#[tokio::test]
	async fn a_publish_carries_its_stores_credentials() {
		if let Some((_postgres, app)) = app().await {
			publishing::a_publish_carries_its_stores_credentials(&app).await;
		}
	}

	#[tokio::test]
	async fn a_publish_is_never_run_twice() {
		if let Some((_postgres, app)) = app().await {
			publishing::a_publish_is_never_run_twice(&app).await;
		}
	}
}

/// Invite-only launch mode (`support/invites.rs`), on Postgres.
mod invites {
	use super::postgres;
	use super::support;
	use super::support::App;
	use super::support::invites;

	async fn app() -> Option<(postgres::Postgres, App)> {
		let server = postgres::Postgres::start()?;
		let db = leptoskit_db::Db::connect(&server.database())
			.await
			.expect("connect");
		db.migrate(leptoskit_cloud::POSTGRES_MIGRATIONS)
			.await
			.expect("the Postgres migrations apply");
		let app = support::app_with(db, |config| config.invite_only = true).await;
		Some((server, app))
	}

	#[tokio::test]
	async fn invite_only_gates_uninvited_accounts_and_admits_operators() {
		if let Some((_postgres, app)) = app().await {
			invites::invite_only_gates_uninvited_accounts_and_admits_operators(&app).await;
		}
	}

	#[tokio::test]
	async fn single_use_and_cohort_invites_with_secret_hygiene() {
		if let Some((_postgres, app)) = app().await {
			invites::single_use_and_cohort_invites_with_secret_hygiene(&app).await;
		}
	}

	#[tokio::test]
	async fn email_restricted_expired_and_revoked_invites() {
		if let Some((_postgres, app)) = app().await {
			invites::email_restricted_expired_and_revoked_invites(&app).await;
		}
	}

	#[tokio::test]
	async fn org_invitation_auto_admits_in_invite_only_mode() {
		if let Some((_postgres, app)) = app().await {
			invites::org_invitation_auto_admits_in_invite_only_mode(&app).await;
		}
	}
}

/// Concurrent cluster claiming, batched status reporting, idle hibernation, and
/// sharded hosted notifications on Postgres.
mod scaling {
	use super::app;
	use super::postgres;
	use super::support;

	#[tokio::test]
	async fn cluster_worker_claims_concurrent_jobs_and_serializes_same_environment() {
		if let Some((_postgres, app)) = app().await {
			support::shipping::cluster_worker_claims_concurrent_jobs_and_serializes_same_environment(
				&app,
			)
			.await;
		}
	}

	#[tokio::test]
	async fn report_status_batch_persists_multiple_environments_redacts_secrets_and_skips_unknown()
	{
		if let Some((_postgres, app)) = app().await {
			support::shipping::report_status_batch_persists_multiple_environments_redacts_secrets_and_skips_unknown(
				&app,
			)
			.await;
		}
	}

	#[tokio::test]
	async fn idle_hibernation_hibernates_old_sleeping_environments_and_wakes_cleanly() {
		let Some(server) = postgres::Postgres::start() else {
			return;
		};
		let db = leptoskit_db::Db::connect(&server.database())
			.await
			.expect("connect");
		db.migrate(leptoskit_cloud::POSTGRES_MIGRATIONS)
			.await
			.expect("the Postgres migrations apply");
		let app = support::app_with(db, |config| {
			config.catalogue = Some(support::billing::catalogue());
			config.shipping.hibernation_after_days = Some(14);
		})
		.await;
		support::billing::idle_hibernation_hibernates_old_sleeping_environments_and_wakes_cleanly(
			&app,
		)
		.await;
	}

	#[tokio::test]
	async fn deleting_while_a_resume_release_is_queued_keeps_the_queue_moving() {
		let Some(server) = postgres::Postgres::start() else {
			return;
		};
		let db = leptoskit_db::Db::connect(&server.database())
			.await
			.expect("connect");
		db.migrate(leptoskit_cloud::POSTGRES_MIGRATIONS)
			.await
			.expect("the Postgres migrations apply");
		let app = support::app_with(db, |config| {
			config.catalogue = Some(support::billing::catalogue());
			config.shipping.hibernation_after_days = Some(14);
		})
		.await;
		support::shipping::deleting_while_a_resume_release_is_queued_keeps_the_queue_moving(&app)
			.await;
	}

	#[tokio::test]
	async fn sharded_notification_tenants_partitions_cluster_without_overlap() {
		if let Some((_postgres, app)) = app().await {
			support::notifications::sharded_notification_tenants_partitions_cluster_without_overlap(
				&app,
			)
			.await;
		}
	}

	#[tokio::test]
	async fn multi_cluster_ingress_domain_routes_hostnames_and_custom_domain_targets() {
		if let Some((_postgres, app)) = app().await {
			support::shipping::multi_cluster_ingress_domain_routes_hostnames_and_custom_domain_targets(
				&app,
			)
			.await;
		}
	}

	#[tokio::test]
	async fn sharded_postgres_assigns_persists_propagates_and_guards_shard_removal() {
		if let Some((_postgres, app)) = app().await {
			support::shipping::sharded_postgres_assigns_persists_propagates_and_guards_shard_removal(
				&app,
			)
			.await;
		}
	}
}

/// Cross-replica control-plane coordination on real PostgreSQL 16:
/// `LISTEN/NOTIFY` worker `claim` wakeups and distributed database-backed rate
/// limiting with sweeper cleanup.
mod coordination {
	use std::time::Duration;
	use std::time::Instant;
	use std::time::SystemTime;
	use std::time::UNIX_EPOCH;

	use leptoskit_cloud::server::ControlConfig;
	use leptoskit_cloud::server::Rate;
	use leptoskit_cloud::tables::NewRateLimitWindow;
	use leptoskit_cloud::tables::RateLimitWindow;
	use serde_json::json;

	use super::postgres;
	use super::support;
	use super::support::As;
	use super::support::shipping::Shop;

	#[tokio::test]
	async fn postgres_listen_notify_wakes_worker_claim_across_replicas() {
		let Some(server) = postgres::Postgres::start() else {
			return;
		};
		let url = server.database();
		let db_a = leptoskit_db::Db::connect(&url).await.expect("connect a");
		db_a.migrate(leptoskit_cloud::POSTGRES_MIGRATIONS)
			.await
			.expect("the Postgres migrations apply");
		let db_b = leptoskit_db::Db::connect(&url).await.expect("connect b");

		let replica_a = support::app_on(db_a).await;
		let replica_b = support::app_on(db_b).await;

		let shop = Shop::open(&replica_b).await;
		let digest = shop.upload(b"cross-replica build archive").await;
		let worker_key = shop.build.key.clone();

		// Park a worker long-polling `claim(wait_seconds = 10)` on replica A.
		let origin_a = replica_a.origin.clone();
		let claim_task = tokio::spawn(async move {
			let response = reqwest::Client::new()
				.post(format!("{origin_a}/rpc/claim"))
				.header("authorization", format!("Bearer {worker_key}"))
				.json(&json!({ "wait_seconds": 10 }))
				.send()
				.await
				.expect("claim request");
			let status = response.status().as_u16();
			let text = response.text().await.expect("claim body");
			let finished_at = Instant::now();
			(status, text, finished_at)
		});

		// Wait 100ms so replica A's claim is parked inside `tokio::select!`.
		tokio::time::sleep(Duration::from_millis(100)).await;

		// Enqueue a deployment job through replica B.
		let enqueued_at = Instant::now();
		shop.deploy("production", &digest, json!({}))
			.await
			.expect(200);

		let (status, text, finished_at) = tokio::time::timeout(Duration::from_secs(5), claim_task)
			.await
			.expect("claim completed within timeout")
			.expect("claim task succeeded");
		let latency = finished_at.saturating_duration_since(enqueued_at);
		assert_eq!(status, 200, "{text}");
		let assignment: serde_json::Value = serde_json::from_str(&text).expect("json assignment");
		assert!(
			!assignment.is_null(),
			"replica A claim should return Some(assignment), got null"
		);
		assert_eq!(assignment["input"]["kind"], "build_server", "{assignment}");
		eprintln!("cross-replica LISTEN/NOTIFY claim wakeup latency: {latency:?}");
		assert!(
			latency < Duration::from_millis(600),
			"expected LISTEN/NOTIFY wakeup well under 600ms (1s POLL fallback), took {latency:?}"
		);
	}

	#[tokio::test]
	async fn distributed_throttle_enforces_shared_limits_and_sweeps_expired_windows() {
		let Some(server) = postgres::Postgres::start() else {
			return;
		};
		let url = server.database();
		let db_a = leptoskit_db::Db::connect(&url).await.expect("connect a");
		db_a.migrate(leptoskit_cloud::POSTGRES_MIGRATIONS)
			.await
			.expect("the Postgres migrations apply");
		let db_b = leptoskit_db::Db::connect(&url).await.expect("connect b");

		// Avoid straddling a wall-clock minute boundary mid-test so all 6
		// calls land deterministically inside the same `Rate::a_minute(4)`
		// fixed window.
		let sec_in_minute = SystemTime::now()
			.duration_since(UNIX_EPOCH)
			.unwrap_or_default()
			.as_secs()
			% 60;

		if sec_in_minute >= 56 {
			tokio::time::sleep(Duration::from_secs(61 - sec_in_minute)).await;
		}

		let configure = |config: &mut ControlConfig| {
			config.distributed_throttle = true;
			config.rate_limits.person = Rate::a_minute(4);
			config.rate_limits.anonymous = Rate::a_minute(4);
		};
		let replica_a = support::app_with(db_a, configure).await;
		let replica_b = support::app_with(db_b, configure).await;

		let ana = replica_a.sign_in("ana@example.com").await;

		// 2 person requests on replica A + 2 on replica B => all 4 succeed.
		for _ in 0..2 {
			replica_a
				.call("whoami", json!({}), As::Session(&ana))
				.await
				.expect(200);
		}

		for _ in 0..2 {
			replica_b
				.call("whoami", json!({}), As::Session(&ana))
				.await
				.expect(200);
		}

		// 5th request on replica A and 6th on replica B both return 429
		// rate_limited.
		replica_a
			.call("whoami", json!({}), As::Session(&ana))
			.await
			.refused(429, "rate_limited");
		replica_b
			.call("whoami", json!({}), As::Session(&ana))
			.await
			.refused(429, "rate_limited");

		// Confirm replica A short-circuits locally after observing exhaustion.
		let system = replica_a.system();
		let hits_before = RateLimitWindow::query()
			.all(&system)
			.await
			.expect("rows")
			.into_iter()
			.find(|row| row.bucket_key.starts_with("person:"))
			.expect("person window row")
			.hits;
		replica_a
			.call("whoami", json!({}), As::Session(&ana))
			.await
			.refused(429, "rate_limited");
		let hits_after = RateLimitWindow::query()
			.all(&system)
			.await
			.expect("rows")
			.into_iter()
			.find(|row| row.bucket_key.starts_with("person:"))
			.expect("person window row")
			.hits;
		assert_eq!(
			hits_before, hits_after,
			"replica A should reject locally without extra DB load once exhausted"
		);

		// Anonymous requests share the 4/min budget across both replicas too.
		for _ in 0..2 {
			replica_a
				.call("whoami", json!({}), As::Nobody)
				.await
				.expect(401);
		}

		for _ in 0..2 {
			replica_b
				.call("whoami", json!({}), As::Nobody)
				.await
				.expect(401);
		}

		replica_a
			.call("whoami", json!({}), As::Nobody)
			.await
			.refused(429, "rate_limited");
		replica_b
			.call("whoami", json!({}), As::Nobody)
			.await
			.refused(429, "rate_limited");

		// Seed 3 expired windows and verify `sweep` prunes them while keeping
		// the active windows intact.
		let now_secs = i64::try_from(
			SystemTime::now()
				.duration_since(UNIX_EPOCH)
				.unwrap_or_default()
				.as_secs(),
		)
		.expect("unix secs");

		for idx in 0..3_i64 {
			NewRateLimitWindow {
				bucket_key: format!("person:expired-{idx}"),
				window_start_secs: now_secs - 120 - idx,
				expires_at_secs: now_secs - 10 - idx,
				hits: 4,
			}
			.insert(&system)
			.await
			.expect("insert expired row");
		}

		let swept = replica_a.control.sweep().await.expect("sweep");
		assert_eq!(swept.rate_limit_windows, 3, "{swept:?}");

		let remaining = RateLimitWindow::query().all(&system).await.expect("rows");
		assert!(
			remaining.len() >= 2,
			"active person and anonymous windows should remain"
		);
		assert!(
			remaining.iter().all(|row| row.expires_at_secs > now_secs),
			"no expired windows should remain: {remaining:?}"
		);

		let second_sweep = replica_a.control.sweep().await.expect("second sweep");
		assert_eq!(second_sweep.rate_limit_windows, 0, "{second_sweep:?}");
	}
}

/// Plan grants, invites that carry a plan, and the trial
/// (`support/grants.rs`), on Postgres.
mod grants {
	use super::postgres;
	use super::support;
	use super::support::grants;
	use super::support::subscriptions::SolanaTestCluster;
	use super::support::subscriptions::Till;

	async fn db() -> Option<(postgres::Postgres, leptoskit_db::Db)> {
		let server = postgres::Postgres::start()?;
		let db = leptoskit_db::Db::connect(&server.database())
			.await
			.expect("connect");
		db.migrate(leptoskit_cloud::POSTGRES_MIGRATIONS)
			.await
			.expect("the Postgres migrations apply");
		Some((server, db))
	}

	#[tokio::test]
	async fn the_plan_grants_migration_keeps_every_plan() {
		let Some(server) = postgres::Postgres::start() else {
			return;
		};
		let db = leptoskit_db::Db::connect(&server.database())
			.await
			.expect("connect");
		grants::the_migration_keeps_every_plan(&db, leptoskit_cloud::POSTGRES_MIGRATIONS).await;
	}

	#[tokio::test]
	async fn a_grant_outlasts_the_subscriptions_events() {
		if let Some((_postgres, db)) = db().await {
			let till = Till::default();
			let app = support::app_with(db, grants::granting(&till)).await;
			grants::a_grant_outlasts_the_subscriptions_events(&app, &till).await;
		}
	}

	#[tokio::test]
	async fn a_transfer_fits_the_plan_it_goes_to() {
		if let Some((_postgres, db)) = db().await {
			let till = Till::default();
			let app = support::app_with(db, grants::granting_with_scale_limits(&till)).await;
			super::transfers::a_transfer_fits_the_plan_it_goes_to(&app).await;
		}
	}

	#[tokio::test]
	async fn a_grant_that_ends_falls_back() {
		if let Some((_postgres, db)) = db().await {
			let till = Till::default();
			let app = support::app_with(db, grants::granting(&till)).await;
			grants::a_grant_that_ends_falls_back(&app, &till).await;
		}
	}

	#[tokio::test]
	async fn granted_usage_stops_at_what_the_plan_includes() {
		if let Some((_postgres, db)) = db().await {
			let till = Till::default();
			let app = support::app_with(db, grants::granting(&till)).await;
			grants::granted_usage_stops_at_what_the_plan_includes(&app, &till).await;
		}
	}

	#[tokio::test]
	async fn the_trial_is_given_once() {
		if let Some((_postgres, db)) = db().await {
			let till = Till::default();
			let app = support::app_with(db, grants::trialling(&till)).await;
			grants::the_trial_is_given_once(&app, &till).await;
		}
	}

	#[tokio::test]
	async fn an_invite_gives_its_plan_once_and_never_over_another() {
		if let Some((_postgres, db)) = db().await {
			let till = Till::default();
			let app = support::app_with(db, grants::trialling_by_invite(&till)).await;
			grants::an_invite_gives_its_plan_once_and_never_over_another(&app, &till).await;
		}
	}

	#[tokio::test]
	async fn a_removed_or_demoted_personal_owner_cannot_redeem_an_invite() {
		if let Some((_postgres, db)) = db().await {
			let till = Till::default();
			let app = support::app_with(db, grants::trialling_by_invite(&till)).await;
			grants::a_removed_or_demoted_personal_owner_cannot_redeem_an_invite(&app).await;
		}
	}

	#[tokio::test]
	async fn metered_overage_skips_unpaid_grants_agreement_plans_and_expired_grants() {
		if let Some((_postgres, db)) = db().await {
			let till = Till::default();
			let solana = SolanaTestCluster::new();
			let app =
				support::app_with(db, grants::metered_granting_and_solana(&till, &solana)).await;
			grants::metered_overage_skips_unpaid_grants_agreement_plans_and_expired_grants(
				&app, &till, &solana,
			)
			.await;
		}
	}

	#[tokio::test]
	async fn a_plan_invite_cannot_be_re_redeemed_after_expiry_or_revoke() {
		if let Some((_postgres, db)) = db().await {
			let till = Till::default();
			let app = support::app_with(db, grants::trialling_by_invite(&till)).await;
			grants::a_plan_invite_cannot_be_re_redeemed_after_expiry_or_revoke(&app).await;
		}
	}

	#[tokio::test]
	async fn redeeming_without_admission_or_plan_consumes_no_use() {
		if let Some((_postgres, db)) = db().await {
			let till = Till::default();
			let app = support::app_with(db, grants::granting(&till)).await;
			grants::redeeming_without_admission_or_plan_consumes_no_use(&app).await;
		}
	}

	#[tokio::test]
	async fn an_expired_unswept_grant_is_not_reported_live_and_settle_clears_it() {
		if let Some((_postgres, db)) = db().await {
			let till = Till::default();
			let app = support::app_with(db, grants::granting(&till)).await;
			grants::an_expired_unswept_grant_is_not_reported_live_and_settle_clears_it(&app, &till)
				.await;
		}
	}

	#[tokio::test]
	async fn a_grant_wakes_and_sleeps_an_oversized_environment() {
		if let Some((_postgres, db)) = db().await {
			let till = Till::default();
			let app = support::app_with(db, grants::granting_with_scale_limits(&till)).await;
			grants::a_grant_wakes_and_sleeps_an_oversized_environment(&app).await;
		}
	}

	#[tokio::test]
	async fn a_deploy_that_fits_starts_an_oversized_environment() {
		if let Some((_postgres, db)) = db().await {
			let till = Till::default();
			let app = support::app_with(db, grants::granting_with_scale_limits(&till)).await;
			grants::a_deploy_that_fits_starts_an_oversized_environment(&app).await;
		}
	}

	#[tokio::test]
	async fn each_process_is_brought_within_the_plan_in_turn() {
		if let Some((_postgres, db)) = db().await {
			let till = Till::default();
			let app = support::app_with(db, grants::granting_with_scale_limits(&till)).await;
			grants::each_process_is_brought_within_the_plan_in_turn(&app).await;
		}
	}

	#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
	async fn concurrent_grant_and_invite_mutations_retry_unique_races() {
		if let Some((_postgres, db)) = db().await {
			let till = Till::default();
			let app = support::app_with(db, grants::trialling_by_invite(&till)).await;
			grants::concurrent_grant_and_invite_mutations_retry_unique_races(&app).await;
		}
	}

	#[tokio::test]
	async fn an_ended_grant_decides_nothing_before_it_is_swept() {
		if let Some((_postgres, db)) = db().await {
			let till = Till::default();
			let app = support::app_with(db, grants::granting_with_scale_limits(&till)).await;
			grants::an_ended_grant_decides_nothing_before_it_is_swept(&app).await;
		}
	}

	#[tokio::test]
	async fn a_backlog_of_ended_grants_is_ended_in_one_sweep() {
		if let Some((_postgres, db)) = db().await {
			let till = Till::default();
			let app = support::app_with(db, grants::granting_a_row_a_batch(&till)).await;
			grants::a_backlog_of_ended_grants_is_ended_in_one_sweep(&app).await;
		}
	}

	#[tokio::test]
	async fn usage_on_a_trial_is_not_charged_once_a_subscription_starts() {
		if let Some((_postgres, db)) = db().await {
			let till = Till::default();
			let solana = SolanaTestCluster::new();
			let app = support::app_with(db, grants::metered_trial_and_solana(&till, &solana)).await;
			grants::usage_on_a_trial_is_not_charged_once_a_subscription_starts(
				&app, &till, &solana,
			)
			.await;
		}
	}

	#[tokio::test]
	async fn a_cap_raised_under_metered_stripe_comes_down_on_fixed_solana() {
		if let Some((_postgres, db)) = db().await {
			let till = Till::default();
			let solana = SolanaTestCluster::new();
			let app =
				support::app_with(db, grants::metered_stripe_and_fixed_solana(&till, &solana))
					.await;
			grants::a_cap_raised_under_metered_stripe_comes_down_on_fixed_solana(
				&app, &till, &solana,
			)
			.await;
		}
	}

	#[tokio::test]
	async fn a_paying_organization_never_counts_as_free() {
		if let Some((_postgres, db)) = db().await {
			let till = Till::default();
			let app = support::app_with(db, grants::granting(&till)).await;
			grants::a_paying_organization_never_counts_as_free(&app, &till).await;
		}
	}

	#[tokio::test]
	async fn replacing_an_ended_grant_records_its_expiry_once() {
		if let Some((_postgres, db)) = db().await {
			let till = Till::default();
			let app = support::app_with(db, grants::granting(&till)).await;
			grants::replacing_an_ended_grant_records_its_expiry_once(&app).await;
		}
	}

	#[tokio::test]
	async fn the_sweeper_puts_right_a_plan_an_earlier_release_wrote() {
		if let Some((_postgres, db)) = db().await {
			let till = Till::default();
			let solana = SolanaTestCluster::new();
			let app =
				support::app_with(db, grants::metered_granting_and_solana(&till, &solana)).await;
			grants::the_sweeper_puts_right_a_plan_an_earlier_release_wrote(&app, &till, &solana)
				.await;
		}
	}

	#[tokio::test]
	async fn the_months_a_grant_is_held_in_are_recorded() {
		if let Some((_postgres, db)) = db().await {
			let till = Till::default();
			let app = support::app_with(db, grants::granting(&till)).await;
			grants::the_months_a_grant_is_held_in_are_recorded(&app).await;
		}
	}

	#[tokio::test]
	async fn enforcement_decides_again_when_it_queues() {
		if let Some((_postgres, db)) = db().await {
			let till = Till::default();
			let app = support::app_with(db, grants::granting_with_scale_limits(&till)).await;
			grants::enforcement_decides_again_when_it_queues(&app).await;
		}
	}

	#[tokio::test]
	async fn a_control_plane_asks_about_every_subscription_before_it_exports() {
		if let Some((_postgres, db)) = db().await {
			let till = Till::default();
			let solana = SolanaTestCluster::new();
			let app =
				support::app_with(db, grants::metered_granting_and_solana(&till, &solana)).await;
			grants::a_control_plane_asks_about_every_subscription_before_it_exports(
				&app, &till, &solana,
			)
			.await;
		}
	}

	#[tokio::test]
	async fn the_usage_report_charges_only_what_is_paid() {
		if let Some((_postgres, db)) = db().await {
			let till = Till::default();
			let app = support::app_with(db, grants::granting(&till)).await;
			grants::the_usage_report_charges_only_what_is_paid(&app, &till).await;
		}
	}

	#[tokio::test]
	async fn a_grant_put_while_a_reservation_waits_makes_its_quote_stale() {
		if let Some((_postgres, db)) = db().await {
			let till = Till::default();
			let solana = SolanaTestCluster::new();
			let held = grants::HeldRpc::new(&solana);
			let app = support::app_with(
				db,
				grants::metered_granting_and_held_solana(&till, &solana, &held),
			)
			.await;
			grants::a_grant_put_while_a_reservation_waits_makes_its_quote_stale(
				&app, &solana, &held,
			)
			.await;
		}
	}

	#[tokio::test]
	async fn a_sweep_records_only_grants_made_by_the_time_it_read() {
		if let Some((_postgres, db)) = db().await {
			let till = Till::default();
			let app = support::app_with(db, grants::granting(&till)).await;
			grants::a_sweep_records_only_grants_made_by_the_time_it_read(&app).await;
		}
	}
}

/// The waitlist of an invite-only cloud (`support/waitlist.rs`), on
/// Postgres.
mod waitlist {
	use super::postgres;
	use super::support;
	use super::support::grants;
	use super::support::subscriptions::Till;
	use super::support::waitlist;

	async fn db() -> Option<(postgres::Postgres, leptoskit_db::Db)> {
		let server = postgres::Postgres::start()?;
		let db = leptoskit_db::Db::connect(&server.database())
			.await
			.expect("connect");
		db.migrate(leptoskit_cloud::POSTGRES_MIGRATIONS)
			.await
			.expect("the Postgres migrations apply");
		Some((server, db))
	}

	#[tokio::test]
	async fn the_waitlist_is_closed_unless_invite_only() {
		if let Some((_postgres, db)) = db().await {
			let app = support::app_on(db).await;
			waitlist::the_waitlist_is_closed_unless_invite_only(&app).await;
		}
	}

	#[tokio::test]
	async fn people_wait_until_an_operator_lets_them_in() {
		if let Some((_postgres, db)) = db().await {
			let till = Till::default();
			let app = support::app_with(db, grants::trialling_by_invite(&till)).await;
			waitlist::people_wait_until_an_operator_lets_them_in(&app).await;
		}
	}

	#[tokio::test]
	async fn an_invite_lets_a_waiting_person_in_too() {
		if let Some((_postgres, db)) = db().await {
			let till = Till::default();
			let app = support::app_with(db, grants::trialling_by_invite(&till)).await;
			waitlist::an_invite_lets_a_waiting_person_in_too(&app).await;
		}
	}

	#[tokio::test]
	async fn admitting_someone_already_in_changes_nothing() {
		if let Some((_postgres, db)) = db().await {
			let till = Till::default();
			let app = support::app_with(db, grants::trialling_by_invite(&till)).await;
			waitlist::admitting_someone_already_in_changes_nothing(&app).await;
		}
	}

	#[tokio::test]
	async fn an_organisation_invitation_lets_a_waiting_person_in() {
		if let Some((_postgres, db)) = db().await {
			let till = Till::default();
			let app = support::app_with(db, grants::trialling_by_invite(&till)).await;
			waitlist::an_organisation_invitation_lets_a_waiting_person_in(&app).await;
		}
	}

	#[tokio::test]
	async fn joining_answers_who_is_in_and_refuses_tokens() {
		if let Some((_postgres, db)) = db().await {
			let till = Till::default();
			let app = support::app_with(db, grants::trialling_by_invite(&till)).await;
			waitlist::joining_answers_who_is_in_and_refuses_tokens(&app).await;
		}
	}

	#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
	async fn concurrent_joins_and_admissions_retry_unique_races() {
		if let Some((_postgres, db)) = db().await {
			let till = Till::default();
			let app = support::app_with(db, grants::trialling_by_invite(&till)).await;
			waitlist::concurrent_joins_and_admissions_retry_unique_races(&app).await;
		}
	}

	#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
	async fn concurrent_acceptances_of_an_invitation_answer_alike() {
		if let Some((_postgres, db)) = db().await {
			let till = Till::default();
			let app = support::app_with(db, grants::trialling_by_invite(&till)).await;
			waitlist::concurrent_acceptances_of_an_invitation_answer_alike(&app).await;
		}
	}
}

#[tokio::test]
async fn auths_routes_keep_the_clouds_rules_for_organisations() {
	if let Some((_postgres, app)) = app().await {
		organizations::auths_routes_keep_the_clouds_rules_for_organisations(&app).await;
	}
}

#[tokio::test]
async fn auths_member_changes_follow_the_clouds_rules() {
	if let Some((_postgres, app)) = app().await {
		organizations::auths_member_changes_follow_the_clouds_rules(&app).await;
	}
}

#[tokio::test]
async fn a_sign_in_policy_holds_for_the_clouds_operations() {
	if let Some((_postgres, app)) = app().await {
		organizations::a_sign_in_policy_holds_for_the_clouds_operations(&app).await;
	}
}

mod images {
	use super::configured;
	use super::support::images;

	#[tokio::test]
	async fn an_image_is_stored_and_only_its_project_can_pull_it() {
		if let Some((_postgres, app)) = configured(images::stored_here).await {
			images::an_image_is_stored_and_only_its_project_can_pull_it(&app).await;
		}
	}

	#[tokio::test]
	async fn layers_are_shared_within_a_project_and_go_with_it() {
		if let Some((_postgres, app)) = configured(images::stored_here).await {
			images::layers_are_shared_within_a_project_and_go_with_it(&app).await;
		}
	}

	#[tokio::test]
	async fn a_transferred_project_keeps_its_images() {
		if let Some((_postgres, app)) = configured(images::stored_here).await {
			images::a_transferred_project_keeps_its_images(&app).await;
		}
	}

	#[tokio::test]
	async fn an_image_that_never_arrived_fails_its_deployment() {
		if let Some((_postgres, app)) = configured(images::stored_here).await {
			images::an_image_that_never_arrived_fails_its_deployment(&app).await;
		}
	}

	#[tokio::test]
	async fn only_the_builds_worker_hands_over_one_image() {
		if let Some((_postgres, app)) = configured(images::stored_here).await {
			images::only_the_builds_worker_hands_over_one_image(&app).await;
		}
	}
}

/// One connection owns an uncommitted opt-out. An ordinary SELECT still
/// sees the old policy, but the final reader must wait for the UPDATE.
#[cfg(feature = "managed-analytics")]
#[tokio::test]
async fn collection_commit_waits_for_its_project_only() {
	use std::time::Duration;

	use leptoskit_analytics::service;
	use leptoskit_axum::axum::Router;
	use leptoskit_axum::axum::body::Body;
	use leptoskit_axum::axum::http::Request;
	use leptoskit_axum::tower::ServiceExt as _;
	use leptoskit_cloud::tables::Project;
	use leptoskit_db::Connection as _;
	use leptoskit_db::Db;
	use leptoskit_db::Id;
	use leptoskit_db::Read as _;
	use leptoskit_db::Statement;
	use leptoskit_db::Value;
	use leptoskit_rpc::server::Anonymous;
	use serde_json::json;
	use support::As;

	async fn collector(app: &App, who: As<'_>, org: &str, slug: &str) -> (Id<Project>, Db, Router) {
		let project = app.project(who, org, slug).await;
		let id = Id::parse(project["project"]["id"].as_str().unwrap()).unwrap();
		app.call(
			"set_project_collection",
			json!({
				"organization":org, "project":slug, "project_id":project["project"]["id"],
				"revision":0, "confirm":slug, "change":{"analytics":true}
			}),
			who,
		)
		.await
		.expect(200);
		let db = leptoskit_db::testing::sqlite_migrated(service::MIGRATIONS).await;
		let (routes, _) = leptoskit_cloud::server::projects::analytics_routes(
			app.system(),
			id,
			db.clone(),
			None,
			service::IngestConfig::default(),
			Anonymous,
		);
		(id, db, routes)
	}

	let Some((_postgres, app)) = app().await else {
		return;
	};
	let owner = app.sign_in("owner@example.com").await;
	let who = As::Session(&owner);
	let org = app.personal(who).await;
	let (id, events, first) = collector(&app, who, &org, "notes").await;
	let (_, other_events, second) = collector(&app, who, &org, "photos").await;
	let capture = |router: Router| {
		let request = Request::post("/_leptoskit/services/analytics/api/capture")
			.header("content-type", "application/json")
			.body(Body::from(
				r#"{"batch":[{"event":"visit","distinct_id":"visitor"}]}"#,
			))
			.unwrap();
		router.oneshot(request)
	};

	let tx = app.system().begin().await.unwrap();
	let update = Statement::new(
		"UPDATE projects SET collect_analytics = false, collection_revision = collection_revision + 1 WHERE id = $1",
		vec![Value::Uuid(id.uuid())],
	);
	assert_eq!(tx.execute(update).await.unwrap(), 1);
	let pending = tokio::spawn(capture(first));
	let timeout = Duration::from_secs(15);
	tokio::time::timeout(timeout, async {
		let waiting = "SELECT 1::bigint FROM pg_locks WHERE NOT granted AND pg_backend_pid() = ANY(pg_blocking_pids(pid))";
		while tx.fetch(Statement::new(waiting, vec![])).await.unwrap().is_empty() {
			assert!(!pending.is_finished(), "collector ignored the in-flight opt-out");
			tokio::task::yield_now().await;
		}
	}).await.expect("the collector must wait on this project's row");

	let other = tokio::time::timeout(timeout, capture(second))
		.await
		.expect("an unrelated project can still write")
		.unwrap();
	assert_eq!(other.status(), 200);
	assert_eq!(service::managed::usage(&other_events).await.unwrap(), 1);
	tx.commit().await.unwrap();
	assert!(!pending.await.unwrap().unwrap().status().is_success());
	assert_eq!(service::managed::usage(&events).await.unwrap(), 0);
	let rows = events
		.fetch(Statement::new("SELECT name FROM events", vec![]))
		.await
		.unwrap();
	assert!(rows.is_empty());
}
