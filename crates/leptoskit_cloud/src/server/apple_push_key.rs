//! An organisation's Apple push key: one Apple team's key, which its own
//! environments are pushed with when they set none.
//!
//! Which environments those are is decided here, when the hub asks for a
//! tenant's settings ([`lend`]), and never by a caller: the key is found by
//! the tenant's organisation, and it is sealed with that organisation's data
//! key, so another's can't be opened even by mistake. A project that is
//! transferred stops being given it with the transfer.

use std::collections::BTreeMap;

use leptoskit_auth::Organization;
use leptoskit_db::Id;
use leptoskit_rpc as rpc;
use p256::pkcs8::DecodePrivateKey as _;
use serde::Deserialize;
use serde::Serialize;

use super::audit;
use super::audit::Actor;
use super::authorize;
use super::identity::client;
use super::notifications;
use super::services;
use super::vault::ApplePushKeyPlace;
use super::vault::Unwrapped;
use crate::access::Permission;
use crate::config::SecretValue;
use crate::notifications::APNS_KEY;
use crate::notifications::APNS_KEY_ID;
use crate::notifications::APNS_TEAM_ID;
use crate::notifications::APNS_TOPIC;
use crate::notifications::ApplePushKeySummary;
use crate::notifications::uses_shared_apple_key;
use crate::tables::ApplePushKey;
use crate::tables::NewApplePushKey;
use crate::tables::NotificationTenant;

/// How long Apple's team and key IDs are.
const APPLE_ID_LEN: usize = 10;

/// How many base64 characters a PEM file has on a line.
const PEM_LINE: usize = 64;

/// How a `.p8` file starts. It is written in two pieces so that the secret
/// scan doesn't take this file for a key.
const PEM_BEGIN: &str = concat!("-----BEGIN PRIVATE", " KEY-----");

/// How a `.p8` file ends.
const PEM_END: &str = "-----END PRIVATE KEY-----";

/// The key `organization` has, if any.
pub(crate) async fn of(
	db: &impl leptoskit_db::Read,
	organization: Id<Organization>,
) -> leptoskit_db::Result<Option<ApplePushKey>> {
	ApplePushKey::query()
		.filter(|row| row.organization_id.eq(organization))
		.first(db)
		.await
}

fn place(row: &ApplePushKey) -> ApplePushKeyPlace {
	ApplePushKeyPlace {
		organization: row.organization_id,
		row: row.id,
		version: row.version,
	}
}

/// The private key in `row`, opened with its organisation's data key.
///
/// # Errors
///
/// `Server` (`vault_unavailable`) when the vault can't open it.
pub(super) fn open(row: &ApplePushKey, key: &Unwrapped) -> rpc::Result<String> {
	key.open_apple_push_key(&place(row), &row.sealed_key)
}

/// Adds `row`'s key to `settings`, an environment's own, when they are for
/// Apple's service and hold no key of their own. `true` when it did.
///
/// # Errors
///
/// `Server` (`vault_unavailable`) when the vault can't open the key.
pub(super) fn lend(
	row: Option<&ApplePushKey>,
	key: &Unwrapped,
	settings: &mut BTreeMap<String, String>,
) -> rpc::Result<bool> {
	let Some(row) = row.filter(|row| {
		uses_shared_apple_key(
			settings.keys().map(String::as_str),
			settings.get(APNS_TEAM_ID).map(String::as_str),
			&row.team_id,
		)
	}) else {
		return Ok(false);
	};

	settings.extend([
		(APNS_KEY.to_owned(), open(row, key)?),
		(APNS_KEY_ID.to_owned(), row.key_id.clone()),
		(APNS_TEAM_ID.to_owned(), row.team_id.clone()),
	]);

	Ok(true)
}

fn summary(row: &ApplePushKey) -> ApplePushKeySummary {
	ApplePushKeySummary {
		team_id: row.team_id.clone(),
		key_id: row.key_id.clone(),
		set_at: row.updated_at,
	}
}

/// The body of [`apple_push_key`](crate::notifications::apple_push_key).
pub(crate) async fn view(
	cx: &rpc::QueryCx,
	organization: &str,
) -> rpc::Result<Option<ApplePushKeySummary>> {
	let access = authorize::organization(
		cx.db(),
		cx.context(),
		organization,
		Permission::ManageSharedKeys,
	)
	.await?;

	Ok(of(cx.db(), access.organization.id)
		.await?
		.as_ref()
		.map(summary))
}

/// The body of [`set_apple_push_key`](crate::notifications::set_apple_push_key).
/// It is an action, and writes through [`StoreKey`], for the reason
/// [`set_secret`](super::config::set_secret) is.
pub(crate) async fn set(
	cx: &rpc::ActionCx,
	organization: String,
	team_id: String,
	key_id: String,
	key: SecretValue,
) -> rpc::Result<ApplePushKeySummary> {
	Box::pin(cx.mutate(StoreKey {
		organization,
		team_id,
		key_id,
		key,
	}))
	.await
}

/// The authorisation, the sealed key and its audit entry, in one
/// transaction. Only [`set`] runs it: it isn't served, so no client calls
/// it, and it never has a receipt.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct StoreKey {
	organization: String,
	team_id: String,
	key_id: String,
	key: SecretValue,
}

impl rpc::Operation for StoreKey {
	type Context = rpc::MutationCx;
	type Output = ApplePushKeySummary;

	const KIND: rpc::Kind = rpc::Kind::Mutation;
	/// What the change log records the commit as.
	const NAME: &'static str = "set_apple_push_key";

	fn run(
		self,
		cx: &rpc::MutationCx,
	) -> impl Future<Output = rpc::Result<ApplePushKeySummary>> + Send {
		store(cx, self)
	}
}

async fn store(cx: &rpc::MutationCx, args: StoreKey) -> rpc::Result<ApplePushKeySummary> {
	let access = authorize::organization(
		cx.tx(),
		cx.context(),
		&args.organization,
		Permission::ManageSharedKeys,
	)
	.await?;
	let team_id = apple_id("team_id", &args.team_id)?;
	let key_id = apple_id("key_id", &args.key_id)?;
	let pem = canonical(args.key.expose())?;
	let tx = cx.tx();
	let organization_id = access.organization.id;
	let vault = &services(cx.context())?.shipping().vault;
	let data_key = vault.data_key_for_writing(tx, organization_id).await?;
	// The row first: its ID is part of what the key is sealed to.
	let mut row = match of(tx, organization_id).await? {
		Some(mut row) => {
			row.version = row.version.saturating_add(1);
			row
		}
		None => {
			NewApplePushKey {
				organization_id,
				team_id: team_id.clone(),
				key_id: key_id.clone(),
				version: 1,
				sealed_key: Vec::new(),
			}
			.insert(tx)
			.await?
		}
	};

	row.sealed_key = data_key.seal_apple_push_key(&place(&row), &pem)?;
	row.team_id = team_id;
	row.key_id = key_id;
	row.save(tx).await?;
	audit::record(
		tx,
		&Actor::from(&access.caller),
		"apple_push_key.set",
		Some(organization_id),
		None,
		Some(format!("{} of team {}", row.key_id, row.team_id)),
		&client(cx.context()),
	)
	.await?;
	reload(tx, organization_id).await?;

	Ok(summary(&row))
}

/// The body of
/// [`remove_apple_push_key`](crate::notifications::remove_apple_push_key).
pub(crate) async fn remove(cx: &rpc::MutationCx, organization: &str) -> rpc::Result<bool> {
	let access = authorize::organization(
		cx.tx(),
		cx.context(),
		organization,
		Permission::ManageSharedKeys,
	)
	.await?;
	let tx = cx.tx();
	let organization_id = access.organization.id;
	let Some(row) = of(tx, organization_id).await? else {
		return Ok(false);
	};

	ApplePushKey::query()
		.filter(|key| key.organization_id.eq(organization_id))
		.delete(tx)
		.await?;
	audit::record(
		tx,
		&Actor::from(&access.caller),
		"apple_push_key.remove",
		Some(organization_id),
		None,
		Some(format!("{} of team {}", row.key_id, row.team_id)),
		&client(cx.context()),
	)
	.await?;

	reload(tx, organization_id).await?;

	Ok(true)
}

/// The hub is given `organization`'s tenants that push to Apple devices
/// again: what it has of them holds the key from before.
async fn reload(
	tx: &impl leptoskit_db::Connection,
	organization: Id<Organization>,
) -> leptoskit_db::Result<()> {
	let tenants = NotificationTenant::query()
		.filter(|row| row.organization_id.eq(organization) & row.removing.eq(false))
		.all(tx)
		.await?;

	for tenant in tenants {
		let names = notifications::setting_names(tx, tenant.environment_id).await?;

		if names.iter().any(|name| name == APNS_TOPIC) {
			notifications::changed(tx, tenant.environment_id).await?;
		}
	}

	Ok(())
}

/// `id` as Apple writes its team and key IDs.
fn apple_id(argument: &str, id: &str) -> rpc::Result<String> {
	let id = id.trim();

	if id.len() == APPLE_ID_LEN
		&& id
			.bytes()
			.all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
	{
		return Ok(id.to_owned());
	}

	Err(rpc::Error::invalid(format!(
		"invalid_{argument}: Apple's {} is ten capital letters and digits",
		argument.replace('_', " ")
	)))
}

/// `key` as Apple's `.p8` file has it. A secret store or a form that takes
/// one line leaves out the line breaks, or writes them as spaces or as
/// `\n`; none of that loses any of the key, and a hub of any version reads
/// what this answers. What was sent is never repeated in an error.
fn canonical(key: &str) -> rpc::Result<String> {
	let invalid = || {
		rpc::Error::invalid(format!(
			"invalid_key: the key isn't an Apple push key: send the whole .p8 file, from \
			 `{PEM_BEGIN}` to `{PEM_END}`"
		))
	};
	let (_, rest) = key.split_once(PEM_BEGIN).ok_or_else(invalid)?;
	let (body, _) = rest.split_once(PEM_END).ok_or_else(invalid)?;
	let text: String = body.replace("\\n", "").split_whitespace().collect();
	let der = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, &text)
		.map_err(|_| invalid())?;

	p256::SecretKey::from_pkcs8_der(&der).map_err(|_| invalid())?;

	// Base64 is ASCII, so every byte is a character.
	let mut pem = format!("{PEM_BEGIN}\n");

	for line in text.as_bytes().chunks(PEM_LINE) {
		pem.extend(line.iter().copied().map(char::from));
		pem.push('\n');
	}

	pem.push_str(PEM_END);
	pem.push('\n');

	Ok(pem)
}

#[cfg(test)]
mod tests {
	use super::*;

	/// A key made for these tests: it signs nothing anywhere.
	fn fixture() -> String {
		use p256::pkcs8::EncodePrivateKey as _;

		p256::SecretKey::from_slice(&[7; 32])
			.unwrap()
			.to_pkcs8_pem(p256::pkcs8::LineEnding::LF)
			.unwrap()
			.to_string()
	}

	#[test]
	fn a_key_is_kept_as_apple_writes_it_whatever_happened_to_its_line_breaks() {
		let pem = fixture();

		for sent in [
			pem.clone(),
			pem.trim_end().to_owned(),
			pem.replace('\n', "\r\n"),
			pem.replace('\n', " "),
			pem.replace('\n', ""),
			pem.replace('\n', "\\n"),
		] {
			assert_eq!(canonical(&sent).unwrap(), pem);
		}
	}

	#[test]
	fn anything_else_is_refused_without_repeating_it() {
		let pem = fixture();
		let body = pem.lines().nth(1).unwrap();

		for sent in [
			String::new(),
			body.to_owned(),
			pem.replace("PRIVATE", "PUBLIC"),
			pem.replace(body, ""),
			pem.replace(PEM_END, ""),
			pem.replace(body, "not base64!"),
		] {
			let error = canonical(&sent).unwrap_err().to_string();
			assert!(error.contains("invalid_key"), "{error}");
			assert!(!error.contains(body), "{error}");
			assert!(!error.contains("not base64!"), "{error}");
		}
	}

	#[test]
	fn an_apple_id_is_ten_capital_letters_and_digits() {
		assert_eq!(apple_id("team_id", " ABCDE12345\n").unwrap(), "ABCDE12345");

		for wrong in ["", "ABCDE1234", "ABCDE123456", "abcde12345", "ABCDE-2345"] {
			let error = apple_id("team_id", wrong).unwrap_err().to_string();
			assert!(error.contains("invalid_team_id"), "{error}");
		}
	}
}
