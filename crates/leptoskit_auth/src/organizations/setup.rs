//! Setup links: an organization's owner sends its IT admin a link to set up
//! its domains, single sign-on, or directory sync without making them a
//! member, as other auth services' setup links do. Only [`MANAGE_SSO`] makes
//! one, after a fresh sign-in, since whoever sets up single sign-on decides
//! who signs in as anyone at the organization's domains.
//!
//! The IT admin signs in, or signs up with an emailed code, so each change
//! has a person behind it in the audit trail and the same fresh-sign-in
//! checks as an owner's. The first person to open the link signed in claims
//! it, and only they may use it after; a link sent to an address needs it
//! confirmed on their account. It works for seven days, until an owner
//! ends it, or until the IT admin says they're done, and an organization
//! has one at a time.
//!
//! Holding a link isn't a membership: the app's own checks of who is in the
//! organization never see the IT admin, so they can't reach its data.

use std::time::Duration;

use chrono::TimeDelta;
use leptoskit_db::Email;
use leptoskit_db::Id;

use super::server::permit;
use crate::ActiveOrganization;
use crate::Auth;
use crate::AuthError;
use crate::CreateSetupLink;
use crate::EventKind;
use crate::MANAGE_DOMAINS;
use crate::MANAGE_SSO;
use crate::NewSetupLink;
use crate::Organization;
use crate::RequestInfo;
use crate::Result;
use crate::SETUP_ROLE;
use crate::SessionToken;
use crate::SetupAccess;
use crate::SetupInvitation;
use crate::SetupLink;
use crate::SetupLinkInfo;
use crate::SetupLinkMade;
use crate::SetupParts;
use crate::SignedIn;
use crate::auth::finish;

/// What every setup link's token starts with.
const TOKEN_PREFIX: &str = "lksetup_";

/// How long a setup link works.
const LIFETIME: Duration = Duration::from_hours(7 * 24);

/// Setup links one organization may make in an hour.
const LINKS_PER_HOUR: u32 = 10;

/// What opening a link someone else opened is told.
const SOMEONE_ELSE: &str = "someone else opened this setup link: ask for a new one";

/// What opening a link sent to another address is told.
const OTHER_ADDRESS: &str = "this setup link is for another address: sign in with the one it was \
                             sent to";

/// A part of an organization's setup a link may cover.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(
	not(all(feature = "oauth", feature = "scim")),
	allow(
		dead_code,
		reason = "single sign-on and directory sync need their features"
	)
)]
pub(super) enum Part {
	Domains,
	Sso,
	Directory,
}

impl Part {
	fn covered_by(self, parts: SetupParts) -> bool {
		match self {
			Self::Domains => parts.domains,
			Self::Sso => parts.sso,
			Self::Directory => parts.directory,
		}
	}
}

/// A link's parts, read from its row.
fn parts_of(link: &SetupLink) -> SetupParts {
	SetupParts {
		domains: link.domains,
		sso: link.sso,
		directory: link.directory,
	}
}

/// What the parts set up, in words, for the email.
fn described(parts: SetupParts) -> String {
	let named: Vec<&str> = [
		(parts.domains, "its domains"),
		(parts.sso, "single sign-on"),
		(parts.directory, "directory sync"),
	]
	.into_iter()
	.filter_map(|(wanted, name)| wanted.then_some(name))
	.collect();

	match named.as_slice() {
		[] => String::new(),
		[one] => (*one).to_owned(),
		[rest @ .., last] => format!("{} and {last}", rest.join(", ")),
	}
}

/// The organization as a link's IT admin sets it up.
fn access(row: &Organization, parts: SetupParts) -> ActiveOrganization {
	ActiveOrganization {
		id: row.id,
		slug: row.slug.clone(),
		name: row.name.clone(),
		image_url: row.image_url.clone(),
		role: SETUP_ROLE.to_owned(),
		permissions: permissions_for(parts),
	}
}

/// The permissions a link's parts need, as its IT admin's
/// [`ActiveOrganization`] shows them.
fn permissions_for(parts: SetupParts) -> Vec<String> {
	let mut permissions = Vec::new();

	if parts.domains {
		permissions.push(MANAGE_DOMAINS.to_owned());
	}

	if parts.sso || parts.directory {
		permissions.push(MANAGE_SSO.to_owned());
	}

	permissions
}

impl Auth {
	/// Allows `me` to do what `permission` lets a member do in
	/// `organization`, or what a setup link of theirs for `part` lets
	/// them: a role with the permission, or a link they opened that covers
	/// the part and hasn't expired. `part` is `None` for what only members
	/// may do.
	///
	/// # Errors
	///
	/// [`AuthError::NotFound`] when they're neither in it nor hold a link
	/// for it; [`AuthError::OrganizationRefused`] when their role may not,
	/// and no link of theirs lets them; when the database fails.
	pub(super) async fn authority(
		&self,
		me: &SignedIn,
		organization: Id<Organization>,
		permission: &str,
		part: Option<Part>,
	) -> Result<Organization> {
		let options = self.organization_options()?;

		let refused = match self.membership_for(me, organization).await {
			Ok((row, mine)) => match permit(options, &mine, permission) {
				Ok(()) => return Ok(row),
				Err(refused) => refused,
			},

			Err(refused @ (AuthError::NotFound | AuthError::OrganizationPolicy(_))) => refused,
			Err(other) => return Err(other),
		};

		let Some(part) = part else {
			return Err(refused);
		};

		match self.held_link(me, organization).await? {
			Some(link) if part.covered_by(parts_of(&link)) => {
				Organization::find(&self.inner.db, organization)
					.await?
					.ok_or(AuthError::NotFound)
			}
			Some(_) if matches!(refused, AuthError::NotFound) => Err(
				AuthError::organization_refused("your setup link doesn't cover that"),
			),
			_ => Err(refused),
		}
	}

	/// The unexpired setup link for `organization` that `me` opened.
	async fn held_link(
		&self,
		me: &SignedIn,
		organization: Id<Organization>,
	) -> Result<Option<SetupLink>> {
		let now = leptoskit_db::now();

		Ok(SetupLink::query()
			.filter(|link| {
				link.organization_id.eq(organization)
					& link.account_id.eq(me.account)
					& link.expires_at.gt(now)
			})
			.first(&self.inner.db)
			.await?)
	}

	/// `organization`'s setup link, while it works, for those who may make
	/// one.
	///
	/// # Errors
	///
	/// [`AuthError::NotFound`] when `me` isn't in it;
	/// [`AuthError::OrganizationRefused`] when their role may not;
	/// [`AuthError::Unsupported`] when the app has no organizations; when
	/// the database fails.
	pub async fn setup_link(
		&self,
		me: &SignedIn,
		organization: Id<Organization>,
	) -> Result<Option<SetupLinkInfo>> {
		self.authority(me, organization, MANAGE_SSO, None).await?;
		self.current_link(organization).await
	}

	/// `organization`'s setup link, while it works.
	pub(super) async fn current_link(
		&self,
		organization: Id<Organization>,
	) -> Result<Option<SetupLinkInfo>> {
		let now = leptoskit_db::now();
		let link = SetupLink::query()
			.filter(|link| link.organization_id.eq(organization) & link.expires_at.gt(now))
			.first(&self.inner.db)
			.await?;

		match link {
			Some(link) => Ok(Some(self.link_info(link).await?)),
			None => Ok(None),
		}
	}

	/// Makes a setup link for `organization`'s IT admin, after a fresh
	/// sign-in, and emails it to [`CreateSetupLink::email`] when there is one.
	/// It replaces the organization's older link, which stops working at
	/// once, even for whoever opened it. Its address is in the answer this
	/// once.
	///
	/// # Errors
	///
	/// [`AuthError::OrganizationRefused`] when it sets up nothing, or a
	/// part the server can't (single sign-on needs `oauth`, and directory
	/// sync `scim`); [`AuthError::InvalidEmail`];
	/// [`AuthError::AddressNotAllowed`] when the app's address rules refuse
	/// it; [`AuthError::StepUpRequired`] or [`AuthError::Reauthenticate`]
	/// without a fresh sign-in; [`AuthError::RateLimited`] past ten an hour
	/// for the organization; [`AuthError::Config`] without an origin;
	/// [`AuthError::Mail`] when it couldn't be sent; as
	/// [`Auth::setup_link`].
	pub async fn create_setup_link(
		&self,
		me: &SignedIn,
		organization: Id<Organization>,
		new: &CreateSetupLink,
		request: &RequestInfo,
	) -> Result<SetupLinkMade> {
		let address = self.checked_setup_link(new)?;
		let row = self.authority(me, organization, MANAGE_SSO, None).await?;
		self.require_fresh(&self.inner.db, me).await?;
		self.make_setup_link(&row, new.parts, address, Some(me.account), request)
			.await
	}

	/// The address `new` sends its link to, if any, once it checks out.
	pub(super) fn checked_setup_link(&self, new: &CreateSetupLink) -> Result<Option<Email>> {
		self.organization_options()?;

		if self.inner.origin.is_none() {
			return Err(AuthError::Config(
				"setup links link to the site: set `[auth] origin`".into(),
			));
		}

		let parts = new.parts;

		if parts.is_empty() {
			return Err(AuthError::organization_refused(
				"a setup link must set up something",
			));
		}

		if (parts.sso && !cfg!(feature = "oauth")) || (parts.directory && !cfg!(feature = "scim")) {
			return Err(AuthError::organization_refused(
				"this app can't set that up",
			));
		}

		let address = new
			.email
			.as_deref()
			.map(str::trim)
			.filter(|email| !email.is_empty())
			.map(|email| Email::parse(email).map_err(|_| AuthError::InvalidEmail))
			.transpose()?;

		if let Some(address) = &address {
			self.check_address(address)?;
		}

		Ok(address)
	}

	/// Makes a setup link for `parts` of `organization`, emailed to
	/// `address` when there is one, for `by`: a member, whom the link and
	/// its email name, or `None` for an operator, when they name the app.
	pub(super) async fn make_setup_link(
		&self,
		row: &Organization,
		parts: SetupParts,
		address: Option<Email>,
		by: Option<Id<crate::Account>>,
		request: &RequestInfo,
	) -> Result<SetupLinkMade> {
		let options = self.organization_options()?;
		let origin = self.inner.origin.clone().ok_or_else(|| {
			AuthError::Config("setup links link to the site: set `[auth] origin`".into())
		})?;
		let db = &self.inner.db;
		let organization = row.id;
		let id = organization.uuid();
		self.limit(
			&[b"setup-links", id.as_bytes()],
			crate::Limit::new(LINKS_PER_HOUR, Duration::from_hours(1)),
		)
		.await?;
		let token = format!("{TOKEN_PREFIX}{}", SessionToken::generate()?.expose());
		let lifetime =
			TimeDelta::from_std(LIFETIME).map_err(|_| AuthError::Config("too long".into()))?;
		let tx = db.begin().await?;
		let result = async {
			// One link per organization: a new one ends the old.
			SetupLink::query()
				.filter(|old| old.organization_id.eq(organization))
				.delete(&tx)
				.await?;
			let link = NewSetupLink {
				organization_id: organization,
				token_hash: crate::secrets::digest_plain(token.as_bytes()),
				token_hint: token[token.len() - 4..].to_owned(),
				email: address.clone(),
				domains: parts.domains,
				sso: parts.sso,
				directory: parts.directory,
				account_id: None,
				claimed_at: None,
				expires_at: leptoskit_db::now() + lifetime,
				created_by: by,
			}
			.insert(&tx)
			.await?;
			self.record(
				&tx,
				by.or(request.actor),
				EventKind::SetupLinkCreated,
				Some(&row.name),
				request,
			)
			.await?;
			Ok(link)
		}
		.await;
		let link = finish(tx, result).await?;
		let page = &options.setup_page;
		let separator = if page.contains('?') { '&' } else { '?' };
		let url = format!(
			"{}{page}{separator}setup={token}",
			origin.trim_end_matches('/')
		);

		if let Some(address) = &address {
			let inviter = match by {
				Some(account) => crate::mfa::primary_email(db, account).await?,
				None => None,
			};

			let rendered = self
				.inner
				.email_renderer
				.setup_link(&crate::SetupLinkEmail {
					app_name: &self.inner.app_name,
					recipient: Some(address.as_str()),
					organization: &row.name,
					inviter: inviter.as_deref(),
					parts: &described(parts),
					link: &url,
					expires_days: LIFETIME.as_secs().div_ceil(24 * 60 * 60),
				});
			self.inner
				.mailer
				.send(crate::Mail {
					to: address.to_string(),
					subject: rendered.subject,
					text: rendered.text,
					html: rendered.html,
				})
				.await?;
		}

		Ok(SetupLinkMade {
			link: url,
			emailed: address.is_some(),
			setup: self.link_info(link).await?,
		})
	}

	/// Ends `organization`'s setup link before it expires: whoever opened
	/// it can't use it any more.
	///
	/// # Errors
	///
	/// [`AuthError::NotFound`] when it has none; as [`Auth::setup_link`].
	pub async fn revoke_setup_link(
		&self,
		me: &SignedIn,
		organization: Id<Organization>,
		request: &RequestInfo,
	) -> Result<()> {
		let row = self.authority(me, organization, MANAGE_SSO, None).await?;
		self.end_link(
			Some(me.account),
			&row,
			None,
			EventKind::SetupLinkRevoked,
			request,
		)
		.await
	}

	/// What the setup link whose token is `token` asks of whoever opens
	/// it, for `me` if someone is signed in. It works signed out, so the
	/// page can say what it's for before they sign in.
	///
	/// # Errors
	///
	/// [`AuthError::NotFound`] when no link has the token, or it expired;
	/// [`AuthError::Unsupported`] when the app has no organizations; when
	/// the database fails.
	pub async fn setup_invitation(
		&self,
		me: Option<&SignedIn>,
		token: &str,
	) -> Result<SetupInvitation> {
		self.organization_options()?;
		let link = self.link_for(token).await?;
		let db = &self.inner.db;
		let row = Organization::find(db, link.organization_id)
			.await?
			.ok_or(AuthError::NotFound)?;

		let invited_by = match link.created_by {
			Some(account) => crate::mfa::primary_email(db, account)
				.await?
				.and_then(|address| Email::parse(&address).ok()),
			None => None,
		};

		let parts = parts_of(&link);
		let yours = me.is_some_and(|me| link.account_id == Some(me.account));

		Ok(SetupInvitation {
			organization_id: row.id,
			access: yours.then(|| access(&row, parts)),
			organization: row.name,
			image_url: row.image_url,
			parts,
			email: link.email,
			invited_by,
			expires_at: link.expires_at,
			claimed: link.account_id.is_some(),
			yours,
		})
	}

	/// Opens the setup link whose token is `token` for `me`, who may set up
	/// what it covers from then on, until it expires or ends. Opening it
	/// again is fine; only the first person to open it may.
	///
	/// # Errors
	///
	/// [`AuthError::NotFound`] when no link has the token, or it expired;
	/// [`AuthError::OrganizationRefused`] when someone else opened it, or
	/// it was sent to an address `me` hasn't confirmed; when the database
	/// fails.
	pub async fn claim_setup_link(
		&self,
		me: &SignedIn,
		token: &str,
		request: &RequestInfo,
	) -> Result<SetupAccess> {
		self.organization_options()?;
		let link = self.link_for(token).await?;
		let db = &self.inner.db;

		match link.account_id {
			Some(account) if account == me.account => {}
			Some(_) => return Err(AuthError::organization_refused(SOMEONE_ELSE)),
			None => {
				if let Some(address) = &link.email
					&& !self.has_confirmed(me.account, address).await?
				{
					return Err(AuthError::organization_refused(OTHER_ADDRESS));
				}

				let row = Organization::find(db, link.organization_id)
					.await?
					.ok_or(AuthError::NotFound)?;
				let tx = db.begin().await?;
				let result = async {
					// Only while no one has: two people opening it at once
					// can't both have it.
					let claimed = SetupLink::update()
						.filter(|row| row.id.eq(link.id) & row.account_id.is_null())
						.set(|row| row.account_id, Some(me.account))
						.set(|row| row.claimed_at, Some(leptoskit_db::now()))
						.run(&tx)
						.await?;

					if claimed == 0 {
						return Err(AuthError::organization_refused(SOMEONE_ELSE));
					}

					self.record(
						&tx,
						Some(me.account),
						EventKind::SetupLinkClaimed,
						Some(&row.name),
						request,
					)
					.await
				}
				.await;
				finish(tx, result).await?;
			}
		}

		let row = Organization::find(db, link.organization_id)
			.await?
			.ok_or(AuthError::NotFound)?;
		let parts = parts_of(&link);

		Ok(SetupAccess {
			organization: access(&row, parts),
			parts,
			expires_at: link.expires_at,
		})
	}

	/// Ends the setup link for `organization` that `me` opened, once they
	/// say they're done.
	///
	/// # Errors
	///
	/// [`AuthError::NotFound`] when they hold none for it; when the
	/// database fails.
	pub async fn finish_setup(
		&self,
		me: &SignedIn,
		organization: Id<Organization>,
		request: &RequestInfo,
	) -> Result<()> {
		self.organization_options()?;
		let row = Organization::find(&self.inner.db, organization)
			.await?
			.ok_or(AuthError::NotFound)?;
		self.end_link(
			Some(me.account),
			&row,
			Some(me.account),
			EventKind::SetupFinished,
			request,
		)
		.await
	}

	/// Deletes `organization`'s setup link, only the one `holder` opened
	/// when there's one, and records `kind` for `actor`.
	pub(super) async fn end_link(
		&self,
		actor: Option<Id<crate::Account>>,
		organization: &Organization,
		holder: Option<Id<crate::Account>>,
		kind: EventKind,
		request: &RequestInfo,
	) -> Result<()> {
		let id = organization.id;
		let tx = self.inner.db.begin().await?;
		let result = async {
			let ended = SetupLink::query()
				.filter(|link| match holder {
					Some(holder) => link.organization_id.eq(id) & link.account_id.eq(holder),
					None => link.organization_id.eq(id),
				})
				.delete(&tx)
				.await?;

			if ended == 0 {
				return Err(AuthError::NotFound);
			}

			self.record(&tx, actor, kind, Some(&organization.name), request)
				.await
		}
		.await;
		finish(tx, result).await
	}

	/// The unexpired link whose token is `token`.
	async fn link_for(&self, token: &str) -> Result<SetupLink> {
		let token = token.trim();

		if !token.starts_with(TOKEN_PREFIX) {
			return Err(AuthError::NotFound);
		}

		let hash = crate::secrets::digest_plain(token.as_bytes());
		let now = leptoskit_db::now();

		SetupLink::query()
			.filter(|link| link.token_hash.eq(hash.clone()) & link.expires_at.gt(now))
			.first(&self.inner.db)
			.await?
			.ok_or(AuthError::NotFound)
	}

	/// `link` as those who may make one see it.
	async fn link_info(&self, link: SetupLink) -> Result<SetupLinkInfo> {
		let db = &self.inner.db;
		let address_of = async |account: Option<Id<crate::Account>>| -> Result<Option<Email>> {
			Ok(match account {
				Some(account) => crate::mfa::primary_email(db, account)
					.await?
					.and_then(|address| Email::parse(&address).ok()),
				None => None,
			})
		};

		Ok(SetupLinkInfo {
			id: link.id,
			token_hint: link.token_hint.clone(),
			parts: parts_of(&link),
			claimed_by: address_of(link.account_id).await?,
			claimed_at: link.claimed_at,
			expires_at: link.expires_at,
			created_by: address_of(link.created_by).await?,
			created_at: link.created_at,
			email: link.email,
		})
	}
}

#[cfg(test)]
mod tests {
	use super::Part;
	use super::described;
	use super::permissions_for;
	use crate::SetupParts;

	#[test]
	fn parts_read_as_words() {
		let all = SetupParts {
			domains: true,
			sso: true,
			directory: true,
		};

		assert_eq!(
			described(all),
			"its domains, single sign-on and directory sync"
		);
		assert_eq!(
			described(SetupParts {
				domains: false,
				..all
			}),
			"single sign-on and directory sync"
		);
		assert_eq!(
			described(SetupParts {
				sso: true,
				..SetupParts::default()
			}),
			"single sign-on"
		);
	}

	#[test]
	fn a_link_covers_only_its_parts() {
		let directory = SetupParts {
			directory: true,
			..SetupParts::default()
		};

		assert!(Part::Directory.covered_by(directory));
		assert!(!Part::Sso.covered_by(directory));
		assert!(!Part::Domains.covered_by(directory));
		assert_eq!(permissions_for(directory), ["sso:manage"]);
		assert_eq!(
			permissions_for(SetupParts {
				domains: true,
				..directory
			}),
			["domains:manage", "sso:manage"]
		);
	}
}
