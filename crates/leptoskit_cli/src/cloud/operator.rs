//! Operator-only `lk cloud operator` CLI commands: cloud invite
//! administration, plan grants, the waitlist, the workers and their jobs,
//! and local-keypair Solana Subscriptions pull collection.

use std::fmt::Write as _;
use std::path::Path;
use std::path::PathBuf;

use anyhow::Context as _;
use anyhow::Result;
use anyhow::bail;
use anyhow::ensure;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use clap::Subcommand;
use clap::builder::PossibleValuesParser;
use clap::builder::TypedValueParser as _;
use leptoskit_cloud::operator;
use leptoskit_cloud::operator::JobState;
use leptoskit_cloud::solana::PlanAccount;
use leptoskit_cloud::solana::RecurringAllowance;
use leptoskit_cloud::solana::SolanaAddress;
use leptoskit_cloud::solana::SplTokenAccountState;
use leptoskit_cloud::solana::SplTokenAccountSummary;
use leptoskit_cloud::solana::SubscriptionAuthorityAccount;
use leptoskit_cloud::solana::SubscriptionDelegationAccount;
use leptoskit_cloud::solana::TransferData;
use leptoskit_cloud::solana::assemble_legacy_transaction_base64;
use leptoskit_cloud::solana::check_plan_terms;
use leptoskit_cloud::solana::compile_legacy_message;
use leptoskit_cloud::solana::is_expired;
use leptoskit_cloud::solana::period_seconds;
use leptoskit_cloud::solana::transfer_subscription_ix;
use serde_json::Value;
use serde_json::json;

use super::CloudArgs;
use super::Context;
use super::billing;
use super::printable;
use super::transport;
use super::value;

/// Maximum JSON-RPC HTTP response size accepted from a Solana RPC endpoint
/// (4 MiB, matching `HttpSolanaRpc`).
const MAX_SOLANA_RPC_RESPONSE_BYTES: u64 = 4 * 1024 * 1024;

/// Operator-only cloud administration commands.
#[derive(Debug, Subcommand)]
pub enum OperatorCommand {
	/// Manages cloud invites for invite-only mode.
	Invite {
		#[command(subcommand)]
		command: OperatorInviteCommand,
	},
	/// Puts organisations on a plan without payment, for a while or until
	/// revoked.
	Plan {
		#[command(subcommand)]
		command: OperatorPlanCommand,
	},
	/// Lets people in from an invite-only cloud's waitlist.
	Waitlist {
		#[command(subcommand)]
		command: OperatorWaitlistCommand,
	},
	/// Lists the cloud's workers, newest first, with when each last asked
	/// for work.
	///
	/// A worker that runs asks all the time, so one that hasn't for a few
	/// minutes is stopped, or can't reach the cloud. Jobs for it wait until
	/// it is back.
	Workers,
	/// Lists the jobs the cloud's workers have yet to finish, newest first.
	Jobs {
		/// Only the jobs in this state, those that are over included.
		#[arg(
			long,
			value_parser = PossibleValuesParser::new(JobState::VALUES)
				.try_map(|state| state.parse::<JobState>())
		)]
		state: Option<JobState>,
	},
	/// Operates on-chain Solana Subscriptions collection.
	Solana {
		#[command(subcommand)]
		command: OperatorSolanaCommand,
	},
}

/// Operator invite administration commands.
#[derive(Debug, Subcommand)]
pub enum OperatorInviteCommand {
	/// Issues a new cloud invite code (shown once).
	Issue {
		/// Optional email address this invite is restricted to.
		#[arg(long)]
		email: Option<String>,
		/// Operator note describing who or what this invite is for.
		#[arg(long, default_value = "")]
		note: String,
		/// Maximum number of accounts that may redeem this invite (default 1).
		#[arg(long)]
		max_uses: Option<u32>,
		/// Days until this invite expires.
		#[arg(long)]
		expires_in_days: Option<u32>,
		/// A plan the redeemer's organisation is granted, such as `pro`,
		/// replacing a trial or expired grant. An organisation already on a
		/// live non-trial grant or a running subscription keeps its plan.
		#[arg(long)]
		plan: Option<String>,
		/// Days the granted plan lasts; without it, until revoked.
		#[arg(long, requires = "plan")]
		plan_days: Option<u32>,
	},
	/// Lists all cloud invites, newest first.
	List,
	/// Revokes a live cloud invite immediately.
	Revoke {
		/// Invite UUID from `lk cloud operator invite list`.
		id: uuid::Uuid,
	},
}

/// Operator plan grant commands.
#[derive(Debug, Subcommand)]
pub enum OperatorPlanCommand {
	/// Grants an organisation a plan from the price catalogue, in place of
	/// any grant it has.
	Grant {
		/// The organisation's slug.
		organization: String,
		/// The plan, such as `pro`, or a plan priced by agreement.
		#[arg(long)]
		plan: String,
		/// Days the grant lasts; without it, until revoked.
		#[arg(long)]
		days: Option<u32>,
		/// Why it was granted, for the audit log and the listing.
		#[arg(long, default_value = "")]
		note: String,
	},
	/// Ends an organisation's grant now.
	Revoke {
		/// The organisation's slug.
		organization: String,
	},
	/// Lists the live grants, the soonest to end first.
	List,
}

/// Operator waitlist commands.
#[derive(Debug, Subcommand)]
pub enum OperatorWaitlistCommand {
	/// Lists everyone on the waitlist, oldest first, those let in included.
	List,
	/// Lets someone in: admits their account, makes their personal
	/// organisation on `--plan` (or the trial when none is named), and mails
	/// them.
	Admit {
		/// The entry's ID, from `lk cloud operator waitlist list`.
		entry: uuid::Uuid,
		/// A plan their organisation is granted, such as `pro`, in place of
		/// the trial.
		#[arg(long)]
		plan: Option<String>,
		/// Days the granted plan lasts; without it, until revoked.
		#[arg(long, requires = "plan")]
		days: Option<u32>,
	},
}

/// Operator Solana Subscriptions commands.
#[derive(Debug, Subcommand)]
pub enum OperatorSolanaCommand {
	/// Collects due recurring payments and metered overages via
	/// `TransferSubscription`.
	///
	/// Signs locally with `--keypair` (which must be an authorized puller in
	/// `Plan.data.pullers`); secret key material never leaves this machine.
	Collect {
		/// Path to the authorized puller's 64-byte Solana JSON keypair file.
		#[arg(long)]
		keypair: PathBuf,
		/// Override the Solana JSON-RPC endpoint URL.
		#[arg(long)]
		rpc: Option<String>,
		/// Inspect live on-chain state and print planned transfers without
		/// broadcasting or recording.
		#[arg(long)]
		dry_run: bool,
	},
}

/// Dispatches `lk cloud operator <command>`.
pub(super) fn run(command: &OperatorCommand, args: &CloudArgs, context: &Context) -> Result<Value> {
	match command {
		OperatorCommand::Invite { command } => run_invite(command, context),
		OperatorCommand::Plan { command } => run_plan(command, context),
		OperatorCommand::Waitlist { command } => run_waitlist(command, context),
		OperatorCommand::Workers => value(context.client.workers(operator::Workers {})?),
		OperatorCommand::Jobs { state } => {
			value(context.client.jobs(operator::Jobs { state: *state })?)
		}
		OperatorCommand::Solana { command } => run_solana(command, args, context),
	}
}

fn run_plan(command: &OperatorPlanCommand, context: &Context) -> Result<Value> {
	match command {
		OperatorPlanCommand::Grant {
			organization,
			plan,
			days,
			note,
		} => value(context.client.grant_plan(operator::GrantPlan {
			organization: organization.clone(),
			plan: plan.clone(),
			days: *days,
			note: note.clone(),
		})?),
		OperatorPlanCommand::Revoke { organization } => value(context.client.revoke_plan_grant(
			operator::RevokePlanGrant {
				organization: organization.clone(),
			},
		)?),
		OperatorPlanCommand::List => value(context.client.plan_grants(operator::PlanGrants {})?),
	}
}

fn run_waitlist(command: &OperatorWaitlistCommand, context: &Context) -> Result<Value> {
	match command {
		OperatorWaitlistCommand::List => value(context.client.waitlist(operator::Waitlist {})?),
		OperatorWaitlistCommand::Admit { entry, plan, days } => value(
			context
				.client
				.admit_from_waitlist(operator::AdmitFromWaitlist {
					entry: *entry,
					plan: plan.clone(),
					days: *days,
				})?,
		),
	}
}

fn run_invite(command: &OperatorInviteCommand, context: &Context) -> Result<Value> {
	match command {
		OperatorInviteCommand::Issue {
			email,
			note,
			max_uses,
			expires_in_days,
			plan,
			plan_days,
		} => value(
			context
				.client
				.issue_cloud_invite(operator::IssueCloudInvite {
					email: email.clone(),
					note: note.clone(),
					max_uses: *max_uses,
					expires_in_days: *expires_in_days,
					plan: plan.clone(),
					plan_days: *plan_days,
				})?,
		),
		OperatorInviteCommand::List => {
			value(context.client.cloud_invites(operator::CloudInvites {})?)
		}
		OperatorInviteCommand::Revoke { id } => value(
			context
				.client
				.revoke_cloud_invite(operator::RevokeCloudInvite { invite: *id })?,
		),
	}
}

fn run_solana(
	command: &OperatorSolanaCommand,
	args: &CloudArgs,
	context: &Context,
) -> Result<Value> {
	match command {
		OperatorSolanaCommand::Collect {
			keypair,
			rpc,
			dry_run,
		} => collect_solana(
			keypair,
			rpc.as_deref(),
			args.org.as_deref(),
			*dry_run,
			context,
		),
	}
}

#[derive(Clone, Debug)]
struct RpcAccount {
	owner: SolanaAddress,
	data: Vec<u8>,
}

fn collect_solana(
	keypair_path: &Path,
	rpc_override: Option<&str>,
	organization: Option<&str>,
	dry_run: bool,
	context: &Context,
) -> Result<Value> {
	let keypair = billing::load_solana_keypair(keypair_path)?;
	let rpc_override_url = rpc_override.map(billing::validate_rpc_url).transpose()?;

	if !dry_run {
		context
			.client
			.reconcile_solana_collections(operator::ReconcileSolanaCollections {
				organization: organization.map(str::to_owned),
			})?;
	}

	let collectibles = context.client.solana_collectible_subscriptions(
		operator::SolanaCollectibleSubscriptions {
			organization: organization.map(str::to_owned),
		},
	)?;

	let now_ts = chrono::Utc::now().timestamp();
	let mut results = Vec::with_capacity(collectibles.len());
	let mut collected_count = 0_u64;
	let mut dry_run_count = 0_u64;
	let mut skipped_count = 0_u64;

	for item in &collectibles {
		let rpc_url = match &rpc_override_url {
			Some(url) => url.clone(),
			None => billing::validate_rpc_url(&item.rpc_url)?,
		};

		let outcome = process_collectible(&keypair, &rpc_url, item, now_ts, dry_run, context)?;

		match outcome["status"].as_str() {
			Some("collected") => collected_count += 1,
			Some("dry_run") => dry_run_count += 1,
			_ => skipped_count += 1,
		}

		results.push(outcome);
	}

	Ok(json!({
		"puller": keypair.address.to_string(),
		"dry_run": dry_run,
		"processed": collectibles.len(),
		"collected": collected_count,
		"planned": dry_run_count,
		"skipped": skipped_count,
		"results": results,
	}))
}

fn skip_result(item: &operator::CollectibleSolanaSubscription, reason: &str) -> Value {
	json!({
		"organization_id": item.organization_id,
		"organization_slug": item.organization_slug,
		"plan_slug": item.plan_slug,
		"billing_period": item.billing_period,
		"status": "skipped",
		"reason": reason,
		"currency": item.currency,
		"mint": item.mint,
		"atomic_per_minor": item.atomic_per_minor,
		"base_amount_atomic": item.base_amount_atomic,
		"overage_amount_minor": item.overage_amount_minor,
		"total_due_atomic": item.total_due_atomic,
	})
}

struct CollectibleAccounts {
	program_id: SolanaAddress,
	token_program: SolanaAddress,
	mint: SolanaAddress,
	subscriber: SolanaAddress,
	plan_pda: SolanaAddress,
	delegation_pda: SolanaAddress,
	authority_pda: SolanaAddress,
	subscriber_ata: SolanaAddress,
	treasury: SolanaAddress,
	treasury_ata: SolanaAddress,
}

fn parse_collectible_accounts(
	item: &operator::CollectibleSolanaSubscription,
) -> Result<CollectibleAccounts> {
	let slug = &item.organization_slug;
	let parse = |raw: &str, field: &str| {
		SolanaAddress::parse(raw).map_err(|_| anyhow::anyhow!("Invalid {field} for `{slug}`."))
	};
	Ok(CollectibleAccounts {
		program_id: parse(&item.program_id, "program_id")?,
		token_program: parse(&item.token_program, "token_program")?,
		mint: parse(&item.mint, "mint")?,
		subscriber: parse(&item.subscriber, "subscriber")?,
		plan_pda: parse(&item.plan_pda, "plan_pda")?,
		delegation_pda: parse(&item.delegation_pda, "delegation_pda")?,
		authority_pda: parse(&item.authority_pda, "authority_pda")?,
		subscriber_ata: parse(&item.subscriber_ata, "subscriber_ata")?,
		treasury: parse(&item.treasury, "treasury")?,
		treasury_ata: parse(&item.treasury_ata, "treasury_ata")?,
	})
}

struct VerifiedPull {
	pull_amount: u64,
	desired: u64,
	collected_overage: u64,
	remaining_period_allowance: u64,
	delegated_allowance: u64,
	token_balance: u64,
}

fn verify_plan_and_delegation(
	accounts: &CollectibleAccounts,
	puller: &SolanaAddress,
	fetched: &[Option<RpcAccount>],
	now_ts: i64,
) -> std::result::Result<(PlanAccount, SubscriptionDelegationAccount), &'static str> {
	let raw_plan = fetched[0].as_ref().ok_or("plan_not_found_on_chain")?;

	if raw_plan.owner != accounts.program_id {
		return Err("plan_invalid_owner");
	}

	let plan = PlanAccount::decode(&raw_plan.data).map_err(|_| "plan_invalid_data")?;

	if plan.data.mint != accounts.mint || is_expired(plan.data.end_ts, now_ts) {
		return Err("plan_expired_or_mint_mismatch");
	}

	use leptoskit_cloud::solana::find_associated_token_address;
	use leptoskit_cloud::solana::find_plan;
	use leptoskit_cloud::solana::find_subscription_authority;
	use leptoskit_cloud::solana::find_subscription_delegation;
	use leptoskit_cloud::solana::spl_token_program_id;
	use leptoskit_cloud::solana::token_2022_program_id;

	if ![spl_token_program_id(), token_2022_program_id()].contains(&accounts.token_program)
		|| find_plan(&accounts.program_id, &plan.owner, plan.data.plan_id).map(|p| p.address)
			!= Some(accounts.plan_pda)
		|| find_subscription_authority(&accounts.program_id, &accounts.subscriber, &accounts.mint)
			.map(|p| p.address)
			!= Some(accounts.authority_pda)
		|| find_subscription_delegation(
			&accounts.program_id,
			&accounts.plan_pda,
			&accounts.subscriber,
		)
		.map(|p| p.address)
			!= Some(accounts.delegation_pda)
		|| find_associated_token_address(
			&accounts.subscriber,
			&accounts.mint,
			&accounts.token_program,
		)
		.map(|p| p.address)
			!= Some(accounts.subscriber_ata)
		|| find_associated_token_address(
			&accounts.treasury,
			&accounts.mint,
			&accounts.token_program,
		)
		.map(|p| p.address)
			!= Some(accounts.treasury_ata)
	{
		return Err("noncanonical_collection_accounts");
	}

	if !plan.data.pullers.contains(puller) {
		return Err("signer_not_authorized_puller");
	}

	let raw_auth = fetched[4].as_ref().ok_or("authority_not_found_on_chain")?;

	if raw_auth.owner != accounts.program_id {
		return Err("authority_invalid_owner");
	}

	let authority = SubscriptionAuthorityAccount::decode(&raw_auth.data)
		.map_err(|_| "authority_invalid_data")?;

	if authority.user != accounts.subscriber || authority.token_mint != accounts.mint {
		return Err("authority_mismatch");
	}

	let raw_sub = fetched[1].as_ref().ok_or("delegation_not_found_on_chain")?;

	if raw_sub.owner != accounts.program_id {
		return Err("delegation_invalid_owner");
	}

	let delegation = SubscriptionDelegationAccount::decode(&raw_sub.data)
		.map_err(|_| "delegation_invalid_data")?;

	if delegation.header.delegator != accounts.subscriber
		|| delegation.header.delegatee != accounts.plan_pda
		|| delegation.header.init_id != authority.init_id
		|| check_plan_terms(&delegation.terms, &plan.data.terms).is_err()
		|| is_expired(delegation.expires_at_ts, now_ts)
	{
		return Err("delegation_invalid_or_expired");
	}
	Ok((plan, delegation))
}

fn verify_token_accounts(
	accounts: &CollectibleAccounts,
	plan: &PlanAccount,
	fetched: &[Option<RpcAccount>],
) -> std::result::Result<SplTokenAccountSummary, &'static str> {
	let raw_sub_ata = fetched[2].as_ref().ok_or("subscriber_ata_not_found")?;

	if raw_sub_ata.owner != accounts.token_program {
		return Err("subscriber_ata_invalid_owner");
	}

	let sub_token = SplTokenAccountSummary::decode(&raw_sub_ata.data)
		.map_err(|_| "subscriber_ata_invalid_data")?;

	if sub_token.state != SplTokenAccountState::Initialized
		|| sub_token.owner != accounts.subscriber
		|| sub_token.mint != accounts.mint
		|| sub_token.delegate != Some(accounts.authority_pda)
	{
		return Err("subscriber_ata_not_delegated");
	}

	let destination = plan.collection_destination();

	if accounts.treasury != destination {
		return Err("treasury_not_in_plan_destinations");
	}

	let raw_treasury_ata = fetched[3].as_ref().ok_or("treasury_ata_not_found")?;

	if raw_treasury_ata.owner != accounts.token_program {
		return Err("treasury_ata_invalid_owner");
	}

	let treasury_token = SplTokenAccountSummary::decode(&raw_treasury_ata.data)
		.map_err(|_| "treasury_ata_invalid_data")?;

	if treasury_token.state != SplTokenAccountState::Initialized
		|| treasury_token.mint != accounts.mint
		|| treasury_token.owner != accounts.treasury
	{
		return Err("treasury_ata_mismatch");
	}
	Ok(sub_token)
}

fn compute_verified_pull(
	item: &operator::CollectibleSolanaSubscription,
	delegation: &SubscriptionDelegationAccount,
	sub_token: &SplTokenAccountSummary,
	now_ts: i64,
) -> Result<std::result::Result<VerifiedPull, &'static str>> {
	let period_len = period_seconds(delegation.terms.period_hours)
		.map_err(|error| anyhow::anyhow!("Invalid delegation period: {error}."))?;
	let allowance = RecurringAllowance {
		period_start: delegation.current_period_start_ts,
		pulled: delegation.amount_pulled_in_period,
		amount_per_period: delegation.terms.amount,
		period_seconds: period_len as u64,
		expiry: delegation.expires_at_ts,
	};

	if now_ts < allowance.period_start {
		return Ok(Err("delegation_not_started"));
	}

	let advanced = allowance
		.advance(now_ts)
		.map_err(|error| anyhow::anyhow!("Schedule advance failed: {error}."))?;
	let remaining_period_allowance = advanced.amount_per_period.saturating_sub(advanced.pulled);

	if remaining_period_allowance == 0 {
		return Ok(Err("period_allowance_exhausted"));
	}

	if sub_token.delegated_amount == 0 {
		return Ok(Err("insufficient_delegated_allowance"));
	}

	if sub_token.amount == 0 {
		return Ok(Err("insufficient_token_balance"));
	}

	if item.init_id != delegation.header.init_id
		|| item.period_start != advanced.period_start
		|| item.pulled_atomic != advanced.pulled
		|| item.period_allowance_atomic != advanced.amount_per_period
	{
		return Ok(Err("stale_collection_quote"));
	}
	let desired = item.total_due_atomic;
	let (pull_amount, collected_overage) = item.allocate(
		remaining_period_allowance
			.min(sub_token.delegated_amount)
			.min(sub_token.amount),
	);

	if pull_amount == 0 {
		return Ok(Err("nothing_pullable"));
	}

	Ok(Ok(VerifiedPull {
		pull_amount,
		desired,
		collected_overage,
		remaining_period_allowance,
		delegated_allowance: sub_token.delegated_amount,
		token_balance: sub_token.amount,
	}))
}

fn process_collectible(
	keypair: &billing::LoadedKeypair,
	rpc_url: &url::Url,
	item: &operator::CollectibleSolanaSubscription,
	now_ts: i64,
	dry_run: bool,
	context: &Context,
) -> Result<Value> {
	let accounts = parse_collectible_accounts(item)?;
	let fetched = get_multiple_accounts(
		rpc_url,
		&[
			accounts.plan_pda,
			accounts.delegation_pda,
			accounts.subscriber_ata,
			accounts.treasury_ata,
			accounts.authority_pda,
		],
	)?;

	if fetched.len() != 5 {
		bail!("Solana RPC returned unexpected account batch length.");
	}

	let (plan, delegation) =
		match verify_plan_and_delegation(&accounts, &keypair.address, &fetched, now_ts) {
			Ok(pair) => pair,
			Err(reason) => return Ok(skip_result(item, reason)),
		};

	let sub_token = match verify_token_accounts(&accounts, &plan, &fetched) {
		Ok(token) => token,
		Err(reason) => return Ok(skip_result(item, reason)),
	};

	let pull = match compute_verified_pull(item, &delegation, &sub_token, now_ts)? {
		Ok(pull) => pull,
		Err(reason) => return Ok(skip_result(item, reason)),
	};

	let ix = transfer_subscription_ix(
		&accounts.program_id,
		&accounts.delegation_pda,
		&accounts.plan_pda,
		&accounts.authority_pda,
		&accounts.subscriber_ata,
		&accounts.treasury_ata,
		&keypair.address,
		&accounts.mint,
		&accounts.token_program,
		&TransferData {
			amount: pull.pull_amount,
			delegator: accounts.subscriber,
			mint: accounts.mint,
		},
	)
	.map_err(|error| {
		anyhow::anyhow!("Could not build TransferSubscription instruction: {error}.")
	})?;

	if dry_run {
		return Ok(json!({
			"organization_id": item.organization_id,
			"organization_slug": item.organization_slug,
			"plan_slug": item.plan_slug,
			"billing_period": item.billing_period,
			"status": "dry_run",
			"subscriber": item.subscriber,
			"treasury": item.treasury,
			"treasury_ata": item.treasury_ata,
			"currency": item.currency,
		"mint": item.mint,
		"atomic_per_minor": item.atomic_per_minor,
		"base_amount_atomic": item.base_amount_atomic,
			"overage_amount_minor": pull.collected_overage,
			"pull_amount_atomic": pull.pull_amount,
			"clamped": pull.pull_amount < pull.desired,
			"remaining_period_allowance": pull.remaining_period_allowance,
			"delegated_allowance": pull.delegated_allowance,
			"token_balance": pull.token_balance,
			"instruction": ix,
		}));
	}

	let recent_blockhash = get_latest_blockhash(rpc_url)?;
	let compiled = compile_legacy_message(&keypair.address, &recent_blockhash, &[ix])
		.map_err(|error| anyhow::anyhow!("Could not compile Solana transaction: {error}."))?;
	ensure!(
		compiled.signer_pubkeys.as_slice() == [keypair.address],
		"TransferSubscription transaction requires unexpected signer set."
	);
	let signature = keypair.signer.sign(&compiled.message_bytes);
	let sig_bytes: [u8; 64] = signature
		.as_ref()
		.try_into()
		.map_err(|_| anyhow::anyhow!("Unexpected Ed25519 signature length."))?;
	let tx_base64 = assemble_legacy_transaction_base64(&[sig_bytes], &compiled.message_bytes)
		.map_err(|error| anyhow::anyhow!("Could not encode Solana transaction: {error}."))?;

	let tx_signature = leptoskit_db::base58::encode(&sig_bytes);
	context
		.client
		.reserve_solana_collection(operator::ReserveSolanaCollection {
			organization_id: item.organization_id,
			quote_fingerprint: item.fingerprint()?,
			attempt: operator::SolanaCollectionAttempt {
				billing_period: item.billing_period.clone(),
				tx_signature: tx_signature.clone(),
				blockhash: recent_blockhash,
				amount_atomic: pull.pull_amount,
				overage_minor: pull.collected_overage,
			},
		})?;
	let returned = billing::send_transaction(rpc_url, &tx_base64).with_context(|| {
		format!("Broadcast status unknown for signed transaction {tx_signature}")
	})?;
	ensure!(
		returned == tx_signature,
		"RPC returned a different transaction signature than {tx_signature}."
	);
	wait_for_finality(rpc_url, &tx_signature)?;
	let receipt = context
		.client
		.record_solana_collection(operator::RecordSolanaCollection {
			organization_id: item.organization_id,
			billing_period: item.billing_period.clone(),
			tx_signature,
			amount_atomic: pull.pull_amount,
			overage_amount_minor: pull.collected_overage,
		})?;

	Ok(json!({
		"organization_id": receipt.organization_id,
		"organization_slug": receipt.organization_slug,
		"plan_slug": item.plan_slug,
		"billing_period": receipt.billing_period,
		"status": "collected",
		"tx_signature": receipt.tx_signature,
		"currency": item.currency,
		"mint": item.mint,
		"atomic_per_minor": item.atomic_per_minor,
		"base_amount_atomic": item.base_amount_atomic,
		"overage_amount_minor": receipt.overage_amount_minor,
		"pull_amount_atomic": receipt.amount_atomic,
		"clamped": pull.pull_amount < pull.desired,
		"recorded": receipt.recorded,
		"synced": receipt.synced,
		"collected_at": receipt.collected_at,
	}))
}

fn call_solana_rpc(rpc_url: &url::Url, method: &str, params: &Value) -> Result<Value> {
	let origin = rpc_url.origin().ascii_serialization();
	let agent = transport::agent(&origin);
	let payload = json!({
		"jsonrpc": "2.0",
		"id": 1u64,
		"method": method,
		"params": params,
	});
	let mut response = agent
		.post(rpc_url.as_str())
		.content_type("application/json")
		.send_json(&payload)
		.map_err(|_| anyhow::anyhow!("Could not reach Solana RPC at {origin}."))?;
	let status = response.status().as_u16();
	let body = response
		.body_mut()
		.with_config()
		.limit(MAX_SOLANA_RPC_RESPONSE_BYTES)
		.read_to_string()
		.map_err(|_| anyhow::anyhow!("Could not read Solana RPC response from {origin}."))?;
	ensure!(
		(200..300).contains(&status),
		"Solana RPC at {origin} rejected `{method}` (HTTP {status})."
	);
	let parsed: Value = serde_json::from_str(&body)
		.map_err(|_| anyhow::anyhow!("Solana RPC at {origin} returned invalid JSON."))?;

	if let Some(error) = parsed.get("error")
		&& !error.is_null()
	{
		let code = error.get("code").and_then(Value::as_i64).unwrap_or(-1);
		let raw = error
			.get("message")
			.and_then(Value::as_str)
			.unwrap_or("unknown error");
		let safe = printable(raw).replace('\n', " ");
		bail!("Solana RPC error ({code}): {safe}");
	}
	parsed
		.get("result")
		.cloned()
		.context("Solana RPC returned no result object.")
}

fn get_multiple_accounts(
	rpc_url: &url::Url,
	addresses: &[SolanaAddress],
) -> Result<Vec<Option<RpcAccount>>> {
	let keys: Vec<String> = addresses.iter().map(ToString::to_string).collect();
	let result = call_solana_rpc(
		rpc_url,
		"getMultipleAccounts",
		&json!([keys, { "encoding": "base64", "commitment": "confirmed" }]),
	)?;
	let items = result
		.get("value")
		.and_then(Value::as_array)
		.context("Solana RPC getMultipleAccounts missing `value` array.")?;
	ensure!(
		items.len() == addresses.len(),
		"Solana RPC getMultipleAccounts returned {} entries for {} keys.",
		items.len(),
		addresses.len()
	);
	let mut out = Vec::with_capacity(items.len());

	for item in items {
		if item.is_null() {
			out.push(None);
			continue;
		}

		let owner_str = item
			.get("owner")
			.and_then(Value::as_str)
			.context("Solana RPC account missing `owner`.")?;
		let owner = SolanaAddress::parse(owner_str)
			.map_err(|_| anyhow::anyhow!("Solana RPC returned invalid account owner."))?;
		let data_tuple = item
			.get("data")
			.and_then(Value::as_array)
			.context("Solana RPC account missing `data` tuple.")?;
		ensure!(
			data_tuple.len() == 2 && data_tuple[1].as_str() == Some("base64"),
			"Solana RPC account data was not base64-encoded."
		);
		let encoded = data_tuple[0]
			.as_str()
			.context("Solana RPC account missing base64 payload.")?;

		let data = BASE64
			.decode(encoded)
			.map_err(|_| anyhow::anyhow!("Solana RPC account contained invalid base64."))?;
		out.push(Some(RpcAccount { owner, data }));
	}

	Ok(out)
}

fn wait_for_finality(rpc_url: &url::Url, signature: &str) -> Result<()> {
	let deadline = std::time::Instant::now() + std::time::Duration::from_secs(90);

	loop {
		let response = call_solana_rpc(
			rpc_url,
			"getSignatureStatuses",
			&json!([[signature], {"searchTransactionHistory": true}]),
		)?;
		let status = response
			.pointer("/value/0")
			.context("RPC omitted signature status")?;

		if !status.is_null() {
			ensure!(
				status.get("err").is_some_and(Value::is_null),
				"Transaction {signature} failed on chain."
			);

			if status["confirmationStatus"] == "finalized" {
				return Ok(());
			}
		}

		ensure!(
			std::time::Instant::now() < deadline,
			"Transaction {signature} has not finalized."
		);
		std::thread::sleep(std::time::Duration::from_millis(800));
	}
}

fn get_latest_blockhash(rpc_url: &url::Url) -> Result<String> {
	let result = call_solana_rpc(
		rpc_url,
		"getLatestBlockhash",
		&json!([{ "commitment": "finalized" }]),
	)?;
	let blockhash = result
		.pointer("/value/blockhash")
		.and_then(Value::as_str)
		.context("Solana RPC getLatestBlockhash missing `value.blockhash`.")?;
	ensure!(
		leptoskit_db::base58::decode_exact::<32>(blockhash).is_some(),
		"Solana RPC returned an invalid blockhash."
	);
	Ok(blockhash.to_owned())
}

/// Human-readable formatting for `lk cloud operator ...`.
pub(super) fn format_output(command: &OperatorCommand, value: &Value) -> String {
	match command {
		OperatorCommand::Invite { command } => format_invite(command, value),
		OperatorCommand::Plan { command } => format_plan(command, value),
		OperatorCommand::Waitlist { command } => format_waitlist(command, value),
		OperatorCommand::Workers => format_workers(value),
		OperatorCommand::Jobs { .. } => format_jobs(value),
		OperatorCommand::Solana {
			command: OperatorSolanaCommand::Collect { .. },
		} => format_collect(value),
	}
}

fn format_invite(command: &OperatorInviteCommand, value: &Value) -> String {
	match command {
		OperatorInviteCommand::Issue { .. } => {
			let code = value["code"].as_str().unwrap_or("?");
			let invite = &value["invite"];
			let id = invite["id"].as_str().unwrap_or("?");
			let max_uses = invite["max_uses"].as_u64().unwrap_or(1);
			let mut out = format!(
				"Invite issued (shown once):\nCode: {}\nID: {}\nMax uses: {max_uses}",
				printable(code),
				printable(id)
			);
			if let Some(email) = invite["email"].as_str() {
				let _ = write!(out, "\nEmail: {}", printable(email));
			}
			if let Some(expires) = invite["expires_at"].as_str() {
				let _ = write!(out, "\nExpires: {}", super::deploy::when(expires));
			}
			if let Some(note) = invite["note"].as_str().filter(|n| !n.is_empty()) {
				let _ = write!(out, "\nNote: {}", printable(note));
			}
			if let Some(plan) = invite["plan"].as_str() {
				let _ = write!(out, "\nGrants: {}", granted_for(plan, &invite["plan_days"]));
			}

			out
		}
		OperatorInviteCommand::List => {
			let Some(items) = value.as_array() else {
				return "No cloud invites.".to_owned();
			};
			if items.is_empty() {
				return "No cloud invites.".to_owned();
			}

			let mut out = String::from("ID\tPREFIX\tUSES\tSTATUS\tEMAIL\tNOTE");
			for item in items {
				let id = item["id"].as_str().unwrap_or("?");
				let prefix = item["prefix"].as_str().unwrap_or("?");
				let uses = item["uses"].as_u64().unwrap_or(0);
				let max_uses = item["max_uses"].as_u64().unwrap_or(0);
				let status = if item["revoked_at"].is_string() {
					"revoked"
				} else if uses >= max_uses && max_uses > 0 {
					"used"
				} else {
					"active"
				};

				let email = item["email"].as_str().unwrap_or("-");
				let note = item["note"].as_str().unwrap_or("");
				let _ = write!(
					out,
					"\n{}\tlki_{}\t{uses}/{max_uses}\t{status}\t{}\t{}",
					printable(id),
					printable(prefix),
					printable(email),
					printable(note)
				);
			}

			out
		}
		OperatorInviteCommand::Revoke { .. } => {
			let id = value["id"].as_str().unwrap_or("?");
			let prefix = value["prefix"].as_str().unwrap_or("?");
			format!(
				"Revoked cloud invite {} (lki_{}).",
				printable(id),
				printable(prefix)
			)
		}
	}
}

/// `plan` by name, and for how long: `Pro for 30 days`, or `Pro until
/// it's revoked`.
fn granted_for(plan: &str, days: &Value) -> String {
	let plan = printable(&super::plan_word(plan));

	match days.as_u64() {
		Some(1) => format!("{plan} for 1 day"),
		Some(days) => format!("{plan} for {days} days"),
		None => format!("{plan} until it's revoked"),
	}
}

/// One grant: its organisation, plan, kind, and end.
fn grant_line(grant: &Value) -> String {
	let organization = grant["organization"].as_str().unwrap_or("?");
	let plan = grant["plan"].as_str().unwrap_or("?");
	let kind = if grant["trial"].as_bool().unwrap_or(false) {
		"trial"
	} else if grant["invite"].is_string() {
		"invite"
	} else {
		"grant"
	};

	let ends = grant["expires_at"]
		.as_str()
		.map_or_else(|| "never".to_owned(), super::deploy::when);
	let note = grant["note"].as_str().unwrap_or("");
	format!(
		"{}\t{}\t{kind}\t{}\t{}",
		printable(organization),
		printable(&super::plan_word(plan)),
		printable(&ends),
		printable(note)
	)
}

fn format_plan(command: &OperatorPlanCommand, value: &Value) -> String {
	let organization = value["organization"].as_str().unwrap_or("?");
	// A plan by name, as the console and the server's sentences write it:
	// "the Pro plan".
	let plan = super::plan_word(value["plan"].as_str().unwrap_or("?"));
	let plan = plan.as_str();

	match command {
		OperatorPlanCommand::Grant { .. } => {
			// In the console's words: how long it lasts, and what the new
			// plan does to what the old one stopped.
			let until = value["expires_at"].as_str().map_or_else(
				|| "until it's revoked".to_owned(),
				|end| format!("until {}", super::deploy::when(end)),
			);
			format!(
				"Granted `{}` the {} plan {until}. Environments the plan allows start again.",
				printable(organization),
				printable(plan)
			)
		}
		OperatorPlanCommand::Revoke { .. } => {
			format!(
				"Revoked the {} plan granted to `{}`.",
				printable(plan),
				printable(organization)
			)
		}
		OperatorPlanCommand::List => {
			let Some(grants) = value.as_array().filter(|grants| !grants.is_empty()) else {
				return "No plan grants.".to_owned();
			};
			let mut out = String::from("ORGANIZATION\tPLAN\tKIND\tENDS\tNOTE");

			for grant in grants {
				let _ = write!(out, "\n{}", grant_line(grant));
			}

			out
		}
	}
}

fn format_workers(value: &Value) -> String {
	let Some(workers) = value.as_array().filter(|workers| !workers.is_empty()) else {
		return "No worker is paired, so nothing is built or released.".to_owned();
	};
	let mut out = String::from("ID\tNAME\tROLE\tSERVES\tLAST ASKED");

	for worker in workers {
		let serves = worker["cluster"]
			.as_str()
			.map(|cluster| format!("cluster {cluster}"))
			.or_else(|| {
				worker["organization"]
					.as_str()
					.map(|organization| format!("organization {organization}"))
			})
			.unwrap_or_else(|| "everyone".to_owned());
		let mut last_asked = worker["last_seen_at"]
			.as_str()
			.map_or_else(|| "never".to_owned(), super::deploy::when);

		if worker["revoked_at"].is_string() {
			last_asked.push_str(" (revoked)");
		}

		let _ = write!(
			out,
			"\n{}\t{}\t{}\t{}\t{last_asked}",
			printable(worker["id"].as_str().unwrap_or("?")),
			printable(worker["name"].as_str().unwrap_or("?")),
			printable(worker["role"].as_str().unwrap_or("?")),
			printable(&serves),
		);
	}

	out
}

fn format_jobs(value: &Value) -> String {
	let Some(jobs) = value.as_array().filter(|jobs| !jobs.is_empty()) else {
		return "No jobs.".to_owned();
	};
	let mut out = String::from("ID\tKIND\tSTATE\tATTEMPT\tFOR\tWORKER\tQUEUED");

	for job in jobs {
		let deployment = &job["deployment"];
		let of = match (
			deployment["organization"].as_str(),
			deployment["project"].as_str(),
			deployment["environment"].as_str(),
			deployment["number"].as_u64(),
		) {
			(Some(organization), Some(project), Some(environment), Some(number)) => {
				format!("{organization}/{project} {environment} #{number}")
			}
			_ => "-".to_owned(),
		};
		let _ = write!(
			out,
			"\n{}\t{}\t{}\t{}\t{}\t{}\t{}",
			printable(job["id"].as_str().unwrap_or("?")),
			printable(job["kind"].as_str().unwrap_or("?")),
			printable(job["state"].as_str().unwrap_or("?")),
			job["attempt"].as_u64().unwrap_or_default(),
			printable(&of),
			printable(job["worker"].as_str().unwrap_or("-")),
			super::deploy::when(job["created_at"].as_str().unwrap_or("?")),
		);
	}

	out
}

fn format_waitlist(command: &OperatorWaitlistCommand, value: &Value) -> String {
	match command {
		OperatorWaitlistCommand::List => {
			let Some(entries) = value.as_array().filter(|entries| !entries.is_empty()) else {
				return "Nobody is on the waitlist.".to_owned();
			};
			let mut out = String::from("ID\tEMAIL\tJOINED\tADMITTED");

			for entry in entries {
				let admitted = entry["admitted_at"]
					.as_str()
					.map_or_else(|| "waiting".to_owned(), super::deploy::when);
				let _ = write!(
					out,
					"\n{}\t{}\t{}\t{}",
					printable(entry["id"].as_str().unwrap_or("?")),
					printable(entry["email"].as_str().unwrap_or("?")),
					super::deploy::when(entry["joined_at"].as_str().unwrap_or("?")),
					printable(&admitted)
				);
			}

			out
		}
		OperatorWaitlistCommand::Admit { plan, days, .. } => {
			let email = printable(value["email"].as_str().unwrap_or("?"));

			match value["skipped"]["reason"].as_str() {
				Some("already_in") => {
					return format!(
						"{email} was in already, another way: marked their entry, granted \
						 nothing, and mailed nobody."
					);
				}
				Some("plan_kept") => {
					let current =
						printable(value["skipped"]["current_plan"].as_str().unwrap_or("?"));
					let named = plan
						.as_deref()
						.map_or("the named plan".to_owned(), printable);
					return format!(
						"Let {email} in, and mailed them. Their organisation keeps its {current} \
						 plan, so {named} wasn't granted."
					);
				}
				_ => {}
			}

			match plan {
				Some(plan) => {
					let days = days.map_or(Value::Null, Value::from);
					format!(
						"Let {email} in on {}, and mailed them.",
						granted_for(plan, &days)
					)
				}
				None => format!("Let {email} in, and mailed them."),
			}
		}
	}
}

fn format_collect(value: &Value) -> String {
	let puller = value["puller"].as_str().unwrap_or("?");
	let dry_run = value["dry_run"].as_bool().unwrap_or(false);
	let processed = value["processed"].as_u64().unwrap_or(0);
	let collected = value["collected"].as_u64().unwrap_or(0);
	let planned = value["planned"].as_u64().unwrap_or(0);
	let skipped = value["skipped"].as_u64().unwrap_or(0);
	let mode = if dry_run { "dry-run" } else { "live" };

	let mut out = format!(
		"Solana collector ({mode}) puller={} processed={processed} collected={collected} \
		 planned={planned} skipped={skipped}",
		printable(puller)
	);

	if let Some(results) = value["results"].as_array() {
		for entry in results {
			let org = entry["organization_slug"].as_str().unwrap_or("?");
			let status = entry["status"].as_str().unwrap_or("?");
			let period = entry["billing_period"].as_str().unwrap_or("?");
			let currency = printable(entry["currency"].as_str().unwrap_or("?"));

			match status {
				"collected" => {
					let amount = entry["pull_amount_atomic"].as_u64().unwrap_or(0);
					let overage = entry["overage_amount_minor"].as_u64().unwrap_or(0);
					let sig = entry["tx_signature"].as_str().unwrap_or("?");
					let _ = write!(
						out,
						"\n  [collected] {} ({period}) amount={amount} atomic units, \
						 overage={overage} {currency} minor units tx={}",
						printable(org),
						printable(sig)
					);
				}
				"dry_run" => {
					let amount = entry["pull_amount_atomic"].as_u64().unwrap_or(0);
					let overage = entry["overage_amount_minor"].as_u64().unwrap_or(0);
					let clamped = entry["clamped"].as_bool().unwrap_or(false);
					let _ = write!(
						out,
						"\n  [dry-run]   {} ({period}) amount={amount} atomic units, \
						 overage={overage} {currency} minor units{}",
						printable(org),
						if clamped { " (clamped)" } else { "" }
					);
				}
				_ => {
					let reason = entry["reason"].as_str().unwrap_or("unknown");
					let _ = write!(
						out,
						"\n  [skipped]   {} ({period}) reason={}",
						printable(org),
						printable(reason)
					);
				}
			}
		}
	}

	out
}
