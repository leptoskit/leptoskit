//! The signed-in person's email addresses: adding one with a code sent to
//! it, choosing which one the account's mail goes to, and removing one.
//!
//! An address is added only once a code sent to it comes back, so no one
//! can claim an address they don't receive mail at. A code proving an
//! address another account already has offers to merge that account
//! instead, when email codes sign in here: whoever receives its mail can
//! sign in to it anyway.

use leptoskit_db::Connection;
use leptoskit_db::Email;
use leptoskit_db::Id;

use crate::Account;
use crate::Auth;
use crate::AuthError;
use crate::Challenge;
use crate::EmailAddress;
use crate::EmailConfirmed;
use crate::EmailInfo;
use crate::EventKind;
use crate::Mail;
use crate::NewChallenge;
use crate::NewEmailAddress;
use crate::Purpose;
use crate::RequestInfo;
use crate::Result;
use crate::SignedIn;
use crate::auth::finish;
use crate::events::record;
use crate::mfa::primary_email;
use crate::secrets;

impl Auth {
	/// The account's email addresses: the primary one first, then the
	/// oldest.
	///
	/// # Errors
	///
	/// When the database fails.
	pub async fn emails(&self, account: Id<Account>) -> Result<Vec<EmailInfo>> {
		let mut emails = EmailAddress::query()
			.filter(|email| email.account_id.eq(account))
			.order_by(|email| email.created_at.asc())
			.all(&self.inner.db)
			.await?;
		emails.sort_by_key(|email| !email.is_primary);
		Ok(emails.into_iter().map(EmailInfo::from).collect())
	}

	/// Emails a code to `address`, which the signed-in person is adding to
	/// their account, after a fresh sign-in or step-up. An earlier code for
	/// another address stops working. [`Auth::confirm_email`] takes the code.
	///
	/// The answer is the same whether or not another account has the
	/// address: only the code says so, to whoever receives it.
	///
	/// # Errors
	///
	/// [`AuthError::InvalidEmail`], [`AuthError::AlreadyAdded`] when the
	/// account already has it, [`AuthError::RateLimited`] by the same limits
	/// as sign-in codes, [`AuthError::Mail`], or as [`Auth::begin_totp`] when
	/// the session isn't fresh.
	pub async fn add_email(
		&self,
		me: &SignedIn,
		address: &str,
		request: &RequestInfo,
	) -> Result<()> {
		let address = Email::parse(address).map_err(|_| AuthError::InvalidEmail)?;
		self.check_address(&address)?;
		let db = &self.inner.db;
		self.require_fresh(db, me).await?;
		let limits = self.inner.limits;

		if let Some(ip) = request.limit_ip_text() {
			self.limit(&[b"email-code-ip", ip.as_bytes()], limits.code_per_ip)
				.await?;
		}

		self.limit(
			&[b"email-code-address", address.as_bytes()],
			limits.code_per_address,
		)
		.await?;
		let added = EmailAddress::query()
			.filter(|email| {
				email.address.eq(&address)
					& email.account_id.eq(me.account)
					& email.verified_at.is_not_null()
			})
			.count(db)
			.await?;

		if added > 0 {
			return Err(AuthError::AlreadyAdded);
		}

		let code = secrets::generate_code()?;
		let account = me.account.uuid();
		// The hash covers the code as typed codes are checked: normalized.
		let typed = secrets::normalize_code(&code).unwrap_or_default();
		let hash = self
			.inner
			.keys
			.hash(&add_email_parts(account.as_bytes(), &address, &typed));
		let ttl = self.inner.codes.lifetime;
		let expires_at = leptoskit_db::now() + crate::sessions::lifetime(ttl)?;
		let subject = add_email_subject(me.account);
		let tx = db.begin().await?;
		let result = async {
			Challenge::update()
				.filter(|row| {
					row.purpose.eq(Purpose::AddEmail)
						& row.subject.eq(subject.clone())
						& row.used_at.is_null()
				})
				.set(|row| row.used_at, Some(leptoskit_db::now()))
				.run(&tx)
				.await?;
			NewChallenge {
				purpose: Purpose::AddEmail,
				subject: subject.clone(),
				secret_hash: hash,
				state: None,
				attempts: 0,
				expires_at,
				used_at: None,
			}
			.insert(&tx)
			.await?;
			Ok(())
		}
		.await;
		finish(tx, result).await?;

		let rendered = self
			.inner
			.email_renderer
			.confirm_email_code(&crate::SignInCodeEmail {
				app_name: &self.inner.app_name,
				origin: self.inner.origin.as_deref(),
				recipient: address.as_str(),
				code: &code,
				expires_minutes: ttl.as_secs().div_ceil(60),
			});
		self.inner
			.mailer
			.send(Mail {
				to: address.to_string(),
				subject: rendered.subject,
				text: rendered.text,
				html: rendered.html,
			})
			.await?;
		Ok(())
	}

	/// Adds `address` to the signed-in account with the code
	/// [`Auth::add_email`] sent it. It becomes the primary address when the
	/// account has none.
	///
	/// When another account already has the address, the code proved the
	/// person receives its mail, which signs in to that account: it offers
	/// to merge that account into this one instead, as connecting its
	/// provider would, and [`Auth::merge_offer`] describes it.
	///
	/// # Errors
	///
	/// [`AuthError::InvalidCode`] for a wrong, expired, used, or
	/// over-guessed code, without saying which; [`AuthError::RateLimited`];
	/// or [`AuthError::EmailInUse`] when another account has the address and
	/// email codes don't sign in here.
	pub async fn confirm_email(
		&self,
		me: &SignedIn,
		address: &str,
		code: &str,
		request: &RequestInfo,
	) -> Result<EmailConfirmed> {
		let address = Email::parse(address).map_err(|_| AuthError::InvalidEmail)?;
		self.limit_code_checks(request).await?;
		let code = secrets::normalize_code(code).unwrap_or_default();
		let account = me.account.uuid();
		let challenge = self
			.check_code(
				Purpose::AddEmail,
				&add_email_subject(me.account),
				&add_email_parts(account.as_bytes(), &address, &code),
			)
			.await?
			.ok_or(AuthError::InvalidCode)?;
		let tx = self.inner.db.begin().await?;
		let result = async {
			self.claim_code(&tx, &challenge).await?;
			let existing = EmailAddress::query()
				.filter(|email| email.address.eq(&address))
				.first(&tx)
				.await?;
			let now = leptoskit_db::now();

			let row = match existing {
				Some(row) if row.account_id == me.account => {
					EmailAddress::update()
						.filter(|update| update.id.eq(row.id))
						.set(|update| update.verified_at, Some(now))
						.run(&tx)
						.await?;
					row.id
				}

				Some(row) if row.verified_at.is_some() => {
					return Ok(Err(row.account_id));
				}

				// Another account named it without proving it: proving it
				// here is what makes it someone's.
				other => {
					if let Some(row) = other {
						EmailAddress::query()
							.filter(|email| email.id.eq(row.id))
							.delete(&tx)
							.await?;
					}

					NewEmailAddress {
						account_id: me.account,
						address: address.clone(),
						verified_at: Some(now),
						is_primary: false,
					}
					.insert(&tx)
					.await?
					.id
				}
			};

			if primary_email(&tx, me.account).await?.is_none() {
				make_primary(&tx, me.account, row).await?;
			}

			record(&tx, Some(me.account), EventKind::EmailAdded, request).await?;
			Ok(Ok(EmailAddress::get(&tx, row).await?))
		}
		.await;

		match finish(tx, result).await? {
			Ok(added) => {
				self.notify(
					me.account,
					"An email address was added",
					&format!(
						"{} was added to your account. If you didn't add it, sign in, remove it, \
						 and sign out everywhere.",
						added.address
					),
				)
				.await;
				Ok(EmailConfirmed::Added(added.into()))
			}

			Err(_) if !self.allows_method("email") => Err(AuthError::EmailInUse),
			Err(other) => {
				self.offer_merge(me, other, "email").await?;
				Ok(EmailConfirmed::Merge)
			}
		}
	}

	/// Sends the account's mail to another of its confirmed addresses,
	/// after a fresh sign-in or step-up. The old one hears about it.
	///
	/// # Errors
	///
	/// [`AuthError::NotFound`] for an address that isn't theirs or isn't
	/// confirmed, or as [`Auth::begin_totp`] when the session isn't fresh.
	pub async fn make_email_primary(
		&self,
		me: &SignedIn,
		id: Id<EmailAddress>,
		request: &RequestInfo,
	) -> Result<()> {
		self.require_fresh(&self.inner.db, me).await?;
		let tx = self.inner.db.begin().await?;
		let result = async {
			let email = their_email(&tx, me, id).await?;

			if email.verified_at.is_none() {
				return Err(AuthError::NotFound);
			}

			if email.is_primary {
				return Ok(None);
			}

			let old = primary_email(&tx, me.account).await?;
			make_primary(&tx, me.account, email.id).await?;
			record(
				&tx,
				Some(me.account),
				EventKind::PrimaryEmailChanged,
				request,
			)
			.await?;
			Ok(Some((old, email.address)))
		}
		.await;

		if let Some((Some(old), new)) = finish(tx, result).await? {
			self.notify_address(
				old,
				"Your primary email address changed",
				&format!(
					"Your account's mail now goes to {new}. If you didn't change it, sign in, make \
					 this address primary again, and sign out everywhere."
				),
			)
			.await;
		}

		Ok(())
	}

	/// Removes one of the signed-in person's addresses, after a fresh
	/// sign-in or step-up. The primary address goes only when it's the
	/// last, and the account must keep a way to sign in. The address
	/// removed hears about it, and so does the primary one.
	///
	/// # Errors
	///
	/// [`AuthError::NotFound`], [`AuthError::PrimaryEmail`] for the primary
	/// address while there are others, [`AuthError::LastSignInMethod`], or as
	/// [`Auth::begin_totp`] when the session isn't fresh.
	pub async fn remove_email(
		&self,
		me: &SignedIn,
		id: Id<EmailAddress>,
		request: &RequestInfo,
	) -> Result<()> {
		self.require_fresh(&self.inner.db, me).await?;
		let tx = self.inner.db.begin().await?;
		let result = async {
			let email = their_email(&tx, me, id).await?;

			if email.is_primary {
				let others = EmailAddress::query()
					.filter(|row| row.account_id.eq(me.account) & row.id.ne(email.id))
					.count(&tx)
					.await?;

				if others > 0 {
					return Err(AuthError::PrimaryEmail);
				}
			}

			EmailAddress::query()
				.filter(|row| row.id.eq(email.id))
				.delete(&tx)
				.await?;

			if self.sign_in_methods(&tx, me.account).await?.is_empty() {
				return Err(AuthError::LastSignInMethod);
			}

			record(&tx, Some(me.account), EventKind::EmailRemoved, request).await?;
			Ok(email)
		}
		.await;
		let removed = finish(tx, result).await?;
		let text = format!(
			"{} was removed from your account, and can no longer sign in to it. If you didn't \
			 remove it, sign in, add it again, and sign out everywhere.",
			removed.address
		);

		if removed.verified_at.is_some() {
			self.notify_address(
				removed.address.to_string(),
				"An email address was removed",
				&text,
			)
			.await;
		}

		self.notify(me.account, "An email address was removed", &text)
			.await;
		Ok(())
	}
}

impl From<EmailAddress> for EmailInfo {
	fn from(email: EmailAddress) -> Self {
		Self {
			id: email.id,
			email: email.address.to_string(),
			primary: email.is_primary,
			verified_at: email.verified_at,
			created_at: email.created_at,
		}
	}
}

/// The challenge subject of an address the account is adding: one at a
/// time per account.
fn add_email_subject(account: Id<Account>) -> String {
	format!("add-email:{account}")
}

/// What an add-email code's hash covers: the code, bound to the account and
/// the address, so it adds only that address to only that account.
fn add_email_parts<'a>(account: &'a [u8], address: &'a Email, code: &'a str) -> [&'a [u8]; 4] {
	[b"add-email", account, address.as_bytes(), code.as_bytes()]
}

/// One of the signed-in person's addresses.
async fn their_email(
	connection: &impl Connection,
	me: &SignedIn,
	id: Id<EmailAddress>,
) -> Result<EmailAddress> {
	EmailAddress::query()
		.filter(|row| row.id.eq(id) & row.account_id.eq(me.account))
		.first(connection)
		.await?
		.ok_or(AuthError::NotFound)
}

/// Makes `id` the account's only primary address.
async fn make_primary(
	connection: &impl Connection,
	account: Id<Account>,
	id: Id<EmailAddress>,
) -> Result<()> {
	EmailAddress::update()
		.filter(|row| row.account_id.eq(account) & row.id.ne(id))
		.set(|row| row.is_primary, false)
		.run(connection)
		.await?;
	EmailAddress::update()
		.filter(|row| row.id.eq(id))
		.set(|row| row.is_primary, true)
		.run(connection)
		.await?;
	Ok(())
}
