//! Billing status and autonomous Solana Subscriptions CLI commands.

use std::fmt::Write as _;
use std::path::Path;
use std::path::PathBuf;

use anyhow::Context as _;
use anyhow::Result;
use anyhow::bail;
use anyhow::ensure;
use clap::Subcommand;
use leptoskit_cloud::billing;
use leptoskit_cloud::solana::PreparedSolanaAction;
use leptoskit_cloud::solana::PreparedSolanaInstruction;
use leptoskit_cloud::solana::PreparedSolanaSubscription;
use leptoskit_cloud::solana::SolanaAddress;
use leptoskit_cloud::solana::assemble_legacy_transaction_base64;
use leptoskit_cloud::solana::compile_legacy_message;
use ring::signature::Ed25519KeyPair;
use ring::signature::KeyPair as _;
use serde_json::Value;
use serde_json::json;

use super::CloudArgs;
use super::Context;
use super::printable;
use super::transport;
use super::value;

/// Maximum bytes read from a Solana JSON keypair file (64 integers + formatting
/// fit comfortably under 4 KiB).
const MAX_KEYPAIR_FILE_BYTES: u64 = 4096;

/// Billing and subscription management.
#[derive(Debug, Subcommand)]
pub enum BillingCommand {
	/// Shows the organization's plan, billing provider, and subscription
	/// status.
	Status,
	/// Manages on-chain Solana Subscriptions for wallets and autonomous agents.
	Solana {
		#[command(subcommand)]
		command: SolanaBillingCommand,
	},
}

/// On-chain Solana Subscriptions operations.
#[derive(Debug, Subcommand)]
pub enum SolanaBillingCommand {
	/// Prepares on-chain instructions to subscribe this organization to a plan.
	///
	/// With `--keypair` and `--submit`, signs, broadcasts via Solana JSON-RPC,
	/// and verifies the subscription with the control plane in one step.
	Prepare {
		/// Paid cloud plan slug (for example `pro`).
		#[arg(long)]
		plan: String,
		/// Base58 subscriber wallet address (optional when `--keypair` is
		/// given).
		#[arg(long)]
		wallet: Option<String>,
		/// Optional base58 fee-payer address (defaults to the subscriber
		/// wallet).
		#[arg(long)]
		payer: Option<String>,
		/// Path to a 64-byte Solana JSON keypair file (for deriving `--wallet`
		/// or `--submit`).
		#[arg(long)]
		keypair: Option<PathBuf>,
		/// Sign the prepared instructions with `--keypair`, send to Solana RPC,
		/// and verify with the control plane.
		#[arg(long)]
		submit: bool,
		/// Override the Solana JSON-RPC endpoint for `--submit`.
		#[arg(long)]
		rpc_url: Option<String>,
	},
	/// Verifies an on-chain Solana subscription and upgrades the organization.
	Verify {
		/// Paid cloud plan slug (for example `pro`).
		#[arg(long)]
		plan: String,
		/// Base58 subscriber wallet address (optional when `--keypair` is
		/// given).
		#[arg(long)]
		wallet: Option<String>,
		/// Path to a 64-byte Solana JSON keypair file to derive `--wallet`.
		#[arg(long)]
		keypair: Option<PathBuf>,
		/// Optional base58 transaction signature for audit records.
		#[arg(long)]
		tx: Option<String>,
	},
	/// Prepares a `CancelSubscription` transaction to stop renewing at period
	/// end.
	Cancel {
		/// Path to the subscriber's 64-byte Solana JSON keypair file (for
		/// `--submit`).
		#[arg(long)]
		keypair: Option<PathBuf>,
		/// Sign and broadcast the cancel transaction via Solana JSON-RPC.
		#[arg(long)]
		submit: bool,
		/// Override the Solana JSON-RPC endpoint for `--submit`.
		#[arg(long)]
		rpc_url: Option<String>,
	},
	/// Prepares a `ResumeSubscription` transaction for a
	/// cancelled-at-period-end subscription.
	Resume {
		/// Path to the subscriber's 64-byte Solana JSON keypair file (for
		/// `--submit`).
		#[arg(long)]
		keypair: Option<PathBuf>,
		/// Sign and broadcast the resume transaction via Solana JSON-RPC.
		#[arg(long)]
		submit: bool,
		/// Override the Solana JSON-RPC endpoint for `--submit`.
		#[arg(long)]
		rpc_url: Option<String>,
	},
}

pub(super) struct LoadedKeypair {
	pub(super) signer: Ed25519KeyPair,
	pub(super) address: SolanaAddress,
}

/// Dispatches `lk cloud billing <command>`.
pub(super) fn run(command: &BillingCommand, args: &CloudArgs, context: &Context) -> Result<Value> {
	let organization = context.organization(args)?;
	match command {
		BillingCommand::Status => {
			value(
				context
					.client
					.subscription(billing::Subscription { organization })?,
			)
		}
		BillingCommand::Solana { command } => run_solana(command, &organization, context),
	}
}

fn run_solana(
	command: &SolanaBillingCommand,
	organization: &str,
	context: &Context,
) -> Result<Value> {
	match command {
		SolanaBillingCommand::Prepare {
			plan,
			wallet,
			payer,
			keypair,
			submit,
			rpc_url,
		} => {
			prepare(
				organization,
				plan,
				wallet.as_deref(),
				payer.as_deref(),
				keypair.as_deref(),
				*submit,
				rpc_url.as_deref(),
				context,
			)
		}
		SolanaBillingCommand::Verify {
			plan,
			wallet,
			keypair,
			tx,
		} => {
			verify(
				organization,
				plan,
				wallet.as_deref(),
				keypair.as_deref(),
				tx.as_deref(),
				context,
			)
		}
		SolanaBillingCommand::Cancel {
			keypair,
			submit,
			rpc_url,
		} => {
			lifecycle(
				organization,
				LifecycleKind::Cancel,
				keypair.as_deref(),
				*submit,
				rpc_url.as_deref(),
				context,
			)
		}
		SolanaBillingCommand::Resume {
			keypair,
			submit,
			rpc_url,
		} => {
			lifecycle(
				organization,
				LifecycleKind::Resume,
				keypair.as_deref(),
				*submit,
				rpc_url.as_deref(),
				context,
			)
		}
	}
}

#[expect(
	clippy::too_many_arguments,
	reason = "CLI prepare flags map directly to RPC arguments and optional local signing"
)]
fn prepare(
	organization: &str,
	plan: &str,
	wallet: Option<&str>,
	payer: Option<&str>,
	keypair_path: Option<&Path>,
	submit: bool,
	rpc_url: Option<&str>,
	context: &Context,
) -> Result<Value> {
	let loaded = keypair_path.map(load_solana_keypair).transpose()?;
	let subscriber = resolve_wallet(wallet, loaded.as_ref())?;
	if submit {
		let Some(loaded) = loaded.as_ref() else {
			bail!("`--submit` requires `--keypair <path>` to sign the transaction.");
		};
		if let Some(payer) = payer {
			let parsed = SolanaAddress::parse(payer.trim())
				.map_err(|_| anyhow::anyhow!("Invalid `--payer` Solana public key."))?;
			ensure!(
				parsed == loaded.address,
				"`--submit` signs with a single keypair; omit `--payer` or match `--keypair`."
			);
		}
	}

	let prepared: PreparedSolanaSubscription =
		context
			.client
			.solana_subscription_prepare(billing::SolanaSubscriptionPrepare {
				organization: organization.to_owned(),
				plan: plan.to_owned(),
				subscriber: subscriber.to_string(),
				payer: payer.map(str::to_owned),
			})?;

	if !submit {
		return value(prepared);
	}

	let loaded = loaded.context("`--submit` requires `--keypair <path>`.")?;
	let endpoint = rpc_url.unwrap_or(&prepared.rpc_url);
	let signature = sign_and_submit(
		&loaded,
		endpoint,
		&prepared.recent_blockhash,
		&prepared.instructions,
	)?;
	let subscription =
		context
			.client
			.solana_subscription_verify(billing::SolanaSubscriptionVerify {
				organization: organization.to_owned(),
				plan: plan.to_owned(),
				subscriber: subscriber.to_string(),
				tx_signature: Some(signature.clone()),
			})?;

	Ok(json!({
		"submitted": true,
		"signature": signature,
		"prepared": prepared,
		"subscription": subscription,
	}))
}

fn verify(
	organization: &str,
	plan: &str,
	wallet: Option<&str>,
	keypair_path: Option<&Path>,
	tx: Option<&str>,
	context: &Context,
) -> Result<Value> {
	let loaded = keypair_path.map(load_solana_keypair).transpose()?;
	let subscriber = resolve_wallet(wallet, loaded.as_ref())?;
	let summary = context
		.client
		.solana_subscription_verify(billing::SolanaSubscriptionVerify {
			organization: organization.to_owned(),
			plan: plan.to_owned(),
			subscriber: subscriber.to_string(),
			tx_signature: tx.map(str::to_owned),
		})?;
	value(summary)
}

#[derive(Clone, Copy)]
enum LifecycleKind {
	Cancel,
	Resume,
}

fn lifecycle(
	organization: &str,
	kind: LifecycleKind,
	keypair_path: Option<&Path>,
	submit: bool,
	rpc_url: Option<&str>,
	context: &Context,
) -> Result<Value> {
	let loaded = keypair_path.map(load_solana_keypair).transpose()?;
	if submit && loaded.is_none() {
		bail!("`--submit` requires `--keypair <path>` to sign the transaction.");
	}

	let prepared: PreparedSolanaAction = match kind {
		LifecycleKind::Cancel => {
			context.client.solana_subscription_cancel_prepare(
				billing::SolanaSubscriptionCancelPrepare {
					organization: organization.to_owned(),
				},
			)?
		}
		LifecycleKind::Resume => {
			context.client.solana_subscription_resume_prepare(
				billing::SolanaSubscriptionResumePrepare {
					organization: organization.to_owned(),
				},
			)?
		}
	};

	if !submit {
		return value(prepared);
	}

	let loaded = loaded.context("`--submit` requires `--keypair <path>`.")?;
	let endpoint = rpc_url.unwrap_or(&prepared.rpc_url);
	let signature = sign_and_submit(
		&loaded,
		endpoint,
		&prepared.recent_blockhash,
		&prepared.instructions,
	)?;
	Ok(json!({
		"submitted": true,
		"signature": signature,
		"prepared": prepared,
	}))
}

fn resolve_wallet(wallet: Option<&str>, loaded: Option<&LoadedKeypair>) -> Result<SolanaAddress> {
	match (wallet, loaded) {
		(Some(raw), Some(keypair)) => {
			let parsed = SolanaAddress::parse(raw.trim())
				.map_err(|_| anyhow::anyhow!("Invalid `--wallet` Solana public key."))?;
			ensure!(
				parsed == keypair.address,
				"`--wallet` does not match the public key in `--keypair`."
			);
			Ok(parsed)
		}
		(Some(raw), None) => {
			SolanaAddress::parse(raw.trim())
				.map_err(|_| anyhow::anyhow!("Invalid `--wallet` Solana public key."))
		}
		(None, Some(keypair)) => Ok(keypair.address),
		(None, None) => bail!("Pass `--wallet <pubkey>` or `--keypair <path>`."),
	}
}

/// Reads a standard 64-byte Solana CLI JSON keypair file without leaking any
/// private key material into diagnostics.
pub(super) fn load_solana_keypair(path: &Path) -> Result<LoadedKeypair> {
	let metadata = std::fs::metadata(path)
		.with_context(|| format!("Could not read keypair file `{}`.", path.display()))?;
	ensure!(
		metadata.is_file(),
		"Keypair path `{}` is not a regular file.",
		path.display()
	);
	ensure!(
		metadata.len() <= MAX_KEYPAIR_FILE_BYTES,
		"Keypair file `{}` is larger than a Solana keypair JSON file.",
		path.display()
	);

	let raw_text = std::fs::read_to_string(path)
		.with_context(|| format!("Could not read keypair file `{}`.", path.display()))?;
	let bytes: Vec<u8> = serde_json::from_str(&raw_text)
		.map_err(|_| anyhow::anyhow!("Keypair file must be a JSON array of 64 bytes."))?;
	ensure!(
		bytes.len() == 64,
		"Keypair file must contain exactly 64 bytes (got {}).",
		bytes.len()
	);

	let signer = Ed25519KeyPair::from_seed_and_public_key(&bytes[..32], &bytes[32..])
		.map_err(|_| anyhow::anyhow!("Keypair file is not a valid Ed25519 Solana keypair."))?;
	let mut pubkey = [0u8; 32];
	pubkey.copy_from_slice(signer.public_key().as_ref());
	Ok(LoadedKeypair {
		signer,
		address: SolanaAddress::from_bytes(pubkey),
	})
}

pub(super) fn validate_rpc_url(raw: &str) -> Result<url::Url> {
	let url = url::Url::parse(raw).map_err(|_| anyhow::anyhow!("Invalid Solana RPC URL."))?;
	let loopback = match url.host() {
		Some(url::Host::Domain("localhost")) => true,
		Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
		Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
		_ => false,
	};
	ensure!(
		(url.scheme() == "https" || (url.scheme() == "http" && loopback))
			&& url.username().is_empty()
			&& url.password().is_none()
			&& url.fragment().is_none(),
		"Solana RPC URL must be HTTPS (or HTTP on loopback) without userinfo or fragments."
	);
	Ok(url)
}

fn sign_and_submit(
	keypair: &LoadedKeypair,
	rpc_url: &str,
	recent_blockhash: &str,
	instructions: &[PreparedSolanaInstruction],
) -> Result<String> {
	let parsed_url = validate_rpc_url(rpc_url)?;
	let compiled = compile_legacy_message(&keypair.address, recent_blockhash, instructions)
		.map_err(|error| anyhow::anyhow!("Could not compile Solana transaction: {error}."))?;
	ensure!(
		compiled.signer_pubkeys.as_slice() == [keypair.address],
		"Prepared transaction requires {} signers; `--submit` signs with a single keypair \
		 matching the subscriber.",
		compiled.signer_pubkeys.len()
	);
	let signature = keypair.signer.sign(&compiled.message_bytes);
	let sig_bytes: [u8; 64] = signature
		.as_ref()
		.try_into()
		.map_err(|_| anyhow::anyhow!("Unexpected Ed25519 signature length."))?;
	let tx_base64 = assemble_legacy_transaction_base64(&[sig_bytes], &compiled.message_bytes)
		.map_err(|error| anyhow::anyhow!("Could not encode Solana transaction: {error}."))?;

	send_transaction(&parsed_url, &tx_base64)
}

pub(super) fn send_transaction(rpc_url: &url::Url, tx_base64: &str) -> Result<String> {
	let origin = rpc_url.origin().ascii_serialization();
	let agent = transport::agent(&origin);
	let payload = json!({
		"jsonrpc": "2.0",
		"id": 1u64,
		"method": "sendTransaction",
		"params": [
			tx_base64,
			{
				"encoding": "base64",
				"preflightCommitment": "confirmed",
			}
		],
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
		.limit(1024 * 1024)
		.read_to_string()
		.map_err(|_| anyhow::anyhow!("Could not read Solana RPC response from {origin}."))?;
	ensure!(
		(200..300).contains(&status),
		"Solana RPC at {origin} rejected the request (HTTP {status})."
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
	let signature = parsed
		.get("result")
		.and_then(Value::as_str)
		.context("Solana RPC returned no transaction signature.")?;
	ensure!(
		leptoskit_db::base58::decode_exact::<64>(signature).is_some(),
		"Solana RPC returned an invalid transaction signature."
	);
	Ok(signature.to_owned())
}

/// Human-readable formatting for `lk cloud billing status`.
pub(super) fn status_text(value: &Value) -> String {
	let plan = value["plan"].as_str().unwrap_or("unknown");
	let provider = value["provider"].as_str();
	let status = value["status"].as_str();
	let mut out = format!("Plan: {}", printable(plan));

	if let Some(provider) = provider {
		let _ = write!(out, "\nProvider: {}", printable(provider));
	}
	if let Some(status) = status {
		let _ = write!(out, "\nStatus: {}", printable(status));
	}
	if let Some(period_end) = value["period_end"].as_str() {
		let _ = write!(out, "\nPeriod end: {}", printable(period_end));
	}
	if value["cancel_at_period_end"].as_bool() == Some(true) {
		out.push_str("\nCancels at period end: yes");
	}
	if let Some(grant) = value.get("grant").filter(|grant| grant.is_object()) {
		let plan = printable(grant["plan"].as_str().unwrap_or("?"));
		let kind = if grant["trial"].as_bool() == Some(true) {
			"Trial"
		} else {
			"Granted"
		};
		let until = grant["expires_at"].as_str().map_or_else(
			|| "until revoked".to_owned(),
			|end| format!("until {}", printable(end)),
		);
		let _ = write!(out, "\n{kind}: {plan} {until}");
		if grant["unbilled"].as_bool() == Some(true) {
			out.push_str(
				"\nUsage beyond what the plan includes stops until a subscription pays for it",
			);
		}
	}
	if let Some(solana) = value.get("solana").and_then(Value::as_object) {
		if let Some(cluster) = solana
			.get("cluster")
			.and_then(Value::as_str)
			.filter(|c| !c.is_empty())
		{
			let _ = write!(out, "\nSolana cluster: {}", printable(cluster));
		}
		if let Some(subscriber) = solana.get("subscriber").and_then(Value::as_str) {
			let _ = write!(out, "\nSolana subscriber: {}", printable(subscriber));
		}
		if let Some(delegation) = solana.get("delegation_pda").and_then(Value::as_str) {
			let _ = write!(out, "\nSolana delegation: {}", printable(delegation));
		}
	}
	if let Some(plans) = value.get("solana_sold").and_then(Value::as_array)
		&& !plans.is_empty()
	{
		out.push_str("\nSolana plans:");
		for entry in plans {
			let slug = entry["plan"].as_str().unwrap_or("?");
			let amount = entry["amount"].as_u64().unwrap_or(0);
			let hours = entry["period_hours"].as_u64().unwrap_or(0);
			let _ = write!(
				out,
				"\n  - {} ({amount} base units / {hours}h)",
				printable(slug)
			);
		}
	}
	out
}
