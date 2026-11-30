//! Server-side Solana JSON-RPC client and on-chain Subscriptions verifier.
//!
//! Reads the Subscriptions program's accounts directly over JSON-RPC 2.0
//! (`getAccountInfo`, `getMultipleAccounts`, `getLatestBlockhash`,
//! `sendTransaction`) with strict ownership, discriminator, PDA, `init_id`,
//! `PlanTerms`, schedule, and SPL Token delegate verification.
//!
//! [`HttpSolanaRpc`] talks to a live cluster or local validator;
//! [`FakeSolanaRpc`] stands in for deterministic tests without network access.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::RwLock;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use leptoskit_db::Timestamp;
use leptoskit_db::base58;
use serde_json::Value;
use serde_json::json;
use uuid::Uuid;

use crate::billing::SubscriptionStatus;
use crate::operator::CollectibleSolanaSubscription;
use crate::solana::PlanAccount;
use crate::solana::PlanStatus;
use crate::solana::PlanTerms;
use crate::solana::PreparedSolanaAction;
use crate::solana::PreparedSolanaSubscription;
use crate::solana::RecurringAllowance;
use crate::solana::SolanaAddress;
use crate::solana::SolanaError;
use crate::solana::SplTokenAccountState;
use crate::solana::SplTokenAccountSummary;
use crate::solana::SubscribeData;
use crate::solana::SubscriptionAuthorityAccount;
use crate::solana::SubscriptionDelegationAccount;
use crate::solana::UNKNOWN_INIT_ID;
use crate::solana::cancel_subscription_ix;
use crate::solana::check_plan_terms;
use crate::solana::create_associated_token_account_idempotent_ix;
use crate::solana::find_associated_token_address;
use crate::solana::find_plan;
use crate::solana::find_subscription_authority;
use crate::solana::find_subscription_delegation;
use crate::solana::init_subscription_authority_ix;
use crate::solana::is_expired;
use crate::solana::period_seconds;
use crate::solana::resume_subscription_ix;
use crate::solana::subscribe_ix;
use crate::solana::system_program_id;

/// Maximum time a single Solana JSON-RPC HTTP call may take.
const RPC_TIMEOUT: Duration = Duration::from_secs(15);

/// Maximum JSON-RPC HTTP response body size read into memory (4 MiB).
const MAX_RESPONSE_LEN: usize = 4 * 1024 * 1024;

/// Maximum accounts requested in one `getMultipleAccounts` RPC round-trip.
pub const MAX_MULTIPLE_ACCOUNTS_CHUNK: usize = 100;

/// Commitment level used for all account reads and blockhash queries.
const DEFAULT_COMMITMENT: &str = "confirmed";

/// Maximum sanitized RPC error message length retained in
/// [`SolanaRpcError::RpcError`].
const MAX_RPC_ERROR_MSG_LEN: usize = 160;

/// Why a Solana JSON-RPC call failed.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SolanaRpcError {
	/// The RPC endpoint could not be reached, timed out, returned a non-2xx
	/// status, or exceeded the response size bound.
	#[error("Solana RPC endpoint unavailable")]
	Unavailable,
	/// The RPC endpoint returned malformed JSON or an unexpected result shape.
	#[error("Solana RPC returned an invalid response")]
	InvalidResponse,
	/// The RPC endpoint returned a JSON-RPC 2.0 error object.
	#[error("Solana RPC error ({code}): {message}")]
	RpcError { code: i64, message: String },
}

/// Decoded on-chain Solana account returned by [`SolanaRpc`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RpcAccount {
	pub owner: SolanaAddress,
	pub lamports: u64,
	pub data: Vec<u8>,
	pub executable: bool,
}

/// Boxed async return type for [`SolanaRpc`] methods.
pub type Call<'a, T> = Pin<Box<dyn Future<Output = Result<T, SolanaRpcError>> + Send + 'a>>;

/// A finalized legacy transaction returned by the configured cluster.
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FinalizedTransaction {
	pub slot: u64,
	pub transaction: TransactionData,
	pub meta: TransactionMeta,
}

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct TransactionData {
	pub signatures: Vec<String>,
	pub message: TransactionMessage,
}

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransactionMessage {
	pub header: TransactionHeader,
	pub recent_blockhash: String,
	pub account_keys: Vec<SolanaAddress>,
	pub instructions: Vec<TransactionInstruction>,
}

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransactionHeader {
	pub num_required_signatures: usize,
}

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransactionInstruction {
	pub program_id_index: usize,
	pub accounts: Vec<usize>,
	pub data: String,
}

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransactionMeta {
	pub err: Value,
	pub pre_token_balances: Vec<TransactionTokenBalance>,
	pub post_token_balances: Vec<TransactionTokenBalance>,
}

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransactionTokenBalance {
	pub account_index: usize,
	pub mint: SolanaAddress,
	pub owner: SolanaAddress,
	pub program_id: SolanaAddress,
	pub ui_token_amount: RawTokenAmount,
}

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct RawTokenAmount {
	pub amount: String,
}

/// Minimal Solana JSON-RPC transport needed by Subscriptions billing.
pub trait SolanaRpc: Send + Sync + fmt::Debug {
	/// Validity at a finalized bank at least as recent as the reservation.
	fn finalized_blockhash<'a>(&'a self, hash: &'a str, min_slot: u64) -> Call<'a, (bool, u64)>;
	/// Checks historical coverage and signature absence at or after expiry.
	fn signature_absent_since<'a>(
		&'a self,
		signature: &'a str,
		first_slot: u64,
		expired_slot: u64,
	) -> Call<'a, bool>;
	/// Looks up a successful or failed finalized transaction by its signature.
	fn get_finalized_transaction<'a>(
		&'a self,
		signature: &'a str,
	) -> Call<'a, Option<FinalizedTransaction>>;

	/// Reads a single account via `getAccountInfo` (`base64`, `confirmed`).
	fn get_account<'a>(&'a self, address: &'a SolanaAddress) -> Call<'a, Option<RpcAccount>>;

	/// Reads multiple accounts via `getMultipleAccounts`, chunking into batches
	/// of at most [`MAX_MULTIPLE_ACCOUNTS_CHUNK`] accounts per call.
	fn get_multiple_accounts<'a>(
		&'a self,
		addresses: &'a [SolanaAddress],
	) -> Call<'a, Vec<Option<RpcAccount>>>;

	/// Reads a recent blockhash via `getLatestBlockhash` (`confirmed`).
	fn get_latest_blockhash(&self) -> Call<'_, String>;

	/// Broadcasts a base64-encoded signed transaction via `sendTransaction`
	/// and returns its base58 signature.
	fn send_transaction<'a>(&'a self, tx_base64: &'a str) -> Call<'a, String>;

	/// Secret strings (such as RPC API keys embedded in the endpoint URL) that
	/// must be redacted from logs.
	fn secrets(&self) -> Vec<String> {
		Vec::new()
	}
}

/// Shared handle to a [`SolanaRpc`] implementation.
pub type SharedSolanaRpc = Arc<dyn SolanaRpc>;

/// Sanitizes an arbitrary JSON-RPC error message for operator diagnostics.
fn sanitize_rpc_message(raw: &str) -> String {
	let cleaned: String = raw
		.chars()
		.filter(|ch| ch.is_ascii_graphic() || *ch == ' ')
		.take(MAX_RPC_ERROR_MSG_LEN)
		.collect();
	let trimmed = cleaned.trim();
	if trimmed.is_empty() {
		"unknown RPC error".to_owned()
	} else {
		trimmed.to_owned()
	}
}

/// Returns only `scheme://host[:port]` for safe logging and public display,
/// stripping query parameters, fragments, and path-embedded API tokens.
#[must_use]
pub fn sanitize_rpc_url(url: &reqwest::Url) -> String {
	let mut out = format!("{}://{}", url.scheme(), url.host_str().unwrap_or("unknown"));
	if let Some(port) = url.port() {
		out.push(':');
		out.push_str(&port.to_string());
	}
	out
}

fn is_loopback(url: &reqwest::Url) -> bool {
	matches!(
		url.host(),
		Some(
			url::Host::Domain("localhost")
				| url::Host::Ipv4(std::net::Ipv4Addr::LOCALHOST)
				| url::Host::Ipv6(std::net::Ipv6Addr::LOCALHOST)
		)
	)
}

/// Extracts candidate secrets from an RPC URL (query API keys, high-entropy
/// path tokens, and the full URL when any secret component is present).
fn extract_url_secrets(url: &reqwest::Url) -> Vec<String> {
	let mut found = Vec::new();
	if let Some(query) = url.query()
		&& !query.is_empty()
	{
		found.push(query.to_owned());
		for (_, value) in url.query_pairs() {
			if value.len() >= 4 {
				found.push(value.into_owned());
			}
		}
	}
	if let Some(segments) = url.path_segments() {
		for segment in segments {
			if segment.len() >= 12 {
				found.push(segment.to_owned());
			}
		}
	}
	if !found.is_empty() {
		found.push(url.as_str().to_owned());
	}
	found.sort();
	found.dedup();
	found
}

/// Solana JSON-RPC 2.0 client over HTTP(S).
#[derive(Clone)]
pub struct HttpSolanaRpc {
	endpoint: reqwest::Url,
	display_endpoint: String,
	secrets: Vec<String>,
	client: reqwest::Client,
}

impl fmt::Debug for HttpSolanaRpc {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter
			.debug_struct("HttpSolanaRpc")
			.field("endpoint", &self.display_endpoint)
			.finish_non_exhaustive()
	}
}

impl HttpSolanaRpc {
	/// Builds an HTTP(S) Solana JSON-RPC client for `url`.
	///
	/// Accepts `https://` URLs or loopback `http://` URLs (`localhost`,
	/// `127.0.0.1`, `[::1]`), rejects URL userinfo and fragments, disables
	/// redirects, and bounds requests to 15 seconds / 4 MiB responses.
	pub fn new(url: &str) -> Result<Self, String> {
		let endpoint = reqwest::Url::parse(url)
			.map_err(|_| "Solana RPC address isn't a valid URL".to_owned())?;
		if !(endpoint.scheme() == "https"
			|| (endpoint.scheme() == "http" && is_loopback(&endpoint)))
		{
			return Err("Solana RPC address must be https, or http on a loopback host".to_owned());
		}
		if !endpoint.username().is_empty()
			|| endpoint.password().is_some()
			|| endpoint.fragment().is_some()
		{
			return Err(
				"Solana RPC address cannot contain credentials or a URL fragment".to_owned(),
			);
		}

		let client = reqwest::Client::builder()
			.timeout(RPC_TIMEOUT)
			.redirect(reqwest::redirect::Policy::none())
			.build()
			.map_err(|_| "cannot construct Solana RPC HTTP client".to_owned())?;

		let display_endpoint = sanitize_rpc_url(&endpoint);
		let secrets = extract_url_secrets(&endpoint);

		Ok(Self {
			endpoint,
			display_endpoint,
			secrets,
			client,
		})
	}

	/// The origin-only endpoint string safe for logs and public diagnostics.
	pub fn public_endpoint(&self) -> &str {
		&self.display_endpoint
	}

	async fn call_json_rpc(&self, method: &str, params: Value) -> Result<Value, SolanaRpcError> {
		let payload = json!({
			"jsonrpc": "2.0",
			"id": 1u64,
			"method": method,
			"params": params,
		});
		let body = serde_json::to_vec(&payload).map_err(|_| SolanaRpcError::InvalidResponse)?;
		let mut response = self
			.client
			.post(self.endpoint.clone())
			.header("content-type", "application/json")
			.body(body)
			.send()
			.await
			.map_err(|_| SolanaRpcError::Unavailable)?;

		if !response.status().is_success() {
			return Err(SolanaRpcError::Unavailable);
		}

		let mut bytes = Vec::new();
		while let Some(chunk) = response
			.chunk()
			.await
			.map_err(|_| SolanaRpcError::Unavailable)?
		{
			if bytes.len() + chunk.len() > MAX_RESPONSE_LEN {
				return Err(SolanaRpcError::Unavailable);
			}
			bytes.extend_from_slice(&chunk);
		}

		let parsed: Value =
			serde_json::from_slice(&bytes).map_err(|_| SolanaRpcError::InvalidResponse)?;

		if let Some(error) = parsed.get("error")
			&& !error.is_null()
		{
			let code = error
				.get("code")
				.and_then(Value::as_i64)
				.ok_or(SolanaRpcError::InvalidResponse)?;
			let raw_message = error
				.get("message")
				.and_then(Value::as_str)
				.unwrap_or("unknown RPC error");
			return Err(SolanaRpcError::RpcError {
				code,
				message: sanitize_rpc_message(raw_message),
			});
		}

		parsed
			.get("result")
			.cloned()
			.ok_or(SolanaRpcError::InvalidResponse)
	}

	async fn fetch_account(
		&self,
		address: &SolanaAddress,
	) -> Result<Option<RpcAccount>, SolanaRpcError> {
		let params = json!([
			address.to_string(),
			{
				"encoding": "base64",
				"commitment": DEFAULT_COMMITMENT,
			}
		]);
		let result = self.call_json_rpc("getAccountInfo", params).await?;
		let value = result.get("value").ok_or(SolanaRpcError::InvalidResponse)?;
		parse_rpc_account(value)
	}

	async fn fetch_multiple_accounts(
		&self,
		addresses: &[SolanaAddress],
	) -> Result<Vec<Option<RpcAccount>>, SolanaRpcError> {
		if addresses.is_empty() {
			return Ok(Vec::new());
		}
		let mut out = Vec::with_capacity(addresses.len());
		for chunk in addresses.chunks(MAX_MULTIPLE_ACCOUNTS_CHUNK) {
			let keys: Vec<String> = chunk.iter().map(ToString::to_string).collect();
			let params = json!([
				keys,
				{
					"encoding": "base64",
					"commitment": DEFAULT_COMMITMENT,
				}
			]);
			let result = self.call_json_rpc("getMultipleAccounts", params).await?;
			let items = result
				.get("value")
				.and_then(Value::as_array)
				.ok_or(SolanaRpcError::InvalidResponse)?;
			if items.len() != chunk.len() {
				return Err(SolanaRpcError::InvalidResponse);
			}
			for item in items {
				out.push(parse_rpc_account(item)?);
			}
		}
		Ok(out)
	}

	async fn fetch_latest_blockhash(&self) -> Result<String, SolanaRpcError> {
		let params = json!([{ "commitment": DEFAULT_COMMITMENT }]);
		let result = self.call_json_rpc("getLatestBlockhash", params).await?;
		let blockhash = result
			.pointer("/value/blockhash")
			.and_then(Value::as_str)
			.ok_or(SolanaRpcError::InvalidResponse)?;
		if base58::decode_exact::<32>(blockhash).is_none() {
			return Err(SolanaRpcError::InvalidResponse);
		}
		Ok(blockhash.to_owned())
	}

	async fn submit_transaction(&self, tx_base64: &str) -> Result<String, SolanaRpcError> {
		let params = json!([
			tx_base64,
			{
				"encoding": "base64",
				"preflightCommitment": DEFAULT_COMMITMENT,
			}
		]);
		let result = self.call_json_rpc("sendTransaction", params).await?;
		let signature = result.as_str().ok_or(SolanaRpcError::InvalidResponse)?;
		if base58::decode_exact::<64>(signature).is_none() {
			return Err(SolanaRpcError::InvalidResponse);
		}
		Ok(signature.to_owned())
	}
}

impl SolanaRpc for HttpSolanaRpc {
	fn finalized_blockhash<'a>(&'a self, hash: &'a str, min_slot: u64) -> Call<'a, (bool, u64)> {
		Box::pin(async move {
			let result = self
				.call_json_rpc(
					"isBlockhashValid",
					json!([hash, {"commitment": "finalized", "minContextSlot": min_slot}]),
				)
				.await?;
			Ok((
				result["value"]
					.as_bool()
					.ok_or(SolanaRpcError::InvalidResponse)?,
				result["context"]["slot"]
					.as_u64()
					.ok_or(SolanaRpcError::InvalidResponse)?,
			))
		})
	}

	fn signature_absent_since<'a>(
		&'a self,
		signature: &'a str,
		first_slot: u64,
		expired_slot: u64,
	) -> Call<'a, bool> {
		Box::pin(async move {
			let status = self
				.call_json_rpc(
					"getSignatureStatuses",
					json!([[signature], {"searchTransactionHistory":true}]),
				)
				.await?;
			let at = status["context"]["slot"]
				.as_u64()
				.ok_or(SolanaRpcError::InvalidResponse)?;
			if at < expired_slot || status["value"] != json!([null]) {
				return Ok(false);
			}
			let first = self
				.call_json_rpc("getFirstAvailableBlock", json!([]))
				.await?
				.as_u64()
				.ok_or(SolanaRpcError::InvalidResponse)?;
			Ok(first <= first_slot)
		})
	}

	fn get_finalized_transaction<'a>(
		&'a self,
		signature: &'a str,
	) -> Call<'a, Option<FinalizedTransaction>> {
		Box::pin(async move {
			let tx = self
				.call_json_rpc(
					"getTransaction",
					json!([signature, {"commitment":"finalized","encoding":"json"}]),
				)
				.await?;
			serde_json::from_value(tx).map_err(|_| SolanaRpcError::InvalidResponse)
		})
	}

	fn get_account<'a>(&'a self, address: &'a SolanaAddress) -> Call<'a, Option<RpcAccount>> {
		Box::pin(self.fetch_account(address))
	}

	fn get_multiple_accounts<'a>(
		&'a self,
		addresses: &'a [SolanaAddress],
	) -> Call<'a, Vec<Option<RpcAccount>>> {
		Box::pin(self.fetch_multiple_accounts(addresses))
	}

	fn get_latest_blockhash(&self) -> Call<'_, String> {
		Box::pin(self.fetch_latest_blockhash())
	}

	fn send_transaction<'a>(&'a self, tx_base64: &'a str) -> Call<'a, String> {
		Box::pin(self.submit_transaction(tx_base64))
	}

	fn secrets(&self) -> Vec<String> {
		self.secrets.clone()
	}
}

fn parse_rpc_account(value: &Value) -> Result<Option<RpcAccount>, SolanaRpcError> {
	if value.is_null() {
		return Ok(None);
	}
	let object = value.as_object().ok_or(SolanaRpcError::InvalidResponse)?;
	let owner_text = object
		.get("owner")
		.and_then(Value::as_str)
		.ok_or(SolanaRpcError::InvalidResponse)?;
	let owner = SolanaAddress::parse(owner_text).map_err(|_| SolanaRpcError::InvalidResponse)?;
	let lamports = object
		.get("lamports")
		.and_then(Value::as_u64)
		.ok_or(SolanaRpcError::InvalidResponse)?;
	let executable = object
		.get("executable")
		.and_then(Value::as_bool)
		.unwrap_or(false);
	let data_tuple = object
		.get("data")
		.and_then(Value::as_array)
		.ok_or(SolanaRpcError::InvalidResponse)?;
	if data_tuple.len() != 2 {
		return Err(SolanaRpcError::InvalidResponse);
	}
	let encoded = data_tuple[0]
		.as_str()
		.ok_or(SolanaRpcError::InvalidResponse)?;
	let encoding = data_tuple[1]
		.as_str()
		.ok_or(SolanaRpcError::InvalidResponse)?;
	if encoding != "base64" {
		return Err(SolanaRpcError::InvalidResponse);
	}
	let data = BASE64
		.decode(encoded)
		.map_err(|_| SolanaRpcError::InvalidResponse)?;

	Ok(Some(RpcAccount {
		owner,
		lamports,
		data,
		executable,
	}))
}

// ---------------------------------------------------------------------------
// In-memory FakeSolanaRpc for unit & integration tests
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct FakeSolanaState {
	finalized: BTreeMap<String, FinalizedTransaction>,
	accounts: BTreeMap<SolanaAddress, RpcAccount>,
	blockhash: String,
	fail_next: Option<SolanaRpcError>,
	fail_all: Option<SolanaRpcError>,
	submitted_transactions: Vec<String>,
	get_account_calls: usize,
	get_multiple_accounts_calls: usize,
}

/// Deterministic in-memory [`SolanaRpc`] implementation with failure injection
/// for unit and integration tests.
#[derive(Debug)]
pub struct FakeSolanaRpc {
	state: RwLock<FakeSolanaState>,
}

impl Default for FakeSolanaRpc {
	fn default() -> Self {
		Self::new()
	}
}

impl FakeSolanaRpc {
	/// Creates an empty fake cluster with a valid default blockhash.
	pub fn new() -> Self {
		Self {
			state: RwLock::new(FakeSolanaState {
				finalized: BTreeMap::new(),
				accounts: BTreeMap::new(),
				blockhash: SolanaAddress::from_bytes([7; 32]).to_string(),
				fail_next: None,
				fail_all: None,
				submitted_transactions: Vec::new(),
				get_account_calls: 0,
				get_multiple_accounts_calls: 0,
			}),
		}
	}

	/// Registers a finalized `getTransaction` response for a deterministic
	/// fixture.
	pub fn set_finalized_transaction(
		&self,
		signature: String,
		response: Value,
	) -> Result<(), serde_json::Error> {
		let transaction = serde_json::from_value(response)?;
		self.state
			.write()
			.expect("fake Solana RPC lock")
			.finalized
			.insert(signature, transaction);
		Ok(())
	}

	/// Inserts or replaces an account at `address`.
	pub fn set_account(&self, address: SolanaAddress, account: RpcAccount) {
		self.state
			.write()
			.expect("fake Solana RPC lock")
			.accounts
			.insert(address, account);
	}

	/// Removes any account at `address`.
	pub fn remove_account(&self, address: &SolanaAddress) {
		self.state
			.write()
			.expect("fake Solana RPC lock")
			.accounts
			.remove(address);
	}

	/// Sets the blockhash returned by `get_latest_blockhash`.
	pub fn set_blockhash(&self, blockhash: impl Into<String>) {
		self.state.write().expect("fake Solana RPC lock").blockhash = blockhash.into();
	}

	/// Fails the next single RPC call with `error`, then resumes normal
	/// operation.
	pub fn fail_next(&self, error: SolanaRpcError) {
		self.state.write().expect("fake Solana RPC lock").fail_next = Some(error);
	}

	/// Fails every subsequent RPC call with `error` until
	/// [`Self::clear_failures`].
	pub fn fail_all(&self, error: SolanaRpcError) {
		self.state.write().expect("fake Solana RPC lock").fail_all = Some(error);
	}

	/// Clears any injected failures.
	pub fn clear_failures(&self) {
		let mut guard = self.state.write().expect("fake Solana RPC lock");
		guard.fail_next = None;
		guard.fail_all = None;
	}

	/// Transactions submitted via `send_transaction`.
	pub fn submitted_transactions(&self) -> Vec<String> {
		self.state
			.read()
			.expect("fake Solana RPC lock")
			.submitted_transactions
			.clone()
	}

	/// Number of `get_multiple_accounts` RPC round-trips observed.
	pub fn multiple_accounts_calls(&self) -> usize {
		self.state
			.read()
			.expect("fake Solana RPC lock")
			.get_multiple_accounts_calls
	}

	/// Number of `get_account` calls observed.
	pub fn account_calls(&self) -> usize {
		self.state
			.read()
			.expect("fake Solana RPC lock")
			.get_account_calls
	}

	/// Helper: stores an encoded [`PlanAccount`] owned by `program_id`.
	pub fn set_plan(&self, plan_pda: SolanaAddress, program_id: SolanaAddress, plan: &PlanAccount) {
		self.set_account(
			plan_pda,
			RpcAccount {
				owner: program_id,
				lamports: 5_000_000,
				data: plan.encode().expect("valid test plan"),
				executable: false,
			},
		);
	}

	/// Helper: stores an encoded [`SubscriptionAuthorityAccount`] owned by
	/// `program_id`.
	pub fn set_authority(
		&self,
		authority_pda: SolanaAddress,
		program_id: SolanaAddress,
		authority: &SubscriptionAuthorityAccount,
	) {
		self.set_account(
			authority_pda,
			RpcAccount {
				owner: program_id,
				lamports: 1_628_640,
				data: authority.encode().to_vec(),
				executable: false,
			},
		);
	}

	/// Helper: stores an encoded [`SubscriptionDelegationAccount`] owned by
	/// `program_id`.
	pub fn set_subscription(
		&self,
		subscription_pda: SolanaAddress,
		program_id: SolanaAddress,
		delegation: &SubscriptionDelegationAccount,
	) {
		self.set_account(
			subscription_pda,
			RpcAccount {
				owner: program_id,
				lamports: 2_000_000,
				data: delegation.encode().to_vec(),
				executable: false,
			},
		);
	}

	/// Helper: stores an encoded [`SplTokenAccountSummary`] owned by
	/// `token_program`.
	pub fn set_token_account(
		&self,
		ata: SolanaAddress,
		token_program: SolanaAddress,
		token: &SplTokenAccountSummary,
	) {
		self.set_account(
			ata,
			RpcAccount {
				owner: token_program,
				lamports: 2_039_280,
				data: token.encode().to_vec(),
				executable: false,
			},
		);
	}

	fn take_failure(guard: &mut FakeSolanaState) -> Result<(), SolanaRpcError> {
		if let Some(error) = guard.fail_next.take() {
			return Err(error);
		}
		if let Some(error) = guard.fail_all.clone() {
			return Err(error);
		}
		Ok(())
	}
}

impl SolanaRpc for FakeSolanaRpc {
	fn finalized_blockhash<'a>(&'a self, hash: &'a str, min_slot: u64) -> Call<'a, (bool, u64)> {
		let valid = self.state.read().expect("fake Solana RPC lock").blockhash == hash;
		Box::pin(async move { Ok((valid, min_slot.max(1))) })
	}

	fn signature_absent_since<'a>(
		&'a self,
		signature: &'a str,
		_first_slot: u64,
		_expired_slot: u64,
	) -> Call<'a, bool> {
		let absent = !self
			.state
			.read()
			.expect("fake Solana RPC lock")
			.finalized
			.contains_key(signature);
		Box::pin(async move { Ok(absent) })
	}

	fn get_finalized_transaction<'a>(
		&'a self,
		signature: &'a str,
	) -> Call<'a, Option<FinalizedTransaction>> {
		let mut state = self.state.write().expect("fake Solana RPC lock");
		let result =
			Self::take_failure(&mut state).map(|()| state.finalized.get(signature).cloned());
		Box::pin(async move { result })
	}

	fn get_account<'a>(&'a self, address: &'a SolanaAddress) -> Call<'a, Option<RpcAccount>> {
		let result = {
			let mut guard = self.state.write().expect("fake Solana RPC lock");
			guard.get_account_calls += 1;
			Self::take_failure(&mut guard).map(|()| guard.accounts.get(address).cloned())
		};
		Box::pin(async move { result })
	}

	fn get_multiple_accounts<'a>(
		&'a self,
		addresses: &'a [SolanaAddress],
	) -> Call<'a, Vec<Option<RpcAccount>>> {
		if addresses.is_empty() {
			return Box::pin(async { Ok(Vec::new()) });
		}
		let result = {
			let mut guard = self.state.write().expect("fake Solana RPC lock");
			let chunks = addresses.len().div_ceil(MAX_MULTIPLE_ACCOUNTS_CHUNK);
			guard.get_multiple_accounts_calls += chunks;
			Self::take_failure(&mut guard).map(|()| {
				addresses
					.iter()
					.map(|addr| guard.accounts.get(addr).cloned())
					.collect()
			})
		};
		Box::pin(async move { result })
	}

	fn get_latest_blockhash(&self) -> Call<'_, String> {
		let result = {
			let mut guard = self.state.write().expect("fake Solana RPC lock");
			Self::take_failure(&mut guard).map(|()| guard.blockhash.clone())
		};
		Box::pin(async move { result })
	}

	fn send_transaction<'a>(&'a self, tx_base64: &'a str) -> Call<'a, String> {
		let result = {
			let mut guard = self.state.write().expect("fake Solana RPC lock");
			Self::take_failure(&mut guard).map(|()| {
				guard.submitted_transactions.push(tx_base64.to_owned());
				let index = guard.submitted_transactions.len() as u8;
				base58::encode(&[index.max(1); 64])
			})
		};
		Box::pin(async move { result })
	}
}

// ---------------------------------------------------------------------------
// Configuration & Verification / Preparation API
// ---------------------------------------------------------------------------

/// Configured on-chain Solana Subscriptions plan pinned by the operator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SolanaPlanSpec {
	pub plan_id: u64,
	pub plan_pda: SolanaAddress,
	pub amount: u64,
	pub period_hours: u64,
	pub created_at: i64,
}

impl SolanaPlanSpec {
	/// The immutable [`PlanTerms`] expected on chain for this plan.
	pub const fn terms(&self) -> PlanTerms {
		PlanTerms {
			amount: self.amount,
			period_hours: self.period_hours,
			created_at: self.created_at,
		}
	}
}

/// An operator-supplied exact price for a specific catalogue currency and mint.
#[derive(Clone, Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CollectionRate {
	pub currency: crate::pricing::Currency,
	pub mint: SolanaAddress,
	pub atomic_per_minor: std::num::NonZeroU64,
}

impl std::str::FromStr for CollectionRate {
	type Err = serde_json::Error;

	fn from_str(raw: &str) -> Result<Self, Self::Err> {
		serde_json::from_str(raw)
	}
}

/// Control-plane configuration for Solana Subscriptions billing.
#[derive(Clone, Debug)]
pub struct SolanaPaymentsConfig {
	/// JSON-RPC transport (typically [`HttpSolanaRpc`] or [`FakeSolanaRpc`]).
	pub rpc: SharedSolanaRpc,
	/// Sanitized public RPC URL handed to wallets/CLIs (never contains API
	/// keys).
	pub rpc_url_public: String,
	/// Cluster label such as `mainnet-beta`, `devnet`, or `localnet`.
	pub cluster: String,
	/// Subscriptions program address
	/// (`De1egAFMkMWZSN5rYXRj9CAdheBamobVNubTsi9avR44` by default).
	pub program_id: SolanaAddress,
	/// Merchant wallet that owns the configured plans.
	pub merchant: SolanaAddress,
	/// Billing SPL token mint (for example USDC).
	pub mint: SolanaAddress,
	/// Token program owning `mint` and subscriber ATAs (SPL Token or
	/// Token-2022).
	pub token_program: SolanaAddress,
	/// Configured paid plans keyed by cloud plan slug (for example `"pro"`).
	pub plans: BTreeMap<String, SolanaPlanSpec>,
	/// Whether paid Solana organisations may raise their monthly spend cap
	/// above the base plan cap and accrue metered overages for operator pull
	/// collection (`LEPTOSKIT_CLOUD_SOLANA_OVERAGES=true`, default `false`).
	pub allow_overages: bool,
	/// Collection requires a matching configured rate, including for base
	/// payments.
	pub collection_rate: Option<CollectionRate>,
}

impl SolanaPaymentsConfig {
	/// Environment variable enabling metered overages for Solana-billed
	/// organisations.
	pub const OVERAGES_ENV: &str = "LEPTOSKIT_CLOUD_SOLANA_OVERAGES";

	/// Whether metered overages are enabled for paid Solana organisations.
	#[must_use]
	pub const fn allows_overages(&self) -> bool {
		self.allow_overages
	}

	/// Looks up a configured plan by slug.
	pub fn plan_spec(&self, slug: &str) -> Option<&SolanaPlanSpec> {
		self.plans.get(slug)
	}

	/// Looks up the plan slug matching an on-chain `plan_pda`.
	pub fn plan_slug_for_pda(&self, plan_pda: &SolanaAddress) -> Option<&str> {
		self.plans
			.iter()
			.find(|(_, spec)| &spec.plan_pda == plan_pda)
			.map(|(slug, _)| slug.as_str())
	}

	/// Secrets held by the RPC client that must be redacted from logs.
	pub fn secrets(&self) -> Vec<String> {
		self.rpc.secrets()
	}
}

/// Why preparing or verifying a Solana subscription failed.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SolanaBillingError {
	/// The requested plan slug has no configured Solana plan.
	#[error("plan `{0}` is not configured for Solana subscriptions")]
	PlanNotConfigured(String),
	/// The configured `plan_pda` does not match `find_plan(program_id,
	/// merchant, plan_id)`.
	#[error("configured plan PDA does not match canonical derivation")]
	PlanPdaMismatch,
	/// The `Plan` account does not exist on chain.
	#[error("Solana plan account `{0}` does not exist on chain")]
	PlanNotFoundOnChain(SolanaAddress),
	/// The `Plan` account is not owned by the configured Subscriptions program.
	#[error("Solana plan account is not owned by the Subscriptions program")]
	PlanInvalidOwner,
	/// The `Plan` account's `owner` field does not match the configured
	/// merchant.
	#[error("Solana plan owner does not match configured merchant")]
	PlanOwnerMismatch,
	/// The `Plan` account is sunset (for new signups) or has passed its
	/// `end_ts`.
	#[error("Solana plan is not active")]
	PlanInactive,
	/// The `Plan` account's mint or `plan_id` does not match configuration.
	#[error("Solana plan mint or ID does not match configuration")]
	PlanMintMismatch,
	/// The on-chain `PlanTerms` disagree with the expected configuration or
	/// plan.
	#[error("Solana plan terms do not match expected values")]
	PlanTermsMismatch,
	/// The subscriber's `SubscriptionAuthority` account does not exist on
	/// chain.
	#[error("subscription authority `{0}` does not exist on chain")]
	AuthorityNotFoundOnChain(SolanaAddress),
	/// The `SubscriptionAuthority` account is not owned by the Subscriptions
	/// program.
	#[error("subscription authority account is not owned by the Subscriptions program")]
	AuthorityInvalidOwner,
	/// The `SubscriptionAuthority` account's `user` or `token_mint` disagreed.
	#[error("subscription authority user or mint does not match")]
	AuthorityMismatch,
	/// The `SubscriptionDelegation` account does not exist on chain.
	#[error("subscription delegation `{0}` does not exist on chain")]
	SubscriptionNotFoundOnChain(SolanaAddress),
	/// The subscriber already has an on-chain subscription to this plan.
	#[error("subscription delegation `{0}` already exists on chain")]
	SubscriptionAlreadyExists(SolanaAddress),
	/// The `SubscriptionDelegation` account is not owned by the Subscriptions
	/// program.
	#[error("subscription delegation is not owned by the Subscriptions program")]
	SubscriptionInvalidOwner,
	/// The subscription's `delegator` does not match the expected subscriber
	/// wallet.
	#[error("subscription delegator does not match subscriber")]
	SubscriptionDelegatorMismatch,
	/// The subscription's `delegatee` does not match the expected `plan_pda`.
	#[error("subscription delegatee does not match plan PDA")]
	SubscriptionPlanMismatch,
	/// The subscription's `init_id` does not match the subscriber's current
	/// `SubscriptionAuthority`.
	#[error("subscription authority was closed or re-initialized (stale init_id)")]
	SubscriptionStaleAuthority,
	/// The subscription has passed its `expires_at_ts` timestamp.
	#[error("subscription has expired")]
	SubscriptionExpired,
	/// `prepare_cancel` was called on a subscription that is already cancelled.
	#[error("subscription is already cancelled")]
	SubscriptionAlreadyCancelled,
	/// `prepare_resume` was called on a subscription that is not cancelled.
	#[error("subscription is not cancelled")]
	SubscriptionNotCancelled,
	/// The subscriber's associated token account does not exist on chain.
	#[error("subscriber token account `{0}` does not exist on chain")]
	TokenAccountNotFound(SolanaAddress),
	/// The subscriber's token account is not owned by the configured token
	/// program.
	#[error("subscriber token account is not owned by the configured token program")]
	TokenAccountInvalidOwner,
	/// The subscriber's token account is frozen or uninitialized.
	#[error("subscriber token account is not initialized or is frozen")]
	TokenAccountNotInitialized,
	/// The subscriber's token account belongs to a different owner or mint.
	#[error("subscriber token account owner or mint does not match")]
	TokenAccountMismatch,
	/// The subscriber's token account delegate is not the
	/// `SubscriptionAuthority` PDA.
	#[error("subscriber token account delegate is not the subscription authority")]
	TokenDelegateMismatch,
	/// The subscriber's token account delegated allowance is below one billing
	/// period.
	#[error(
		"delegated token allowance ({available}) is less than required plan amount ({required})"
	)]
	InsufficientDelegatedAllowance { required: u64, available: u64 },
	/// Binary decoding, PDA derivation, or schedule arithmetic failed.
	#[error(transparent)]
	Wire(#[from] SolanaError),
	/// Underlying JSON-RPC transport failed.
	#[error(transparent)]
	Rpc(#[from] SolanaRpcError),
}

/// Verified active on-chain subscription returned by [`verify_subscription`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedSolanaSubscription {
	pub plan_slug: String,
	pub plan_pda: SolanaAddress,
	pub subscription_pda: SolanaAddress,
	pub subscription_authority_pda: SolanaAddress,
	pub subscriber: SolanaAddress,
	pub subscriber_ata: SolanaAddress,
	pub terms: PlanTerms,
	pub amount_pulled_in_period: u64,
	pub current_period_start: Timestamp,
	pub period_end: Timestamp,
	pub cancel_at_period_end: bool,
	pub status: SubscriptionStatus,
	pub token_balance: u64,
	pub delegated_amount: u64,
	pub authority_init_id: i64,
}

/// Why an otherwise-active on-chain subscription cannot currently be pulled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SolanaCollectabilityIssue {
	MissingTokenAccount,
	InvalidTokenAccountOwner,
	InvalidTokenAccountData,
	TokenAccountNotInitialized,
	TokenAccountOwnerOrMintMismatch,
	DelegateMismatch,
	InsufficientDelegatedAllowance { required: u64, available: u64 },
}

/// Why a synced on-chain subscription is no longer active.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SolanaInactiveReason {
	PlanMissing,
	PlanInvalid,
	PlanExpired,
	AuthorityMissing,
	AuthorityInvalid,
	SubscriptionMissing,
	SubscriptionInvalid,
	StaleAuthority,
	TermsMismatch,
	SubscriptionExpired,
}

/// Detailed on-chain status discovered during [`sync_subscriptions_batch`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SolanaSyncState {
	/// Active and collectable on chain.
	Active {
		period_end: Timestamp,
		cancel_at_period_end: bool,
		token_balance: u64,
		delegated_amount: u64,
	},
	/// Subscription PDA is active, but the subscriber's token account cannot
	/// currently be pulled (for example delegate revoked, frozen, or closed).
	CollectabilityIssue {
		reason: SolanaCollectabilityIssue,
		period_end: Timestamp,
		cancel_at_period_end: bool,
	},
	/// Subscription is terminal (missing, expired, stale authority, or closed
	/// plan).
	Canceled { reason: SolanaInactiveReason },
}

impl SolanaSyncState {
	/// Maps this on-chain state to the cloud's unified [`SubscriptionStatus`].
	pub const fn subscription_status(self) -> SubscriptionStatus {
		match self {
			Self::Active { .. } => SubscriptionStatus::Active,
			Self::CollectabilityIssue { .. } => SubscriptionStatus::PastDue,
			Self::Canceled { .. } => SubscriptionStatus::Canceled,
		}
	}

	/// Period end timestamp, when the subscription still has an active window.
	pub const fn period_end(self) -> Option<Timestamp> {
		match self {
			Self::Active { period_end, .. } | Self::CollectabilityIssue { period_end, .. } => {
				Some(period_end)
			}
			Self::Canceled { .. } => None,
		}
	}

	/// Whether the subscription is scheduled to end at `period_end`.
	pub const fn cancel_at_period_end(self) -> bool {
		match self {
			Self::Active {
				cancel_at_period_end,
				..
			}
			| Self::CollectabilityIssue {
				cancel_at_period_end,
				..
			} => cancel_at_period_end,
			Self::Canceled { .. } => false,
		}
	}
}

/// Live on-chain status of one organisation's subscription from
/// [`sync_subscriptions_batch`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SyncedSolanaSubscription {
	pub organization_id: Uuid,
	pub subscriber: SolanaAddress,
	pub plan_pda: SolanaAddress,
	pub subscription_pda: SolanaAddress,
	pub status: SubscriptionStatus,
	pub period_end: Option<Timestamp>,
	pub cancel_at_period_end: bool,
	pub state: SolanaSyncState,
}

fn timestamp_from_unix(seconds: i64) -> Result<Timestamp, SolanaBillingError> {
	chrono::DateTime::from_timestamp(seconds, 0)
		.ok_or(SolanaBillingError::Wire(SolanaError::ArithmeticOverflow))
}

fn validate_plan_for_config(
	config: &SolanaPaymentsConfig,
	plan_spec: &SolanaPlanSpec,
	account: Option<&RpcAccount>,
	now_ts: i64,
	require_active_status: bool,
) -> Result<PlanAccount, SolanaBillingError> {
	let raw = account.ok_or(SolanaBillingError::PlanNotFoundOnChain(plan_spec.plan_pda))?;
	if raw.owner != config.program_id {
		return Err(SolanaBillingError::PlanInvalidOwner);
	}
	let plan = PlanAccount::decode(&raw.data)?;
	if plan.owner != config.merchant {
		return Err(SolanaBillingError::PlanOwnerMismatch);
	}
	if plan.data.plan_id != plan_spec.plan_id || plan.data.mint != config.mint {
		return Err(SolanaBillingError::PlanMintMismatch);
	}
	if check_plan_terms(&plan.data.terms, &plan_spec.terms()).is_err() {
		return Err(SolanaBillingError::PlanTermsMismatch);
	}
	if require_active_status && plan.status != PlanStatus::Active {
		return Err(SolanaBillingError::PlanInactive);
	}
	if is_expired(plan.data.end_ts, now_ts) {
		return Err(SolanaBillingError::PlanInactive);
	}
	Ok(plan)
}

fn validate_authority_account(
	config: &SolanaPaymentsConfig,
	authority_pda: SolanaAddress,
	subscriber: &SolanaAddress,
	account: Option<&RpcAccount>,
) -> Result<SubscriptionAuthorityAccount, SolanaBillingError> {
	let raw = account.ok_or(SolanaBillingError::AuthorityNotFoundOnChain(authority_pda))?;
	if raw.owner != config.program_id {
		return Err(SolanaBillingError::AuthorityInvalidOwner);
	}
	let authority = SubscriptionAuthorityAccount::decode(&raw.data)?;
	if authority.user != *subscriber || authority.token_mint != config.mint {
		return Err(SolanaBillingError::AuthorityMismatch);
	}
	Ok(authority)
}

fn validate_token_account(
	config: &SolanaPaymentsConfig,
	subscriber: &SolanaAddress,
	ata_address: SolanaAddress,
	authority_pda: &SolanaAddress,
	min_allowance: u64,
	account: Option<&RpcAccount>,
) -> Result<SplTokenAccountSummary, SolanaBillingError> {
	let raw = account.ok_or(SolanaBillingError::TokenAccountNotFound(ata_address))?;
	if raw.owner != config.token_program {
		return Err(SolanaBillingError::TokenAccountInvalidOwner);
	}
	let token = SplTokenAccountSummary::decode(&raw.data)?;
	if token.state != SplTokenAccountState::Initialized {
		return Err(SolanaBillingError::TokenAccountNotInitialized);
	}
	if token.owner != *subscriber || token.mint != config.mint {
		return Err(SolanaBillingError::TokenAccountMismatch);
	}
	if token.delegate != Some(*authority_pda) {
		return Err(SolanaBillingError::TokenDelegateMismatch);
	}
	if token.delegated_amount < min_allowance {
		return Err(SolanaBillingError::InsufficientDelegatedAllowance {
			required: min_allowance,
			available: token.delegated_amount,
		});
	}
	Ok(token)
}

fn compute_period_end(
	delegation: &SubscriptionDelegationAccount,
	plan_end_ts: i64,
	now_ts: i64,
) -> Result<i64, SolanaBillingError> {
	if delegation.expires_at_ts != 0 {
		return Ok(delegation.expires_at_ts);
	}
	let period_len = period_seconds(delegation.terms.period_hours)?;
	let allowance = RecurringAllowance {
		period_start: delegation.current_period_start_ts,
		pulled: delegation.amount_pulled_in_period,
		amount_per_period: delegation.terms.amount,
		period_seconds: period_len as u64,
		expiry: delegation.expires_at_ts,
	};
	let mut end = allowance.current_period_end(now_ts)?;
	if plan_end_ts != 0 {
		end = end.min(plan_end_ts);
	}
	Ok(end)
}

/// Inspects live on-chain state and prepares the exact ordered instruction list
/// for `subscriber` to subscribe to `plan_slug`.
///
/// Prepends an idempotent ATA create when `subscriber`'s token account is
/// missing, and prepends `InitSubscriptionAuthority` (passing
/// [`UNKNOWN_INIT_ID`] to `Subscribe` for same-slot co-initialization) when
/// the subscriber's `SubscriptionAuthority` does not exist yet.
pub async fn prepare_subscription(
	config: &SolanaPaymentsConfig,
	plan_slug: &str,
	subscriber: &SolanaAddress,
	payer: Option<SolanaAddress>,
	now: Timestamp,
) -> Result<PreparedSolanaSubscription, SolanaBillingError> {
	let plan_spec = config
		.plan_spec(plan_slug)
		.ok_or_else(|| SolanaBillingError::PlanNotConfigured(plan_slug.to_owned()))?;
	let derived_plan = find_plan(&config.program_id, &config.merchant, plan_spec.plan_id)
		.ok_or(SolanaError::NoViableBump)?;
	if derived_plan.address != plan_spec.plan_pda {
		return Err(SolanaBillingError::PlanPdaMismatch);
	}

	let authority_pda = find_subscription_authority(&config.program_id, subscriber, &config.mint)
		.ok_or(SolanaError::NoViableBump)?
		.address;
	let subscription_pda =
		find_subscription_delegation(&config.program_id, &plan_spec.plan_pda, subscriber)
			.ok_or(SolanaError::NoViableBump)?
			.address;
	let subscriber_ata =
		find_associated_token_address(subscriber, &config.mint, &config.token_program)
			.ok_or(SolanaError::NoViableBump)?
			.address;

	let accounts = config
		.rpc
		.get_multiple_accounts(&[
			plan_spec.plan_pda,
			authority_pda,
			subscription_pda,
			subscriber_ata,
		])
		.await?;
	if accounts.len() != 4 {
		return Err(SolanaRpcError::InvalidResponse.into());
	}

	let plan = validate_plan_for_config(
		config,
		plan_spec,
		accounts[0].as_ref(),
		now.timestamp(),
		true,
	)?;

	if accounts[2]
		.as_ref()
		.is_some_and(|existing| existing.owner == config.program_id && !existing.data.is_empty())
	{
		return Err(SolanaBillingError::SubscriptionAlreadyExists(
			subscription_pda,
		));
	}

	let mut instructions = Vec::with_capacity(3);
	let fee_payer = payer.unwrap_or(*subscriber);

	let needs_ata_create = match accounts[3].as_ref() {
		None => {
			instructions.push(create_associated_token_account_idempotent_ix(
				&fee_payer,
				subscriber,
				&config.mint,
				&config.token_program,
			)?);
			true
		}
		Some(raw) => {
			if raw.owner != config.token_program {
				return Err(SolanaBillingError::TokenAccountInvalidOwner);
			}
			let token = SplTokenAccountSummary::decode(&raw.data)?;
			if token.state != SplTokenAccountState::Initialized {
				return Err(SolanaBillingError::TokenAccountNotInitialized);
			}
			if token.owner != *subscriber || token.mint != config.mint {
				return Err(SolanaBillingError::TokenAccountMismatch);
			}
			false
		}
	};

	let (needs_authority_init, expected_init_id) = if accounts[1].is_none() {
		instructions.push(init_subscription_authority_ix(
			&config.program_id,
			subscriber,
			&config.mint,
			&subscriber_ata,
			&config.token_program,
			payer,
		)?);
		(true, UNKNOWN_INIT_ID)
	} else {
		let authority =
			validate_authority_account(config, authority_pda, subscriber, accounts[1].as_ref())?;
		(false, authority.init_id)
	};

	let subscribe_data = SubscribeData {
		plan_id: plan_spec.plan_id,
		plan_bump: derived_plan.bump,
		expected_mint: config.mint,
		expected_amount: plan.data.terms.amount,
		expected_period_hours: plan.data.terms.period_hours,
		expected_created_at: plan.data.terms.created_at,
		expected_subscription_authority_init_id: expected_init_id,
	};
	instructions.push(subscribe_ix(
		&config.program_id,
		subscriber,
		&config.merchant,
		&plan_spec.plan_pda,
		&authority_pda,
		&subscribe_data,
		payer,
	)?);

	let recent_blockhash = config.rpc.get_latest_blockhash().await?;

	Ok(PreparedSolanaSubscription {
		cluster: config.cluster.clone(),
		rpc_url: config.rpc_url_public.clone(),
		program_id: config.program_id.to_string(),
		plan_slug: plan_slug.to_owned(),
		plan_pda: plan_spec.plan_pda.to_string(),
		subscription_pda: subscription_pda.to_string(),
		subscription_authority_pda: authority_pda.to_string(),
		subscriber_ata: subscriber_ata.to_string(),
		mint: config.mint.to_string(),
		amount: plan.data.terms.amount,
		period_hours: plan.data.terms.period_hours,
		recent_blockhash,
		needs_ata_create,
		needs_authority_init,
		instructions,
	})
}

/// Strictly verifies an on-chain subscription for `subscriber` on `plan_slug`
/// in a single batched `getMultipleAccounts` RPC round-trip.
///
/// Checks:
/// 1. `Plan` PDA derivation, program owner, merchant owner, mint, `plan_id`,
///    configured `PlanTerms`, and non-expiry.
/// 2. `SubscriptionAuthority` PDA owner, discriminator, user, and mint.
/// 3. `SubscriptionDelegation` PDA owner, discriminator (`4`), `delegator ==
///    subscriber`, `delegatee == plan_pda`, `init_id == authority.init_id`,
///    `terms == plan.data.terms`, and `!is_expired(expires_at_ts, now)`.
/// 4. Subscriber ATA owner == `token_program`, `state == Initialized`, `owner
///    == subscriber`, `mint == config.mint`, `delegate == Some(authority_pda)`,
///    and `delegated_amount >= terms.amount`.
pub async fn verify_subscription(
	config: &SolanaPaymentsConfig,
	plan_slug: &str,
	subscriber: &SolanaAddress,
	now: Timestamp,
) -> Result<VerifiedSolanaSubscription, SolanaBillingError> {
	let plan_spec = config
		.plan_spec(plan_slug)
		.ok_or_else(|| SolanaBillingError::PlanNotConfigured(plan_slug.to_owned()))?;
	let derived_plan = find_plan(&config.program_id, &config.merchant, plan_spec.plan_id)
		.ok_or(SolanaError::NoViableBump)?;
	if derived_plan.address != plan_spec.plan_pda {
		return Err(SolanaBillingError::PlanPdaMismatch);
	}

	let authority_pda = find_subscription_authority(&config.program_id, subscriber, &config.mint)
		.ok_or(SolanaError::NoViableBump)?
		.address;
	let subscription_pda =
		find_subscription_delegation(&config.program_id, &plan_spec.plan_pda, subscriber)
			.ok_or(SolanaError::NoViableBump)?
			.address;
	let subscriber_ata =
		find_associated_token_address(subscriber, &config.mint, &config.token_program)
			.ok_or(SolanaError::NoViableBump)?
			.address;

	let accounts = config
		.rpc
		.get_multiple_accounts(&[
			plan_spec.plan_pda,
			authority_pda,
			subscription_pda,
			subscriber_ata,
		])
		.await?;
	if accounts.len() != 4 {
		return Err(SolanaRpcError::InvalidResponse.into());
	}

	let now_ts = now.timestamp();
	// Existing subscribers on a Sunset plan remain valid until
	// `plan.data.end_ts`.
	let plan = validate_plan_for_config(config, plan_spec, accounts[0].as_ref(), now_ts, false)?;
	let authority =
		validate_authority_account(config, authority_pda, subscriber, accounts[1].as_ref())?;

	let raw_sub = accounts[2]
		.as_ref()
		.ok_or(SolanaBillingError::SubscriptionNotFoundOnChain(
			subscription_pda,
		))?;
	if raw_sub.owner != config.program_id {
		return Err(SolanaBillingError::SubscriptionInvalidOwner);
	}
	let delegation = SubscriptionDelegationAccount::decode(&raw_sub.data)?;
	if delegation.header.delegator != *subscriber {
		return Err(SolanaBillingError::SubscriptionDelegatorMismatch);
	}
	if delegation.header.delegatee != plan_spec.plan_pda {
		return Err(SolanaBillingError::SubscriptionPlanMismatch);
	}
	if delegation.header.init_id != authority.init_id {
		return Err(SolanaBillingError::SubscriptionStaleAuthority);
	}
	if check_plan_terms(&delegation.terms, &plan.data.terms).is_err() {
		return Err(SolanaBillingError::PlanTermsMismatch);
	}
	if is_expired(delegation.expires_at_ts, now_ts) {
		return Err(SolanaBillingError::SubscriptionExpired);
	}

	let token = validate_token_account(
		config,
		subscriber,
		subscriber_ata,
		&authority_pda,
		delegation.terms.amount,
		accounts[3].as_ref(),
	)?;

	let period_end_ts = compute_period_end(&delegation, plan.data.end_ts, now_ts)?;
	let current_period_start = timestamp_from_unix(delegation.current_period_start_ts)?;
	let period_end = timestamp_from_unix(period_end_ts)?;

	Ok(VerifiedSolanaSubscription {
		plan_slug: plan_slug.to_owned(),
		plan_pda: plan_spec.plan_pda,
		subscription_pda,
		subscription_authority_pda: authority_pda,
		subscriber: *subscriber,
		subscriber_ata,
		terms: delegation.terms,
		amount_pulled_in_period: delegation.amount_pulled_in_period,
		current_period_start,
		period_end,
		cancel_at_period_end: delegation.expires_at_ts != 0,
		status: SubscriptionStatus::Active,
		token_balance: token.amount,
		delegated_amount: token.delegated_amount,
		authority_init_id: authority.init_id,
	})
}

/// Prepares a `CancelSubscription` transaction after verifying the subscription
/// exists on chain and is not already cancelled.
pub async fn prepare_cancel(
	config: &SolanaPaymentsConfig,
	subscriber: &SolanaAddress,
	plan_pda: &SolanaAddress,
) -> Result<PreparedSolanaAction, SolanaBillingError> {
	let subscription_pda = find_subscription_delegation(&config.program_id, plan_pda, subscriber)
		.ok_or(SolanaError::NoViableBump)?
		.address;
	let raw_sub = config.rpc.get_account(&subscription_pda).await?.ok_or(
		SolanaBillingError::SubscriptionNotFoundOnChain(subscription_pda),
	)?;
	if raw_sub.owner != config.program_id {
		return Err(SolanaBillingError::SubscriptionInvalidOwner);
	}
	let delegation = SubscriptionDelegationAccount::decode(&raw_sub.data)?;
	if delegation.header.delegator != *subscriber {
		return Err(SolanaBillingError::SubscriptionDelegatorMismatch);
	}
	if delegation.header.delegatee != *plan_pda {
		return Err(SolanaBillingError::SubscriptionPlanMismatch);
	}
	if delegation.expires_at_ts != 0 {
		return Err(SolanaBillingError::SubscriptionAlreadyCancelled);
	}

	let ix = cancel_subscription_ix(&config.program_id, subscriber, plan_pda)?;
	let recent_blockhash = config.rpc.get_latest_blockhash().await?;

	Ok(PreparedSolanaAction {
		cluster: config.cluster.clone(),
		rpc_url: config.rpc_url_public.clone(),
		program_id: config.program_id.to_string(),
		plan_pda: plan_pda.to_string(),
		subscription_pda: subscription_pda.to_string(),
		recent_blockhash,
		instructions: vec![ix],
	})
}

/// Prepares a `ResumeSubscription` transaction by reading the live on-chain
/// `expires_at_ts`, verifying the subscription is cancelled, not yet expired,
/// and bound to a non-stale `SubscriptionAuthority` and active plan.
pub async fn prepare_resume(
	config: &SolanaPaymentsConfig,
	subscriber: &SolanaAddress,
	plan_pda: &SolanaAddress,
	now: Timestamp,
) -> Result<PreparedSolanaAction, SolanaBillingError> {
	let authority_pda = find_subscription_authority(&config.program_id, subscriber, &config.mint)
		.ok_or(SolanaError::NoViableBump)?
		.address;
	let subscription_pda = find_subscription_delegation(&config.program_id, plan_pda, subscriber)
		.ok_or(SolanaError::NoViableBump)?
		.address;

	let accounts = config
		.rpc
		.get_multiple_accounts(&[*plan_pda, authority_pda, subscription_pda])
		.await?;
	if accounts.len() != 3 {
		return Err(SolanaRpcError::InvalidResponse.into());
	}

	let now_ts = now.timestamp();
	let raw_plan = accounts[0]
		.as_ref()
		.ok_or(SolanaBillingError::PlanNotFoundOnChain(*plan_pda))?;
	if raw_plan.owner != config.program_id {
		return Err(SolanaBillingError::PlanInvalidOwner);
	}
	let plan = PlanAccount::decode(&raw_plan.data)?;
	if plan.data.mint != config.mint {
		return Err(SolanaBillingError::PlanMintMismatch);
	}
	if is_expired(plan.data.end_ts, now_ts) {
		return Err(SolanaBillingError::PlanInactive);
	}

	let authority =
		validate_authority_account(config, authority_pda, subscriber, accounts[1].as_ref())?;

	let raw_sub = accounts[2]
		.as_ref()
		.ok_or(SolanaBillingError::SubscriptionNotFoundOnChain(
			subscription_pda,
		))?;
	if raw_sub.owner != config.program_id {
		return Err(SolanaBillingError::SubscriptionInvalidOwner);
	}
	let delegation = SubscriptionDelegationAccount::decode(&raw_sub.data)?;
	if delegation.header.delegator != *subscriber {
		return Err(SolanaBillingError::SubscriptionDelegatorMismatch);
	}
	if delegation.header.delegatee != *plan_pda {
		return Err(SolanaBillingError::SubscriptionPlanMismatch);
	}
	if delegation.header.init_id != authority.init_id {
		return Err(SolanaBillingError::SubscriptionStaleAuthority);
	}
	if check_plan_terms(&delegation.terms, &plan.data.terms).is_err() {
		return Err(SolanaBillingError::PlanTermsMismatch);
	}
	if delegation.expires_at_ts == 0 {
		return Err(SolanaBillingError::SubscriptionNotCancelled);
	}
	if is_expired(delegation.expires_at_ts, now_ts) {
		return Err(SolanaBillingError::SubscriptionExpired);
	}

	let ix = resume_subscription_ix(
		&config.program_id,
		subscriber,
		plan_pda,
		&authority_pda,
		delegation.expires_at_ts,
	)?;
	let recent_blockhash = config.rpc.get_latest_blockhash().await?;

	Ok(PreparedSolanaAction {
		cluster: config.cluster.clone(),
		rpc_url: config.rpc_url_public.clone(),
		program_id: config.program_id.to_string(),
		plan_pda: plan_pda.to_string(),
		subscription_pda: subscription_pda.to_string(),
		recent_blockhash,
		instructions: vec![ix],
	})
}

struct SyncTarget {
	organization_id: Uuid,
	subscriber: SolanaAddress,
	plan_pda: SolanaAddress,
	authority_pda: SolanaAddress,
	subscription_pda: SolanaAddress,
	subscriber_ata: SolanaAddress,
}

fn evaluate_synced_item(
	config: &SolanaPaymentsConfig,
	accounts: &BTreeMap<SolanaAddress, RpcAccount>,
	target: &SyncTarget,
	now_ts: i64,
) -> SolanaSyncState {
	let Some(raw_plan) = accounts.get(&target.plan_pda) else {
		return SolanaSyncState::Canceled {
			reason: SolanaInactiveReason::PlanMissing,
		};
	};
	if raw_plan.owner != config.program_id {
		return SolanaSyncState::Canceled {
			reason: SolanaInactiveReason::PlanInvalid,
		};
	}
	let Ok(plan) = PlanAccount::decode(&raw_plan.data) else {
		return SolanaSyncState::Canceled {
			reason: SolanaInactiveReason::PlanInvalid,
		};
	};
	if plan.owner != config.merchant || plan.data.mint != config.mint {
		return SolanaSyncState::Canceled {
			reason: SolanaInactiveReason::PlanInvalid,
		};
	}
	if is_expired(plan.data.end_ts, now_ts) {
		return SolanaSyncState::Canceled {
			reason: SolanaInactiveReason::PlanExpired,
		};
	}

	let Some(raw_auth) = accounts.get(&target.authority_pda) else {
		return SolanaSyncState::Canceled {
			reason: SolanaInactiveReason::AuthorityMissing,
		};
	};
	if raw_auth.owner != config.program_id {
		return SolanaSyncState::Canceled {
			reason: SolanaInactiveReason::AuthorityInvalid,
		};
	}
	let Ok(authority) = SubscriptionAuthorityAccount::decode(&raw_auth.data) else {
		return SolanaSyncState::Canceled {
			reason: SolanaInactiveReason::AuthorityInvalid,
		};
	};
	if authority.user != target.subscriber || authority.token_mint != config.mint {
		return SolanaSyncState::Canceled {
			reason: SolanaInactiveReason::AuthorityInvalid,
		};
	}

	let Some(raw_sub) = accounts.get(&target.subscription_pda) else {
		return SolanaSyncState::Canceled {
			reason: SolanaInactiveReason::SubscriptionMissing,
		};
	};
	if raw_sub.owner != config.program_id {
		return SolanaSyncState::Canceled {
			reason: SolanaInactiveReason::SubscriptionInvalid,
		};
	}
	let Ok(delegation) = SubscriptionDelegationAccount::decode(&raw_sub.data) else {
		return SolanaSyncState::Canceled {
			reason: SolanaInactiveReason::SubscriptionInvalid,
		};
	};
	if delegation.header.delegator != target.subscriber
		|| delegation.header.delegatee != target.plan_pda
	{
		return SolanaSyncState::Canceled {
			reason: SolanaInactiveReason::SubscriptionInvalid,
		};
	}
	if delegation.header.init_id != authority.init_id {
		return SolanaSyncState::Canceled {
			reason: SolanaInactiveReason::StaleAuthority,
		};
	}
	if check_plan_terms(&delegation.terms, &plan.data.terms).is_err() {
		return SolanaSyncState::Canceled {
			reason: SolanaInactiveReason::TermsMismatch,
		};
	}
	if is_expired(delegation.expires_at_ts, now_ts) {
		return SolanaSyncState::Canceled {
			reason: SolanaInactiveReason::SubscriptionExpired,
		};
	}

	let Ok(period_end_ts) = compute_period_end(&delegation, plan.data.end_ts, now_ts) else {
		return SolanaSyncState::Canceled {
			reason: SolanaInactiveReason::SubscriptionInvalid,
		};
	};
	let Ok(period_end) = timestamp_from_unix(period_end_ts) else {
		return SolanaSyncState::Canceled {
			reason: SolanaInactiveReason::SubscriptionInvalid,
		};
	};
	let cancel_at_period_end = delegation.expires_at_ts != 0;

	match validate_token_account(
		config,
		&target.subscriber,
		target.subscriber_ata,
		&target.authority_pda,
		delegation.terms.amount,
		accounts.get(&target.subscriber_ata),
	) {
		Ok(token) => {
			SolanaSyncState::Active {
				period_end,
				cancel_at_period_end,
				token_balance: token.amount,
				delegated_amount: token.delegated_amount,
			}
		}
		Err(error) => {
			let reason = match error {
				SolanaBillingError::TokenAccountNotFound(_) => {
					SolanaCollectabilityIssue::MissingTokenAccount
				}
				SolanaBillingError::TokenAccountInvalidOwner => {
					SolanaCollectabilityIssue::InvalidTokenAccountOwner
				}
				SolanaBillingError::TokenAccountNotInitialized => {
					SolanaCollectabilityIssue::TokenAccountNotInitialized
				}
				SolanaBillingError::TokenAccountMismatch => {
					SolanaCollectabilityIssue::TokenAccountOwnerOrMintMismatch
				}
				SolanaBillingError::TokenDelegateMismatch => {
					SolanaCollectabilityIssue::DelegateMismatch
				}
				SolanaBillingError::InsufficientDelegatedAllowance {
					required,
					available,
				} => {
					SolanaCollectabilityIssue::InsufficientDelegatedAllowance {
						required,
						available,
					}
				}
				_ => SolanaCollectabilityIssue::InvalidTokenAccountData,
			};
			SolanaSyncState::CollectabilityIssue {
				reason,
				period_end,
				cancel_at_period_end,
			}
		}
	}
}

/// Batch-syncs live on-chain subscription status for many
/// `(organization_id, subscriber, plan_pda)` entries using deduplicated
/// `getMultipleAccounts` calls.
pub async fn sync_subscriptions_batch(
	config: &SolanaPaymentsConfig,
	delegations: &[(Uuid, SolanaAddress, SolanaAddress)],
	now: Timestamp,
) -> Result<Vec<SyncedSolanaSubscription>, SolanaBillingError> {
	if delegations.is_empty() {
		return Ok(Vec::new());
	}

	let mut targets = Vec::with_capacity(delegations.len());
	let mut unique = BTreeSet::new();

	for &(organization_id, subscriber, plan_pda) in delegations {
		let authority_pda =
			find_subscription_authority(&config.program_id, &subscriber, &config.mint)
				.ok_or(SolanaError::NoViableBump)?
				.address;
		let subscription_pda =
			find_subscription_delegation(&config.program_id, &plan_pda, &subscriber)
				.ok_or(SolanaError::NoViableBump)?
				.address;
		let subscriber_ata =
			find_associated_token_address(&subscriber, &config.mint, &config.token_program)
				.ok_or(SolanaError::NoViableBump)?
				.address;

		unique.insert(plan_pda);
		unique.insert(authority_pda);
		unique.insert(subscription_pda);
		unique.insert(subscriber_ata);

		targets.push(SyncTarget {
			organization_id,
			subscriber,
			plan_pda,
			authority_pda,
			subscription_pda,
			subscriber_ata,
		});
	}

	let addresses: Vec<SolanaAddress> = unique.into_iter().collect();
	let fetched = config.rpc.get_multiple_accounts(&addresses).await?;
	if fetched.len() != addresses.len() {
		return Err(SolanaRpcError::InvalidResponse.into());
	}

	let accounts: BTreeMap<SolanaAddress, RpcAccount> = addresses
		.into_iter()
		.zip(fetched)
		.filter_map(|(addr, maybe)| maybe.map(|account| (addr, account)))
		.collect();

	let now_ts = now.timestamp();
	let mut out = Vec::with_capacity(targets.len());
	for target in targets {
		let state = evaluate_synced_item(config, &accounts, &target, now_ts);
		out.push(SyncedSolanaSubscription {
			organization_id: target.organization_id,
			subscriber: target.subscriber,
			plan_pda: target.plan_pda,
			subscription_pda: target.subscription_pda,
			status: state.subscription_status(),
			period_end: state.period_end(),
			cancel_at_period_end: state.cancel_at_period_end(),
			state,
		});
	}

	Ok(out)
}

/// Checks the single transfer produced by the collection CLI against the
/// configured merchant's plan and the finalized token balance changes.
pub(super) async fn verify_collection(
	rpc: &SharedSolanaRpc,
	reserved: &crate::operator::ReservedSolanaCollection,
	observed_slot: u64,
) -> leptoskit_rpc::Result<()> {
	use leptoskit_rpc::Error;
	let invalid = || {
		Error::invalid("invalid_collection: finalized transfer does not match this subscription")
	};
	let rpc_error = |error| super::subscriptions::map_solana_error(SolanaBillingError::Rpc(error));
	let intent = &reserved.intent;
	let quote = &reserved.quote;
	let signature = &intent.tx_signature;
	let amount = intent.amount_atomic;
	let parse = |address: &str| SolanaAddress::parse(address).map_err(|_| invalid());
	let program_id = parse(&quote.program_id)?;
	let token_program = parse(&quote.token_program)?;
	let mint = parse(&quote.mint)?;
	let plan_pda = parse(&quote.plan_pda)?;
	let subscriber = parse(&quote.subscriber)?;
	let treasury = parse(&quote.treasury)?;
	let tx = rpc
		.get_finalized_transaction(signature)
		.await
		.map_err(rpc_error)?
		.ok_or_else(|| Error::conflict("collection_not_finalized: transaction is not finalized"))?;
	let data = &tx.transaction;
	let message = &data.message;
	if amount == 0
		|| tx.slot < observed_slot
		|| !tx.meta.err.is_null()
		|| message.recent_blockhash != intent.blockhash
		|| data.signatures.len() != 1
		|| &data.signatures[0] != signature
		|| message.header.num_required_signatures != 1
	{
		return Err(invalid());
	}
	let [instruction] = message.instructions.as_slice() else {
		return Err(invalid());
	};
	let puller = *message.account_keys.first().ok_or_else(invalid)?;
	if !quote.authorized_pullers.contains(&puller.to_string()) {
		return Err(invalid());
	}
	let source = parse(&quote.subscriber_ata)?;
	let destination = parse(&quote.treasury_ata)?;
	let delegation = parse(&quote.delegation_pda)?;
	let authority = parse(&quote.authority_pda)?;
	let expected = crate::solana::transfer_subscription_ix(
		&program_id,
		&delegation,
		&plan_pda,
		&authority,
		&source,
		&destination,
		&puller,
		&mint,
		&token_program,
		&crate::solana::TransferData {
			amount,
			delegator: subscriber,
			mint,
		},
	)
	.map_err(|_| invalid())?;
	let data_bytes = BASE64.decode(expected.data_base64).map_err(|_| invalid())?;
	if message.account_keys.get(instruction.program_id_index) != Some(&program_id)
		|| instruction.data != base58::encode(&data_bytes)
		|| expected.accounts.len() != instruction.accounts.len()
		|| !instruction
			.accounts
			.iter()
			.zip(&expected.accounts)
			.all(|(index, expected)| {
				message
					.account_keys
					.get(*index)
					.is_some_and(|address| address.to_string() == expected.pubkey)
			}) {
		return Err(invalid());
	}
	let balance = |entries: &[TransactionTokenBalance], index, owner| -> Option<u64> {
		let mut matches = entries.iter().filter(|entry| {
			entry.account_index == index
				&& entry.mint == mint
				&& entry.owner == owner
				&& entry.program_id == token_program
		});
		let amount = matches.next()?.ui_token_amount.amount.parse().ok()?;
		matches.next().is_none().then_some(amount)
	};
	let before = &tx.meta.pre_token_balances;
	let after = &tx.meta.post_token_balances;
	let src = instruction.accounts[3];
	let dst = instruction.accounts[4];
	if src == dst
		|| balance(before, src, subscriber)
			.and_then(|v| v.checked_sub(balance(after, src, subscriber)?))
			!= Some(amount)
		|| balance(after, dst, treasury)
			.and_then(|v| v.checked_sub(balance(before, dst, treasury)?))
			!= Some(amount)
	{
		return Err(invalid());
	}
	Ok(())
}

/// Candidate Solana-billed organisation handed to
/// [`inspect_collectible_subscriptions`] for batched on-chain due-pull
/// evaluation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SolanaCollectibleCandidate {
	pub settled: Option<crate::operator::ReservedSolanaCollection>,
	pub currency: String,
	pub monthly_minor: u64,
	pub previous_receipt: Option<Uuid>,
	pub organization_id: Uuid,
	pub organization_slug: String,
	pub plan_slug: String,
	pub subscriber: SolanaAddress,
	pub plan_pda: SolanaAddress,
	pub billing_period: String,
	pub overage_amount_minor: u64,
	pub spend_cap_minor: Option<u64>,
	pub last_pulled_at: Option<Timestamp>,
}

struct DerivedCollectible<'a> {
	candidate: &'a SolanaCollectibleCandidate,
	authority_pda: SolanaAddress,
	subscription_pda: SolanaAddress,
	subscriber_ata: SolanaAddress,
}

/// Inspects live on-chain `Plan`, `SubscriptionAuthority`, and
/// `SubscriptionDelegation` accounts for `candidates` in a single batched
/// `getMultipleAccounts` round-trip and returns every organisation currently
/// due for a recurring pull or carrying pending metered overage minor units.
pub async fn inspect_collectible_subscriptions(
	config: &SolanaPaymentsConfig,
	candidates: &[SolanaCollectibleCandidate],
	now: Timestamp,
) -> Result<Vec<CollectibleSolanaSubscription>, SolanaBillingError> {
	if candidates.is_empty() {
		return Ok(Vec::new());
	}

	let mut derived = Vec::with_capacity(candidates.len());
	let mut unique = BTreeSet::new();

	for candidate in candidates {
		let authority_pda =
			find_subscription_authority(&config.program_id, &candidate.subscriber, &config.mint)
				.ok_or(SolanaError::NoViableBump)?
				.address;
		let subscription_pda = find_subscription_delegation(
			&config.program_id,
			&candidate.plan_pda,
			&candidate.subscriber,
		)
		.ok_or(SolanaError::NoViableBump)?
		.address;
		let subscriber_ata = find_associated_token_address(
			&candidate.subscriber,
			&config.mint,
			&config.token_program,
		)
		.ok_or(SolanaError::NoViableBump)?
		.address;

		unique.insert(candidate.plan_pda);
		unique.insert(authority_pda);
		unique.insert(subscription_pda);
		unique.insert(subscriber_ata);

		derived.push(DerivedCollectible {
			candidate,
			authority_pda,
			subscription_pda,
			subscriber_ata,
		});
	}

	let addresses: Vec<SolanaAddress> = unique.into_iter().collect();
	let fetched = config.rpc.get_multiple_accounts(&addresses).await?;
	if fetched.len() != addresses.len() {
		return Err(SolanaRpcError::InvalidResponse.into());
	}

	let accounts: BTreeMap<SolanaAddress, RpcAccount> = addresses
		.into_iter()
		.zip(fetched)
		.filter_map(|(addr, maybe)| maybe.map(|account| (addr, account)))
		.collect();

	let now_ts = now.timestamp();
	let mut out = Vec::new();
	for item in &derived {
		if let Some(collectible) = evaluate_collectible_candidate(config, &accounts, item, now_ts)?
		{
			out.push(collectible);
		}
	}

	Ok(out)
}

impl SolanaCollectibleCandidate {
	/// Credit our prior base payments at their reserved rate. Remaining pulls
	/// observed on chain are external and count toward the base first.
	fn remaining_base(
		&self,
		config: &SolanaPaymentsConfig,
		rate: &CollectionRate,
		advanced: &RecurringAllowance,
		init_id: i64,
	) -> Option<(u64, u64, u64)> {
		if self.settled.as_ref().is_some_and(|r| {
			r.intent.billing_period == self.billing_period && r.quote.currency != self.currency
		}) {
			return None;
		}
		let settled = self.settled.as_ref().filter(|r| {
			r.quote.period_start == advanced.period_start
				&& r.quote.init_id == init_id
				&& r.quote.subscriber == self.subscriber.to_string()
				&& r.quote.plan_pda == self.plan_pda.to_string()
				&& r.quote.mint == config.mint.to_string()
				&& r.quote.cluster == config.cluster
		});
		let (settled_atomic, settled_base_minor) = if let Some(r) = settled {
			// A different currency cannot value an earlier partial payment.
			if r.quote.currency != self.currency {
				return None;
			}
			(
				r.quote.settled_atomic + r.intent.amount_atomic,
				r.quote.settled_base_minor
					+ (r.intent.amount_atomic / r.quote.atomic_per_minor - r.intent.overage_minor),
			)
		} else {
			(0, 0)
		};
		let external_atomic = advanced.pulled.checked_sub(settled_atomic)?;
		let factor = rate.atomic_per_minor.get();
		let remaining_base_minor = self
			.monthly_minor
			.saturating_sub(settled_base_minor)
			.saturating_sub(external_atomic.div_ceil(factor));
		let base_amount_atomic = remaining_base_minor.checked_mul(factor)?;
		Some((base_amount_atomic, settled_atomic, settled_base_minor))
	}
}

fn evaluate_collectible_candidate(
	config: &SolanaPaymentsConfig,
	accounts: &BTreeMap<SolanaAddress, RpcAccount>,
	item: &DerivedCollectible<'_>,
	now_ts: i64,
) -> Result<Option<CollectibleSolanaSubscription>, SolanaBillingError> {
	let Some(spec) = config
		.plan_spec(&item.candidate.plan_slug)
		.filter(|s| s.plan_pda == item.candidate.plan_pda)
	else {
		return Ok(None);
	};
	let Ok(plan) =
		validate_plan_for_config(config, spec, accounts.get(&spec.plan_pda), now_ts, false)
	else {
		return Ok(None);
	};
	let Some(raw_auth) = accounts.get(&item.authority_pda) else {
		return Ok(None);
	};
	if raw_auth.owner != config.program_id {
		return Ok(None);
	}
	let Ok(authority) = SubscriptionAuthorityAccount::decode(&raw_auth.data) else {
		return Ok(None);
	};
	if authority.user != item.candidate.subscriber || authority.token_mint != config.mint {
		return Ok(None);
	}

	let Some(raw_sub) = accounts.get(&item.subscription_pda) else {
		return Ok(None);
	};
	if raw_sub.owner != config.program_id {
		return Ok(None);
	}
	let Ok(delegation) = SubscriptionDelegationAccount::decode(&raw_sub.data) else {
		return Ok(None);
	};
	if delegation.header.delegator != item.candidate.subscriber
		|| delegation.header.delegatee != item.candidate.plan_pda
		|| delegation.header.init_id != authority.init_id
		|| check_plan_terms(&delegation.terms, &plan.data.terms).is_err()
		|| is_expired(delegation.expires_at_ts, now_ts)
	{
		return Ok(None);
	}

	let Ok(period_len) = period_seconds(delegation.terms.period_hours) else {
		return Ok(None);
	};
	let allowance = RecurringAllowance {
		period_start: delegation.current_period_start_ts,
		pulled: delegation.amount_pulled_in_period,
		amount_per_period: delegation.terms.amount,
		period_seconds: period_len as u64,
		expiry: delegation.expires_at_ts,
	};
	let Ok(advanced) = allowance.advance(now_ts) else {
		return Ok(None);
	};
	let Ok(period_end_ts) = compute_period_end(&delegation, plan.data.end_ts, now_ts) else {
		return Ok(None);
	};

	let remaining_period_allowance = advanced.amount_per_period.saturating_sub(advanced.pulled);
	let Some(rate) = &config.collection_rate else {
		return Ok(None);
	};
	if rate.currency.as_str() != item.candidate.currency
		|| rate.mint != config.mint
		|| now_ts < advanced.period_start
	{
		return Ok(None);
	}
	let Ok(token) = validate_token_account(
		config,
		&item.candidate.subscriber,
		item.subscriber_ata,
		&item.authority_pda,
		1,
		accounts.get(&item.subscriber_ata),
	) else {
		return Ok(None);
	};
	let Some((base_amount_atomic, settled_atomic, settled_base_minor)) = item
		.candidate
		.remaining_base(config, rate, &advanced, authority.init_id)
	else {
		return Ok(None);
	};
	let overage_amount_minor = if config.allow_overages {
		item.candidate.overage_amount_minor
	} else {
		0
	};
	let limit = remaining_period_allowance
		.min(token.delegated_amount)
		.min(token.amount)
		.min(i64::MAX as u64);
	let next_pull_ts = if base_amount_atomic > 0 {
		advanced.period_start
	} else {
		period_end_ts
	};
	let Ok(next_pull_at) = timestamp_from_unix(next_pull_ts) else {
		return Ok(None);
	};

	let treasury = plan.collection_destination();
	let treasury_ata =
		find_associated_token_address(&treasury, &config.mint, &config.token_program)
			.ok_or(SolanaError::NoViableBump)?
			.address;

	let mut quote = CollectibleSolanaSubscription {
		previous_receipt: item.candidate.previous_receipt,
		organization_id: item.candidate.organization_id,
		organization_slug: item.candidate.organization_slug.clone(),
		plan_slug: item.candidate.plan_slug.clone(),
		subscriber: item.candidate.subscriber.to_string(),
		plan_pda: item.candidate.plan_pda.to_string(),
		delegation_pda: item.subscription_pda.to_string(),
		authority_pda: item.authority_pda.to_string(),
		subscriber_ata: item.subscriber_ata.to_string(),
		mint: config.mint.to_string(),
		treasury: treasury.to_string(),
		treasury_ata: treasury_ata.to_string(),
		program_id: config.program_id.to_string(),
		token_program: config.token_program.to_string(),
		rpc_url: config.rpc_url_public.clone(),
		cluster: config.cluster.clone(),
		currency: item.candidate.currency.clone(),
		monthly_minor: item.candidate.monthly_minor,
		atomic_per_minor: rate.atomic_per_minor,
		period_start: advanced.period_start,
		pulled_atomic: advanced.pulled,
		init_id: authority.init_id,
		settled_atomic,
		settled_base_minor,
		period_allowance_atomic: advanced.amount_per_period,
		authorized_pullers: plan
			.data
			.pullers
			.iter()
			.filter(|addr| **addr != system_program_id())
			.map(ToString::to_string)
			.collect(),
		base_amount_atomic,
		overage_amount_minor,
		total_due_atomic: limit,
		spend_cap_minor: item.candidate.spend_cap_minor,
		next_pull_at,
		billing_period: item.candidate.billing_period.clone(),
		last_pulled_at: item.candidate.last_pulled_at,
	};
	quote.total_due_atomic = quote.allocate(limit).0;
	Ok((quote.total_due_atomic > 0).then_some(quote))
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::solana::AccountDiscriminator;
	use crate::solana::DelegationHeader;
	use crate::solana::IX_CANCEL_SUBSCRIPTION;
	use crate::solana::IX_INIT_SUBSCRIPTION_AUTHORITY;
	use crate::solana::IX_RESUME_SUBSCRIPTION;
	use crate::solana::IX_SUBSCRIBE;
	use crate::solana::PlanData;
	use crate::solana::spl_token_program_id;
	use crate::solana::subscriptions_program_id;
	use crate::solana::system_program_id;
	use crate::solana::usdc_devnet_mint;

	fn at(unix: i64) -> Timestamp {
		chrono::DateTime::from_timestamp(unix, 0).expect("valid test timestamp")
	}

	struct TestEnv {
		rpc: Arc<FakeSolanaRpc>,
		config: SolanaPaymentsConfig,
		plan_pda: SolanaAddress,
		plan_bump: u8,
		subscriber: SolanaAddress,
		authority_pda: SolanaAddress,
		authority_bump: u8,
		subscription_pda: SolanaAddress,
		subscription_bump: u8,
		subscriber_ata: SolanaAddress,
	}

	impl TestEnv {
		fn new() -> Self {
			let rpc = Arc::new(FakeSolanaRpc::new());
			let program_id = subscriptions_program_id();
			let merchant = SolanaAddress::from_bytes([10; 32]);
			let mint = usdc_devnet_mint();
			let token_program = spl_token_program_id();
			let plan_id = 1u64;
			let plan = find_plan(&program_id, &merchant, plan_id).unwrap();
			let subscriber = SolanaAddress::from_bytes([20; 32]);
			let authority = find_subscription_authority(&program_id, &subscriber, &mint).unwrap();
			let subscription =
				find_subscription_delegation(&program_id, &plan.address, &subscriber).unwrap();
			let ata = find_associated_token_address(&subscriber, &mint, &token_program).unwrap();

			let mut plans = BTreeMap::new();
			plans.insert(
				"pro".to_owned(),
				SolanaPlanSpec {
					plan_id,
					plan_pda: plan.address,
					amount: 20_000_000,
					period_hours: 720,
					created_at: 1_700_000_000,
				},
			);

			let config = SolanaPaymentsConfig {
				rpc: rpc.clone(),
				rpc_url_public: "https://api.devnet.solana.com".to_owned(),
				cluster: "devnet".to_owned(),
				program_id,
				merchant,
				mint,
				token_program,
				plans,
				allow_overages: false,
				collection_rate: Some(CollectionRate {
					currency: crate::pricing::Currency::parse("usd").unwrap(),
					mint,
					atomic_per_minor: 10.try_into().unwrap(),
				}),
			};

			Self {
				rpc,
				config,
				plan_pda: plan.address,
				plan_bump: plan.bump,
				subscriber,
				authority_pda: authority.address,
				authority_bump: authority.bump,
				subscription_pda: subscription.address,
				subscription_bump: subscription.bump,
				subscriber_ata: ata.address,
			}
		}

		fn plan_account(&self, status: PlanStatus, end_ts: i64) -> PlanAccount {
			let spec = self.config.plan_spec("pro").unwrap();
			PlanAccount {
				discriminator: AccountDiscriminator::Plan.as_u8(),
				owner: self.config.merchant,
				bump: self.plan_bump,
				status,
				data: PlanData {
					plan_id: spec.plan_id,
					mint: self.config.mint,
					terms: spec.terms(),
					end_ts,
					destinations: [
						self.config.merchant,
						system_program_id(),
						system_program_id(),
						system_program_id(),
					],
					pullers: [
						self.config.merchant,
						system_program_id(),
						system_program_id(),
						system_program_id(),
					],
					metadata_uri: "https://leptoskit.dev/plans/pro.json".to_owned(),
				},
			}
		}

		fn authority_account(&self, init_id: i64) -> SubscriptionAuthorityAccount {
			SubscriptionAuthorityAccount {
				discriminator: AccountDiscriminator::SubscriptionAuthority.as_u8(),
				user: self.subscriber,
				token_mint: self.config.mint,
				payer: self.subscriber,
				bump: self.authority_bump,
				init_id,
			}
		}

		fn subscription_account(
			&self,
			init_id: i64,
			period_start: i64,
			expires_at_ts: i64,
		) -> SubscriptionDelegationAccount {
			let spec = self.config.plan_spec("pro").unwrap();
			SubscriptionDelegationAccount {
				header: DelegationHeader {
					discriminator: AccountDiscriminator::SubscriptionDelegation.as_u8(),
					version: 1,
					bump: self.subscription_bump,
					delegator: self.subscriber,
					delegatee: self.plan_pda,
					payer: self.subscriber,
					init_id,
				},
				terms: spec.terms(),
				amount_pulled_in_period: 20_000_000,
				current_period_start_ts: period_start,
				expires_at_ts,
			}
		}

		fn token_account(
			&self,
			delegate: Option<SolanaAddress>,
			delegated_amount: u64,
		) -> SplTokenAccountSummary {
			SplTokenAccountSummary {
				mint: self.config.mint,
				owner: self.subscriber,
				amount: 50_000_000,
				delegate,
				state: SplTokenAccountState::Initialized,
				delegated_amount,
			}
		}

		fn seed_active_subscription(&self, init_id: i64, period_start: i64, expires_at_ts: i64) {
			self.rpc.set_plan(
				self.plan_pda,
				self.config.program_id,
				&self.plan_account(PlanStatus::Active, 0),
			);
			self.rpc.set_authority(
				self.authority_pda,
				self.config.program_id,
				&self.authority_account(init_id),
			);
			self.rpc.set_subscription(
				self.subscription_pda,
				self.config.program_id,
				&self.subscription_account(init_id, period_start, expires_at_ts),
			);
			self.rpc.set_token_account(
				self.subscriber_ata,
				self.config.token_program,
				&self.token_account(Some(self.authority_pda), u64::MAX),
			);
		}
	}

	#[test]
	fn http_solana_rpc_validates_urls_and_redacts_secrets() {
		let helius =
			HttpSolanaRpc::new("https://mainnet.helius-rpc.com/?api-key=super-secret-123").unwrap();
		let debug = format!("{helius:?}");
		assert!(!debug.contains("super-secret-123"));
		assert!(!debug.contains("api-key"));
		assert!(debug.contains("https://mainnet.helius-rpc.com"));
		assert_eq!(helius.public_endpoint(), "https://mainnet.helius-rpc.com");
		let secrets = helius.secrets();
		assert!(secrets.contains(&"super-secret-123".to_owned()));
		assert!(secrets.contains(&"api-key=super-secret-123".to_owned()));

		let alchemy =
			HttpSolanaRpc::new("https://solana-mainnet.g.alchemy.com/v2/secret_path_token_9876")
				.unwrap();
		assert!(!format!("{alchemy:?}").contains("secret_path_token_9876"));
		assert!(
			alchemy
				.secrets()
				.contains(&"secret_path_token_9876".to_owned())
		);

		// Loopback HTTP allowed with no secrets.
		for ok in [
			"http://localhost:8899",
			"http://127.0.0.1:8899",
			"http://[::1]:8899",
		] {
			let client = HttpSolanaRpc::new(ok).expect(ok);
			assert_eq!(client.secrets(), Vec::<String>::new());
		}

		// Non-loopback HTTP, credentials, and fragments rejected.
		for bad in [
			"http://api.mainnet-beta.solana.com",
			"ftp://localhost:8899",
			"https://user:pass@mainnet.helius-rpc.com/",
			"https://user@mainnet.helius-rpc.com/",
			"https://mainnet.helius-rpc.com/#frag",
			"not-a-url",
		] {
			assert!(HttpSolanaRpc::new(bad).is_err(), "{bad}");
		}
	}

	#[derive(Clone)]
	struct MockRpcState {
		log: Arc<tokio::sync::Mutex<Vec<(String, usize)>>>,
		owner: String,
		blockhash: String,
		sig: String,
	}

	async fn mock_rpc_handler(
		leptoskit_axum::axum::extract::State(state): leptoskit_axum::axum::extract::State<
			MockRpcState,
		>,
		leptoskit_axum::axum::Json(body): leptoskit_axum::axum::Json<Value>,
	) -> (http::StatusCode, leptoskit_axum::axum::Json<Value>) {
		use http::StatusCode;
		use leptoskit_axum::axum::Json;

		let method = body["method"].as_str().unwrap_or("").to_owned();
		match method.as_str() {
			"getAccountInfo" => {
				state.log.lock().await.push((method, 1));
				let key = body["params"][0].as_str().unwrap_or("");
				let value = if key == state.owner {
					json!({
						"owner": state.owner,
						"lamports": 1234,
						"executable": false,
						"data": [BASE64.encode([1u8, 2, 3]), "base64"]
					})
				} else {
					Value::Null
				};
				(
					StatusCode::OK,
					Json(json!({"jsonrpc": "2.0", "id": 1, "result": {"value": value}})),
				)
			}
			"getMultipleAccounts" => {
				let keys = body["params"][0].as_array().unwrap();
				state.log.lock().await.push((method, keys.len()));
				let values: Vec<Value> = keys
					.iter()
					.enumerate()
					.map(|(i, _)| {
						if i % 2 == 0 {
							json!({
								"owner": state.owner,
								"lamports": 100 + i as u64,
								"executable": false,
								"data": [BASE64.encode([i as u8]), "base64"]
							})
						} else {
							Value::Null
						}
					})
					.collect();
				(
					StatusCode::OK,
					Json(json!({"jsonrpc": "2.0", "id": 1, "result": {"value": values}})),
				)
			}
			"getLatestBlockhash" => {
				state.log.lock().await.push((method, 0));
				(
					StatusCode::OK,
					Json(
						json!({"jsonrpc": "2.0", "id": 1, "result": {"value": {"blockhash": state.blockhash}}}),
					),
				)
			}
			"sendTransaction" => {
				state.log.lock().await.push((method, 1));
				match body["params"][0].as_str() {
					Some("trigger_rpc_err") => {
						(
							StatusCode::OK,
							Json(
								json!({"jsonrpc": "2.0", "id": 1, "error": {"code": -32002, "message": "Transaction simulation failed"}}),
							),
						)
					}
					Some("trigger_http_500") => {
						(StatusCode::INTERNAL_SERVER_ERROR, Json(json!({})))
					}
					Some("trigger_bad_result") => {
						(
							StatusCode::OK,
							Json(json!({"jsonrpc": "2.0", "id": 1, "result": "not-a-64-byte-sig"})),
						)
					}
					_ => {
						(
							StatusCode::OK,
							Json(json!({"jsonrpc": "2.0", "id": 1, "result": state.sig})),
						)
					}
				}
			}
			_ => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({}))),
		}
	}

	#[tokio::test]
	async fn http_solana_rpc_handles_json_rpc_chunking_and_errors() {
		use leptoskit_axum::axum::Router;
		use leptoskit_axum::axum::routing::post;

		let state = MockRpcState {
			log: Arc::new(tokio::sync::Mutex::new(Vec::new())),
			owner: subscriptions_program_id().to_string(),
			blockhash: SolanaAddress::from_bytes([42; 32]).to_string(),
			sig: base58::encode(&[9u8; 64]),
		};

		let app = Router::new()
			.route("/", post(mock_rpc_handler))
			.with_state(state.clone());

		let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
		let addr = listener.local_addr().unwrap();
		let server = tokio::spawn(async move {
			leptoskit_axum::axum::serve(listener, app).await.unwrap();
		});

		let client = HttpSolanaRpc::new(&format!("http://{addr}")).unwrap();

		// get_account: found and missing
		let found = client
			.get_account(&subscriptions_program_id())
			.await
			.unwrap()
			.unwrap();
		assert_eq!(found.lamports, 1234);
		assert_eq!(found.data, vec![1, 2, 3]);
		assert!(
			client
				.get_account(&system_program_id())
				.await
				.unwrap()
				.is_none()
		);

		// get_multiple_accounts: 105 accounts split into 100 + 5
		let batch: Vec<SolanaAddress> = (0u8..105)
			.map(|i| SolanaAddress::from_bytes([i; 32]))
			.collect();
		let accounts = client.get_multiple_accounts(&batch).await.unwrap();
		assert_eq!(accounts.len(), 105);
		assert!(accounts[0].is_some());
		assert!(accounts[1].is_none());
		assert!(accounts[100].is_some());
		assert!(accounts[104].is_some());

		// get_latest_blockhash, send_transaction, RPC error, HTTP 500, invalid
		// response
		assert_eq!(
			client.get_latest_blockhash().await.unwrap(),
			state.blockhash
		);
		assert_eq!(client.send_transaction("AQID").await.unwrap(), state.sig);
		assert_eq!(
			client.send_transaction("trigger_rpc_err").await,
			Err(SolanaRpcError::RpcError {
				code: -32002,
				message: "Transaction simulation failed".to_owned(),
			})
		);
		assert_eq!(
			client.send_transaction("trigger_http_500").await,
			Err(SolanaRpcError::Unavailable)
		);
		assert_eq!(
			client.send_transaction("trigger_bad_result").await,
			Err(SolanaRpcError::InvalidResponse)
		);

		let calls = state.log.lock().await;
		let multi_sizes: Vec<usize> = calls
			.iter()
			.filter(|(m, _)| m == "getMultipleAccounts")
			.map(|(_, len)| *len)
			.collect();
		assert_eq!(multi_sizes, vec![100, 5]);

		server.abort();
	}

	#[tokio::test]
	async fn prepare_subscription_builds_correct_instructions_for_fresh_and_returning_wallets() {
		let env = TestEnv::new();
		let now = at(1_700_010_000);
		env.rpc.set_plan(
			env.plan_pda,
			env.config.program_id,
			&env.plan_account(PlanStatus::Active, 0),
		);

		// 1. Fresh wallet (no ATA, no SubscriptionAuthority): 3 instructions
		//    with UNKNOWN_INIT_ID
		let sponsor = SolanaAddress::from_bytes([88; 32]);
		let prepared =
			prepare_subscription(&env.config, "pro", &env.subscriber, Some(sponsor), now)
				.await
				.unwrap();
		assert!(prepared.needs_ata_create);
		assert!(prepared.needs_authority_init);
		assert_eq!(prepared.instructions.len(), 3);
		assert_eq!(prepared.instructions[0].data_bytes().unwrap(), vec![1]);
		assert_eq!(
			prepared.instructions[0].accounts[0].pubkey,
			sponsor.to_string()
		);
		assert_eq!(
			prepared.instructions[1].data_bytes().unwrap(),
			vec![IX_INIT_SUBSCRIPTION_AUTHORITY]
		);
		assert_eq!(prepared.instructions[1].accounts.len(), 7);
		let sub_bytes = prepared.instructions[2].data_bytes().unwrap();
		assert_eq!(sub_bytes[0], IX_SUBSCRIBE);
		assert_eq!(
			i64::from_le_bytes(sub_bytes[66..74].try_into().unwrap()),
			UNKNOWN_INIT_ID
		);

		// 2. Existing ATA + existing Authority (init_id = 55_555): 1 Subscribe
		//    instruction with real init_id
		env.rpc.set_token_account(
			env.subscriber_ata,
			env.config.token_program,
			&env.token_account(Some(env.authority_pda), u64::MAX),
		);
		env.rpc.set_authority(
			env.authority_pda,
			env.config.program_id,
			&env.authority_account(55_555),
		);
		let returning = prepare_subscription(&env.config, "pro", &env.subscriber, None, now)
			.await
			.unwrap();
		assert!(!returning.needs_ata_create);
		assert!(!returning.needs_authority_init);
		assert_eq!(returning.instructions.len(), 1);
		let sub_bytes = returning.instructions[0].data_bytes().unwrap();
		assert_eq!(sub_bytes[0], IX_SUBSCRIBE);
		assert_eq!(
			i64::from_le_bytes(sub_bytes[66..74].try_into().unwrap()),
			55_555
		);

		// 3. Rejects sunset plan for new subscriptions
		env.rpc.set_plan(
			env.plan_pda,
			env.config.program_id,
			&env.plan_account(PlanStatus::Sunset, 1_710_000_000),
		);
		assert_eq!(
			prepare_subscription(&env.config, "pro", &env.subscriber, None, now).await,
			Err(SolanaBillingError::PlanInactive)
		);

		// 4. Rejects already subscribed
		env.seed_active_subscription(55_555, 1_700_005_000, 0);
		assert_eq!(
			prepare_subscription(&env.config, "pro", &env.subscriber, None, now).await,
			Err(SolanaBillingError::SubscriptionAlreadyExists(
				env.subscription_pda
			))
		);
	}

	#[tokio::test]
	async fn verify_subscription_enforces_every_security_invariant() {
		let env = TestEnv::new();
		let start = 1_700_000_000i64;
		let period_s = 720 * 3600;
		let now = at(start + 10_000);
		env.seed_active_subscription(42, start, 0);

		// Happy path: active renewing subscription
		let verified = verify_subscription(&env.config, "pro", &env.subscriber, now)
			.await
			.unwrap();
		assert_eq!(verified.status, SubscriptionStatus::Active);
		assert!(!verified.cancel_at_period_end);
		assert_eq!(verified.period_end, at(start + period_s));
		assert_eq!(verified.token_balance, 50_000_000);
		assert_eq!(verified.delegated_amount, u64::MAX);

		// Cancelled at period end: valid through equality (`now ==
		// expires_at_ts`), expired 1s later
		let expiry = start + period_s;
		env.seed_active_subscription(42, start, expiry);
		let at_expiry = verify_subscription(&env.config, "pro", &env.subscriber, at(expiry))
			.await
			.unwrap();
		assert!(at_expiry.cancel_at_period_end);
		assert_eq!(at_expiry.period_end, at(expiry));
		assert_eq!(
			verify_subscription(&env.config, "pro", &env.subscriber, at(expiry + 1)).await,
			Err(SolanaBillingError::SubscriptionExpired)
		);

		// Existing subscriber on a Sunset plan stays valid until plan.end_ts
		env.seed_active_subscription(42, start, 0);
		let plan_end = start + 100_000;
		env.rpc.set_plan(
			env.plan_pda,
			env.config.program_id,
			&env.plan_account(PlanStatus::Sunset, plan_end),
		);
		let sunset_ok = verify_subscription(&env.config, "pro", &env.subscriber, now)
			.await
			.unwrap();
		assert_eq!(sunset_ok.period_end, at(plan_end));
		assert_eq!(
			verify_subscription(&env.config, "pro", &env.subscriber, at(plan_end + 1)).await,
			Err(SolanaBillingError::PlanInactive)
		);

		// Negative 1: wrong program owner on subscription account
		env.seed_active_subscription(42, start, 0);
		env.rpc.set_subscription(
			env.subscription_pda,
			SolanaAddress::from_bytes([99; 32]),
			&env.subscription_account(42, start, 0),
		);
		assert_eq!(
			verify_subscription(&env.config, "pro", &env.subscriber, now).await,
			Err(SolanaBillingError::SubscriptionInvalidOwner)
		);

		// Negative 2: wrong delegator
		env.seed_active_subscription(42, start, 0);
		let mut forged = env.subscription_account(42, start, 0);
		forged.header.delegator = SolanaAddress::from_bytes([77; 32]);
		env.rpc
			.set_subscription(env.subscription_pda, env.config.program_id, &forged);
		assert_eq!(
			verify_subscription(&env.config, "pro", &env.subscriber, now).await,
			Err(SolanaBillingError::SubscriptionDelegatorMismatch)
		);

		// Negative 3: wrong plan PDA (`delegatee`)
		env.seed_active_subscription(42, start, 0);
		let mut forged = env.subscription_account(42, start, 0);
		forged.header.delegatee = SolanaAddress::from_bytes([77; 32]);
		env.rpc
			.set_subscription(env.subscription_pda, env.config.program_id, &forged);
		assert_eq!(
			verify_subscription(&env.config, "pro", &env.subscriber, now).await,
			Err(SolanaBillingError::SubscriptionPlanMismatch)
		);

		// Negative 4: stale init_id (authority closed and re-initialized)
		env.seed_active_subscription(42, start, 0);
		env.rpc.set_authority(
			env.authority_pda,
			env.config.program_id,
			&env.authority_account(99),
		);
		assert_eq!(
			verify_subscription(&env.config, "pro", &env.subscriber, now).await,
			Err(SolanaBillingError::SubscriptionStaleAuthority)
		);

		// Negative 5: mismatched PlanTerms on subscription
		env.seed_active_subscription(42, start, 0);
		let mut forged = env.subscription_account(42, start, 0);
		forged.terms.amount = 1;
		env.rpc
			.set_subscription(env.subscription_pda, env.config.program_id, &forged);
		assert_eq!(
			verify_subscription(&env.config, "pro", &env.subscriber, now).await,
			Err(SolanaBillingError::PlanTermsMismatch)
		);

		// Negative 6: missing / wrong delegate on subscriber ATA
		env.seed_active_subscription(42, start, 0);
		env.rpc.set_token_account(
			env.subscriber_ata,
			env.config.token_program,
			&env.token_account(None, 0),
		);
		assert_eq!(
			verify_subscription(&env.config, "pro", &env.subscriber, now).await,
			Err(SolanaBillingError::TokenDelegateMismatch)
		);

		// Negative 7: insufficient delegated allowance
		env.seed_active_subscription(42, start, 0);
		env.rpc.set_token_account(
			env.subscriber_ata,
			env.config.token_program,
			&env.token_account(Some(env.authority_pda), 19_999_999),
		);
		assert_eq!(
			verify_subscription(&env.config, "pro", &env.subscriber, now).await,
			Err(SolanaBillingError::InsufficientDelegatedAllowance {
				required: 20_000_000,
				available: 19_999_999,
			})
		);

		// Negative 8: frozen ATA
		env.seed_active_subscription(42, start, 0);
		let mut frozen = env.token_account(Some(env.authority_pda), u64::MAX);
		frozen.state = SplTokenAccountState::Frozen;
		env.rpc
			.set_token_account(env.subscriber_ata, env.config.token_program, &frozen);
		assert_eq!(
			verify_subscription(&env.config, "pro", &env.subscriber, now).await,
			Err(SolanaBillingError::TokenAccountNotInitialized)
		);
	}

	#[tokio::test]
	async fn verify_subscription_rejects_forged_plan_authority_and_discriminator() {
		let env = TestEnv::new();
		let start = 1_700_000_000i64;
		let now = at(start + 10_000);
		let attacker = SolanaAddress::from_bytes([99; 32]);

		// Wrong program owner on Plan
		env.seed_active_subscription(42, start, 0);
		env.rpc.set_plan(
			env.plan_pda,
			attacker,
			&env.plan_account(PlanStatus::Active, 0),
		);
		assert_eq!(
			verify_subscription(&env.config, "pro", &env.subscriber, now).await,
			Err(SolanaBillingError::PlanInvalidOwner)
		);

		// Wrong program owner on SubscriptionAuthority
		env.seed_active_subscription(42, start, 0);
		env.rpc
			.set_authority(env.authority_pda, attacker, &env.authority_account(42));
		assert_eq!(
			verify_subscription(&env.config, "pro", &env.subscriber, now).await,
			Err(SolanaBillingError::AuthorityInvalidOwner)
		);

		// Wrong discriminator byte on SubscriptionDelegation
		env.seed_active_subscription(42, start, 0);
		let mut wrong_disc = env.subscription_account(42, start, 0).encode();
		wrong_disc[0] = AccountDiscriminator::FixedDelegation.as_u8();
		env.rpc.set_account(
			env.subscription_pda,
			RpcAccount {
				owner: env.config.program_id,
				lamports: 2_000_000,
				data: wrong_disc.to_vec(),
				executable: false,
			},
		);
		assert_eq!(
			verify_subscription(&env.config, "pro", &env.subscriber, now).await,
			Err(SolanaBillingError::Wire(SolanaError::InvalidDiscriminator(
				2
			)))
		);
	}

	#[tokio::test]
	async fn fake_solana_rpc_supports_failure_injection_and_send_transaction() {
		let rpc = FakeSolanaRpc::new();
		rpc.set_blockhash(SolanaAddress::from_bytes([55; 32]).to_string());
		assert_eq!(
			rpc.get_latest_blockhash().await.unwrap(),
			SolanaAddress::from_bytes([55; 32]).to_string()
		);

		rpc.fail_next(SolanaRpcError::Unavailable);
		assert_eq!(
			rpc.get_latest_blockhash().await,
			Err(SolanaRpcError::Unavailable)
		);
		// Next call recovers automatically
		assert!(rpc.get_latest_blockhash().await.is_ok());

		rpc.fail_all(SolanaRpcError::RpcError {
			code: -32005,
			message: "node behind".to_owned(),
		});
		assert!(rpc.get_account(&system_program_id()).await.is_err());
		assert!(rpc.send_transaction("AQID").await.is_err());
		rpc.clear_failures();

		let sig = rpc.send_transaction("AQID").await.unwrap();
		assert!(base58::decode_exact::<64>(&sig).is_some());
		assert_eq!(rpc.submitted_transactions(), vec!["AQID".to_owned()]);
	}

	#[tokio::test]
	async fn prepare_cancel_and_resume_validate_on_chain_state() {
		let env = TestEnv::new();
		let start = 1_700_000_000i64;
		let now = at(start + 1_000);
		env.seed_active_subscription(10, start, 0);

		// Active -> can cancel, cannot resume
		let cancel = prepare_cancel(&env.config, &env.subscriber, &env.plan_pda)
			.await
			.unwrap();
		assert_eq!(
			cancel.instructions[0].data_bytes().unwrap(),
			vec![IX_CANCEL_SUBSCRIPTION]
		);
		assert_eq!(
			prepare_resume(&env.config, &env.subscriber, &env.plan_pda, now).await,
			Err(SolanaBillingError::SubscriptionNotCancelled)
		);

		// Cancelled (not yet expired) -> cannot cancel again, can resume with
		// exact expires_at_ts
		let expiry = start + 720 * 3600;
		env.seed_active_subscription(10, start, expiry);
		assert_eq!(
			prepare_cancel(&env.config, &env.subscriber, &env.plan_pda).await,
			Err(SolanaBillingError::SubscriptionAlreadyCancelled)
		);
		let resume = prepare_resume(&env.config, &env.subscriber, &env.plan_pda, now)
			.await
			.unwrap();
		let bytes = resume.instructions[0].data_bytes().unwrap();
		assert_eq!(bytes[0], IX_RESUME_SUBSCRIPTION);
		assert_eq!(i64::from_le_bytes(bytes[1..9].try_into().unwrap()), expiry);

		// Expired cancelled subscription cannot be resumed
		assert_eq!(
			prepare_resume(&env.config, &env.subscriber, &env.plan_pda, at(expiry + 1)).await,
			Err(SolanaBillingError::SubscriptionExpired)
		);
	}

	#[tokio::test]
	async fn sync_subscriptions_batch_deduplicates_in_one_rpc_round_trip() {
		let env = TestEnv::new();
		let start = 1_700_000_000i64;
		let now = at(start + 10_000);

		// Empty batch makes zero RPC calls
		assert_eq!(
			sync_subscriptions_batch(&env.config, &[], now)
				.await
				.unwrap(),
			Vec::new()
		);
		assert_eq!(env.rpc.multiple_accounts_calls(), 0);

		// Set up shared plan once
		env.rpc.set_plan(
			env.plan_pda,
			env.config.program_id,
			&env.plan_account(PlanStatus::Active, 0),
		);

		let setup_subscriber = |seed: u8, init_id: i64, expires_at_ts: i64, delegate_ok: bool| {
			let sub_wallet = SolanaAddress::from_bytes([seed; 32]);
			let auth =
				find_subscription_authority(&env.config.program_id, &sub_wallet, &env.config.mint)
					.unwrap();
			let sub =
				find_subscription_delegation(&env.config.program_id, &env.plan_pda, &sub_wallet)
					.unwrap();
			let ata = find_associated_token_address(
				&sub_wallet,
				&env.config.mint,
				&env.config.token_program,
			)
			.unwrap();
			let spec = env.config.plan_spec("pro").unwrap();

			env.rpc.set_authority(
				auth.address,
				env.config.program_id,
				&SubscriptionAuthorityAccount {
					discriminator: AccountDiscriminator::SubscriptionAuthority.as_u8(),
					user: sub_wallet,
					token_mint: env.config.mint,
					payer: sub_wallet,
					bump: auth.bump,
					init_id,
				},
			);
			env.rpc.set_subscription(
				sub.address,
				env.config.program_id,
				&SubscriptionDelegationAccount {
					header: DelegationHeader {
						discriminator: AccountDiscriminator::SubscriptionDelegation.as_u8(),
						version: 1,
						bump: sub.bump,
						delegator: sub_wallet,
						delegatee: env.plan_pda,
						payer: sub_wallet,
						init_id,
					},
					terms: spec.terms(),
					amount_pulled_in_period: 0,
					current_period_start_ts: start,
					expires_at_ts,
				},
			);
			env.rpc.set_token_account(
				ata.address,
				env.config.token_program,
				&SplTokenAccountSummary {
					mint: env.config.mint,
					owner: sub_wallet,
					amount: 25_000_000,
					delegate: delegate_ok.then_some(auth.address),
					state: SplTokenAccountState::Initialized,
					delegated_amount: if delegate_ok { u64::MAX } else { 0 },
				},
			);
			sub_wallet
		};

		let org_active = Uuid::now_v7();
		let org_cancelling = Uuid::now_v7();
		let org_expired = Uuid::now_v7();
		let org_revoked_ata = Uuid::now_v7();
		let org_missing = Uuid::now_v7();

		let w_active = setup_subscriber(31, 1, 0, true);
		let w_cancelling = setup_subscriber(32, 2, start + 100_000, true);
		let w_expired = setup_subscriber(33, 3, start + 5_000, true);
		let w_revoked = setup_subscriber(34, 4, 0, false);
		let w_missing = SolanaAddress::from_bytes([35; 32]);

		let results = sync_subscriptions_batch(
			&env.config,
			&[
				(org_active, w_active, env.plan_pda),
				(org_cancelling, w_cancelling, env.plan_pda),
				(org_expired, w_expired, env.plan_pda),
				(org_revoked_ata, w_revoked, env.plan_pda),
				(org_missing, w_missing, env.plan_pda),
			],
			now,
		)
		.await
		.unwrap();

		// 1 plan + 5 * 3 = 16 unique accounts -> single getMultipleAccounts
		// call!
		assert_eq!(env.rpc.multiple_accounts_calls(), 1);
		assert_eq!(results.len(), 5);

		assert_eq!(results[0].organization_id, org_active);
		assert_eq!(results[0].status, SubscriptionStatus::Active);
		assert!(!results[0].cancel_at_period_end);

		assert_eq!(results[1].organization_id, org_cancelling);
		assert_eq!(results[1].status, SubscriptionStatus::Active);
		assert!(results[1].cancel_at_period_end);
		assert_eq!(results[1].period_end, Some(at(start + 100_000)));

		assert_eq!(results[2].organization_id, org_expired);
		assert_eq!(results[2].status, SubscriptionStatus::Canceled);
		assert_eq!(
			results[2].state,
			SolanaSyncState::Canceled {
				reason: SolanaInactiveReason::SubscriptionExpired
			}
		);

		assert_eq!(results[3].organization_id, org_revoked_ata);
		assert_eq!(results[3].status, SubscriptionStatus::PastDue);
		assert!(matches!(
			results[3].state,
			SolanaSyncState::CollectabilityIssue {
				reason: SolanaCollectabilityIssue::DelegateMismatch,
				..
			}
		));

		assert_eq!(results[4].organization_id, org_missing);
		assert_eq!(results[4].status, SubscriptionStatus::Canceled);
		assert_eq!(
			results[4].state,
			SolanaSyncState::Canceled {
				reason: SolanaInactiveReason::AuthorityMissing
			}
		);
	}

	#[tokio::test]
	async fn inspect_collectible_subscriptions_handles_rollover_and_overages() {
		let mut env = TestEnv::new();
		env.config.allow_overages = true;
		let start = 1_750_000_000_i64;
		let period_secs = 720_i64 * 3600;
		env.seed_active_subscription(55, start, 0);

		let org_id = Uuid::now_v7();
		let candidate = SolanaCollectibleCandidate {
			settled: None,
			currency: "usd".to_owned(),
			monthly_minor: 2000,
			previous_receipt: None,
			organization_id: org_id,
			organization_slug: "acme".to_owned(),
			plan_slug: "pro".to_owned(),
			subscriber: env.subscriber,
			plan_pda: env.plan_pda,
			billing_period: "2026-11".to_owned(),
			overage_amount_minor: 0,
			spend_cap_minor: Some(5_000),
			last_pulled_at: None,
		};

		// Already pulled full amount in current period with 0 overage -> not
		// collectible.
		let none_due = inspect_collectible_subscriptions(
			&env.config,
			std::slice::from_ref(&candidate),
			at(start + 100),
		)
		.await
		.unwrap();
		assert_eq!(none_due, Vec::new());

		// Pending overage surfaces even when base is already pulled in current
		// period.
		let mut with_overage = candidate.clone();
		with_overage.overage_amount_minor = 450;
		let overage_only = inspect_collectible_subscriptions(
			&env.config,
			std::slice::from_ref(&with_overage),
			at(start + 100),
		)
		.await
		.unwrap();
		assert!(
			overage_only.is_empty(),
			"usage cannot exceed period consent"
		);

		// After period rollover, RecurringAllowance::advance resets pulled to 0
		// so full base + overage is due.
		let rollover = inspect_collectible_subscriptions(
			&env.config,
			std::slice::from_ref(&with_overage),
			at(start + period_secs + 10),
		)
		.await
		.unwrap();
		assert_eq!(rollover.len(), 1);
		assert_eq!(rollover[0].base_amount_atomic, 20_000);
		assert_eq!(rollover[0].overage_amount_minor, 450);
		assert_eq!(rollover[0].total_due_atomic, 24_500);
		assert_eq!(rollover[0].next_pull_at, at(start + period_secs));
		assert_eq!(rollover[0].treasury, env.config.merchant.to_string());
		assert_eq!(rollover[0].allocate(20_017), (20_010, 1));
		// The same authorization previously paid 500 catalogue minor at rate
		// 10. Rotating to rate 20 prices only the remaining 1,500
		// minor.
		let now = at(start + period_secs + 20);
		let mut partially_paid = with_overage.clone();
		let prior = crate::operator::ReservedSolanaCollection {
			intent: crate::operator::SolanaCollectionAttempt {
				billing_period: candidate.billing_period.clone(),
				tx_signature: "fixture".into(),
				blockhash: "fixture".into(),
				amount_atomic: 5000,
				overage_minor: 0,
			},
			quote: Box::new(rollover[0].clone()),
		};
		partially_paid.settled = Some(prior);
		let mut delegation = env.subscription_account(55, start + period_secs, 0);
		delegation.amount_pulled_in_period = 5000;
		env.rpc
			.set_subscription(env.subscription_pda, env.config.program_id, &delegation);
		env.config
			.collection_rate
			.as_mut()
			.unwrap()
			.atomic_per_minor = 20.try_into().unwrap();
		env.config.allow_overages = false;
		let repriced = inspect_collectible_subscriptions(&env.config, &[partially_paid], now)
			.await
			.unwrap();
		assert_eq!(repriced[0].base_amount_atomic, 30_000);
		assert_eq!(repriced[0].total_due_atomic, 30_000);
		assert_eq!(repriced[0].allocate(113), (100, 0));
		for rate in [
			None,
			Some(CollectionRate {
				currency: crate::pricing::Currency::parse("eur").unwrap(),
				mint: env.config.mint,
				atomic_per_minor: 3.try_into().unwrap(),
			}),
			Some(CollectionRate {
				currency: crate::pricing::Currency::parse("usd").unwrap(),
				mint: env.subscriber,
				atomic_per_minor: 2.try_into().unwrap(),
			}),
		] {
			env.config.collection_rate = rate;
			assert_eq!(
				inspect_collectible_subscriptions(
					&env.config,
					std::slice::from_ref(&with_overage),
					at(start + period_secs + 10)
				)
				.await
				.unwrap(),
				Vec::new()
			);
		}
	}
}
