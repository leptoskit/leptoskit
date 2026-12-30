//! Each person's personal organisation, made the first time they call.
//!
//! Its slug comes from the local part of their primary verified address
//! (`ana@example.com` makes `ana`), or `personal` without one, because the
//! console shows it and a recognisable one is friendlier. When that is taken
//! or reserved, `ana-2` and `ana-3`, and after those `ana-` and ten random
//! hex characters (40 bits). Anyone who knows an address can take its
//! friendly slugs first, and anyone can take `personal`'s; that only moves
//! the person to a random suffix, which nobody can take in advance, so no
//! one can stop another person's first sign-in.
//!
//! The tenant's unique `personal_owner` column makes it once per person,
//! however many first requests race: the losers find the winner's.

use leptoskit_auth::Account;
use leptoskit_auth::AuthError;
use leptoskit_db::Id;
use leptoskit_db::Tx;
use leptoskit_rpc as rpc;

use super::Services;
use super::audit;
use super::identity::ClientDescription;
use super::organizations::NewOrg;
use super::organizations::Org;
use crate::tables::CloudAdmission;

/// How many friendly slugs to try: `ana`, `ana-2`, and `ana-3`.
const FRIENDLY_SLUGS: u32 = 3;

/// How many random slugs to try after those. The first is free unless 40
/// random bits match a slug someone holds, so running out of these means
/// the randomness is broken, not that the namespace is.
const RANDOM_SLUGS: u32 = 8;

/// How many random bytes a random slug's suffix has: ten hex characters.
const RANDOM_SUFFIX_BYTES: usize = 5;

/// The `Forbidden` error returned when an uninvited account calls an
/// invite-only control plane before redeeming an invite code.
pub(crate) fn invite_required() -> rpc::Error {
	rpc::Error::forbidden(
		"invite_required: this cloud is invite-only, so redeem an invite code with `lk cloud \
		 invite redeem <code>`, or join its waitlist with `lk cloud waitlist join`",
	)
}

/// Whether `account` is admitted on an invite-only cloud: operators, accounts
/// with an admitted [`CloudAdmission`], accounts that already own a personal
/// organisation, or accounts with any existing organisation membership.
pub(crate) async fn is_admitted(
	db: &impl super::organizations::Directory,
	account: Id<Account>,
) -> rpc::Result<bool> {
	if super::is_operator(db, account).await? {
		return Ok(true);
	}

	if CloudAdmission::query()
		.filter(|row| row.account_id.eq(account) & row.admitted_at.is_not_null())
		.exists(db)
		.await?
	{
		return Ok(true);
	}

	if exists(db, account).await? {
		return Ok(true);
	}

	Ok(super::organizations::is_in_any(db, account).await?)
}

/// Makes `account`'s personal organisation unless it exists.
///
/// # Errors
///
/// `Forbidden` (`invite_required`) when `invite_only` is enabled and the
/// account is not admitted; otherwise when the database fails or the
/// operating system has no randomness.
pub(crate) async fn ensure(
	services: &Services,
	account: Id<Account>,
	client: &ClientDescription,
) -> rpc::Result<()> {
	let db = services.db();

	if exists(db, account).await? {
		return Ok(());
	}

	if services.invite_only() && !is_admitted(db, account).await? {
		return Err(invite_required());
	}

	let services = &services.with_pricing(db).await?;
	let email = super::primary_email(db, account).await?;
	let (base, name) = slug_and_name(email.as_deref());

	for attempt in 1..=FRIENDLY_SLUGS + RANDOM_SLUGS {
		let slug = candidate_slug(&base, attempt)?;

		if super::account::check_organization_slug(&slug).is_err() {
			continue;
		}

		match create(services, account, &slug, &name, client).await {
			Ok(()) => return Ok(()),
			// Another first request made it, or the slug is someone
			// else's: look again before trying the next one.
			Err(error) if taken(&error) => {
				if exists(db, account).await? {
					return Ok(());
				}
			}
			Err(error) => return Err(super::account::auth_error(error)),
		}
	}

	Err(rpc::Error::server(format!(
		"{RANDOM_SLUGS} random slugs for a personal organisation were all taken, so the server's \
		 randomness is broken"
	)))
}

/// Ensures `account`'s personal organisation exists inside an already-open
/// transaction `tx` (used by `redeem_cloud_invite` so SQLite's single test
/// connection never deadlocks and Postgres never aborts the transaction on a
/// taken slug). One it makes starts the control plane's trial when `trial`
/// is set; the caller clears it when it grants a plan of its own.
pub(crate) async fn ensure_in_tx(
	tx: &Tx,
	services: &Services,
	account: Id<Account>,
	client: &str,
	trial: bool,
) -> rpc::Result<Org> {
	if let Some(existing) = Org::personal(tx, account).await? {
		return Ok(existing);
	}

	let email = super::primary_email(tx, account).await?;
	let (base, name) = slug_and_name(email.as_deref());

	for attempt in 1..=FRIENDLY_SLUGS + RANDOM_SLUGS {
		let slug = candidate_slug(&base, attempt)?;

		if super::account::check_organization_slug(&slug).is_err() {
			continue;
		}

		if super::organizations::slug_in_use(tx, &slug).await? {
			continue;
		}

		let mut organization = Org::create(
			tx,
			NewOrg {
				slug: &slug,
				name: &name,
				plan: services.shipping().starting_plan(),
				personal_owner: Some(account),
				owner: account,
			},
		)
		.await
		.map_err(|error| {
			if taken(&error) {
				rpc::Error::Contended
			} else {
				super::account::auth_error(error)
			}
		})?;
		audit::record(
			tx,
			&audit::Actor::Person(account),
			"organization.create_personal",
			Some(organization.id),
			None,
			Some(slug),
			client,
		)
		.await?;

		if trial {
			super::plans::start_trial(tx, services, &mut organization)
				.await
				.map_err(super::retry_conflict)?;
		}

		return Ok(organization);
	}

	Err(rpc::Error::server(format!(
		"{RANDOM_SLUGS} random slugs for a personal organisation were all taken, so the server's \
		 randomness is broken"
	)))
}

fn slug_and_name(email: Option<&str>) -> (String, String) {
	let base = base_slug(email);
	let name = email
		.and_then(|email| email.split('@').next())
		.filter(|local| !local.is_empty())
		.unwrap_or("Personal")
		.to_owned();
	(base, name)
}

fn candidate_slug(base: &str, attempt: u32) -> rpc::Result<String> {
	if attempt == 1 {
		Ok(base.to_owned())
	} else if attempt <= FRIENDLY_SLUGS {
		Ok(suffixed(base, &attempt.to_string()))
	} else {
		let random = super::secret::random_hex(RANDOM_SUFFIX_BYTES)
			.map_err(|_| rpc::Error::server("the server has no randomness to name with"))?;
		Ok(suffixed(base, &random))
	}
}

async fn exists(db: &impl leptoskit_db::Read, account: Id<Account>) -> rpc::Result<bool> {
	Ok(crate::tables::Tenant::query()
		.filter(|row| row.personal_owner.eq(Some(account)))
		.count(db)
		.await?
		> 0)
}

/// Whether `error` is a slug or a personal organisation someone else has:
/// a race another request won, or a slug to pass over.
fn taken(error: &AuthError) -> bool {
	match error {
		AuthError::SlugTaken => true,
		AuthError::Db(error) => error.is_conflict(),
		_ => false,
	}
}

/// The organisation, its owner, the audit entry, and the control plane's
/// trial, in one transaction.
async fn create(
	services: &Services,
	account: Id<Account>,
	slug: &str,
	name: &str,
	client: &ClientDescription,
) -> Result<(), AuthError> {
	let tx = services.db().begin().await?;
	let result = async {
		let mut organization = Org::create(
			&tx,
			NewOrg {
				slug,
				name,
				plan: services.shipping().starting_plan(),
				personal_owner: Some(account),
				owner: account,
			},
		)
		.await?;
		audit::record(
			&tx,
			&audit::Actor::Person(account),
			"organization.create_personal",
			Some(organization.id),
			None,
			Some(slug.to_owned()),
			&client.0,
		)
		.await?;
		Ok(super::plans::start_trial(&tx, services, &mut organization).await?)
	}
	.await;

	match result {
		Ok(()) => Ok(tx.commit().await?),
		Err(error) => {
			// The transaction is dropped unfinished, which rolls it back.
			drop(tx);
			Err(error)
		}
	}
}

/// The slug to start from: the address's local part made a slug, or
/// `personal`.
fn base_slug(email: Option<&str>) -> String {
	email
		.and_then(|email| email.split('@').next())
		.and_then(|local| crate::slug::Slug::suggest(local).ok())
		.map(|slug| slug.as_str().to_owned())
		.filter(|slug| slug.len() >= crate::slug::SLUG_MIN_LEN)
		.unwrap_or_else(|| "personal".to_owned())
}

/// `base` with `-<suffix>`, cut so the whole stays a slug's length.
fn suffixed(base: &str, suffix: &str) -> String {
	let suffix = format!("-{suffix}");
	let keep = crate::slug::SLUG_MAX_LEN.saturating_sub(suffix.len());
	let mut stem: String = base.chars().take(keep).collect();

	while stem.ends_with('-') {
		stem.pop();
	}

	format!("{stem}{suffix}")
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn slugs_come_from_the_address() {
		assert_eq!(base_slug(Some("ana@example.com")), "ana");
		assert_eq!(
			base_slug(Some("Ana.Lima+cloud@example.com")),
			"ana-lima-cloud"
		);
		assert_eq!(base_slug(Some("42@example.com")), "personal");
		assert_eq!(base_slug(Some("jo@example.com")), "personal");
		assert_eq!(base_slug(None), "personal");
		assert_eq!(suffixed("ana", "2"), "ana-2");
		assert_eq!(suffixed(&"a".repeat(40), "12").len(), 40);

		// A long stem is cut, and never left ending in a hyphen.
		let random = suffixed(&"ab-".repeat(20), "0123456789");
		assert_eq!(random, format!("{}-0123456789", "ab-".repeat(9) + "ab"));
		assert!(crate::slug::Slug::parse(&random).is_ok(), "{random}");
		assert!(random.len() <= crate::slug::SLUG_MAX_LEN);
	}
}
