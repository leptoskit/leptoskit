//! An organization's directory sync over SCIM 2.0
//! ([RFC 7643](https://www.rfc-editor.org/rfc/rfc7643),
//! [RFC 7644](https://www.rfc-editor.org/rfc/rfc7644)): its identity
//! provider, such as Okta or Entra ID, adds its people, changes them, and
//! turns them off, as [WorkOS's directory sync](https://workos.com/docs/directory-sync)
//! and [Clerk's](https://clerk.com/changelog/2026-04-16-directory-sync.md)
//! do.
//!
//! Someone who may (`sso:manage`, owners only unless the app gives it to
//! another role) makes a token after a fresh sign-in, and enters it with
//! the base URL at the identity provider. Only its hash is kept, and a new
//! one replaces it at once.
//!
//! Provisioning follows single sign-on's rule: the directory vouches only
//! for addresses at the domains the organization proved by DNS. An active
//! user with such an address is joined to the account that has it
//! confirmed, or a new account; an unconfirmed claim on the address gives
//! way. The account joins the organization with its default role.
//!
//! Turning a user off, with `active: false` or by deleting it, disables an
//! account the organization manages, one whose primary address is at its
//! domains, and ends its sessions, keeping its membership and role for
//! when it's turned back on. Any other account leaves the organization
//! instead, unless it's the last owner. Turning the user back on enables
//! an account the directory disabled, never one an operator did.
//!
//! Users are the directory's alone: `Groups` lists none, and changing one
//! is refused with `501`, so an identity provider set to push groups says
//! so in its log.

use std::time::Duration;

use chrono::TimeDelta;
use leptoskit_db::Email;
use leptoskit_db::Id;
use leptoskit_db::Tx;
use serde_json::Map;
use serde_json::Value;
use serde_json::json;

use super::server::require_another_owner;
use super::setup::Part;
use crate::Account;
use crate::Auth;
use crate::AuthError;
use crate::DirectoryInfo;
use crate::DirectoryToken;
use crate::EmailAddress;
use crate::EventKind;
use crate::MANAGE_SSO;
use crate::Membership;
use crate::NewAccount;
use crate::NewEmailAddress;
use crate::NewScimDirectory;
use crate::NewScimUser;
use crate::OWNER_ROLE;
use crate::Organization;
use crate::OrganizationDirectory;
use crate::OrganizationDomain;
use crate::Profile;
use crate::RequestInfo;
use crate::Result;
use crate::ScimDirectory;
use crate::ScimUser;
use crate::SessionToken;
use crate::SignedIn;
use crate::auth::finish;

mod resource;

use resource::ENTERPRISE_SCHEMA;
use resource::Equals;
use resource::Fields;
use resource::GROUP_SCHEMA;
use resource::LIST_SCHEMA;
use resource::Problem;
use resource::USER_SCHEMA;

/// What a directory's token starts with, so secret scanners can tell it.
const TOKEN_PREFIX: &str = "lkscim_";

/// Requests one directory may make in a minute: enough for an identity
/// provider's first sync of a large company, paced as theirs are.
const REQUESTS_PER_MINUTE: u32 = 1200;

/// The users a page lists unless it asks for fewer.
const PAGE: u64 = 100;

/// The most users a page lists.
const MAX_PAGE: u64 = 200;

/// The largest body a SCIM request may have, in bytes.
pub const MAX_SCIM_BODY: usize = 64 * 1024;

/// The media type SCIM speaks.
pub const SCIM_CONTENT_TYPE: &str = "application/scim+json";

/// Why the directory disabled an account, as operators see it. Turning the
/// user back on enables only an account disabled for this reason.
const DEPROVISIONED: &str = "Deprovisioned by its organization's directory";

/// What a server error tells the identity provider: nothing about why.
const FAILED: &str = "the server couldn't do that; try again";

/// A request to an organization's SCIM endpoint,
/// `/auth/scim/{organization}/v2`, for [`Auth::scim`]. The axum routes
/// make it; a server on another framework makes its own.
#[derive(Clone, Default)]
pub struct ScimRequest {
	/// The HTTP method, such as `GET` or `PATCH`.
	pub method: String,
	/// The path below the base URL, such as `/Users` or `/Users/{id}`.
	pub path: String,
	/// The query's parameters, decoded, such as `filter`, `startIndex`, and
	/// `count`.
	pub query: Vec<(String, String)>,
	/// The `Authorization` header: `Bearer` and the token, or the token
	/// alone, as Okta may send it.
	pub authorization: Option<String>,
	/// The body, JSON for `POST`, `PUT`, and `PATCH`.
	pub body: Vec<u8>,
}

impl std::fmt::Debug for ScimRequest {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("ScimRequest")
			.field("method", &self.method)
			.field("path", &self.path)
			.field("query", &self.query)
			.finish_non_exhaustive()
	}
}

/// What [`Auth::scim`] answers, with a body of [`SCIM_CONTENT_TYPE`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScimResponse {
	/// The HTTP status.
	pub status: u16,
	/// The body, as JSON: `None` for `204 No Content`.
	pub body: Option<String>,
	/// A new user's address, for `201 Created`'s `Location`.
	pub location: Option<String>,
	/// How long to wait, for `429 Too Many Requests`'s `Retry-After`.
	pub retry_after: Option<Duration>,
}

impl ScimResponse {
	fn json(status: u16, body: &Value) -> Self {
		Self {
			status,
			body: Some(body.to_string()),
			location: None,
			retry_after: None,
		}
	}

	fn problem(problem: &Problem) -> Self {
		Self::json(problem.status, &problem.body())
	}
}

impl From<AuthError> for Problem {
	fn from(error: AuthError) -> Self {
		match error {
			AuthError::Db(error) if error.is_conflict() => {
				Problem::uniqueness("a user with this userName already exists")
			}

			AuthError::AddressNotAllowed(_) | AuthError::OrganizationRefused(_) => {
				Problem::invalid_value(error.to_string())
			}
			AuthError::NotFound => Problem::not_found("there's no such user"),
			_ => Problem::new(500, None, FAILED),
		}
	}
}

impl From<leptoskit_db::DbError> for Problem {
	fn from(error: leptoskit_db::DbError) -> Self {
		AuthError::Db(error).into()
	}
}

impl Auth {
	/// `organization`'s directory sync, for those who may set it up: the
	/// base URL to enter at the identity provider, the domains it
	/// provisions people at, and the directory, once it has a token.
	///
	/// # Errors
	///
	/// [`AuthError::NotFound`] when `me` isn't in it;
	/// [`AuthError::OrganizationRefused`] when their role may not;
	/// [`AuthError::Unsupported`] when the app has no organizations;
	/// [`AuthError::Config`] without `[auth] origin`; when the database
	/// fails.
	pub async fn organization_directory(
		&self,
		me: &SignedIn,
		organization: Id<Organization>,
	) -> Result<OrganizationDirectory> {
		self.authority(me, organization, MANAGE_SSO, Some(Part::Directory))
			.await?;
		self.directory_of(organization).await
	}

	/// Makes the token `organization`'s identity provider syncs its
	/// directory with, after a fresh sign-in, setting the directory up if
	/// it has none. It's shown this once; an older token stops working at
	/// once.
	///
	/// # Errors
	///
	/// [`AuthError::StepUpRequired`] or [`AuthError::Reauthenticate`]
	/// without a fresh sign-in; as [`Auth::organization_directory`].
	pub async fn create_directory_token(
		&self,
		me: &SignedIn,
		organization: Id<Organization>,
		request: &RequestInfo,
	) -> Result<DirectoryToken> {
		let row = self
			.authority(me, organization, MANAGE_SSO, Some(Part::Directory))
			.await?;
		self.require_fresh(&self.inner.db, me).await?;
		self.scim_base_url(organization)?;
		let token = format!("{TOKEN_PREFIX}{}", SessionToken::generate()?.expose());
		let hash = crate::secrets::digest_plain(token.as_bytes());
		let hint: String = token[token.len() - 4..].to_owned();
		let now = leptoskit_db::now();
		let tx = self.inner.db.begin().await?;
		let result = async {
			let replaced = ScimDirectory::update()
				.filter(|directory| directory.organization_id.eq(organization))
				.set(|directory| directory.token_hash, hash.clone())
				.set(|directory| directory.token_hint, hint.clone())
				.set(|directory| directory.token_created_at, now)
				.run(&tx)
				.await?;

			if replaced == 0 {
				NewScimDirectory {
					organization_id: organization,
					token_hash: hash.clone(),
					token_hint: hint.clone(),
					token_created_at: now,
					last_used_at: None,
					created_by: Some(me.account),
				}
				.insert(&tx)
				.await?;
			}

			self.record(
				&tx,
				Some(me.account),
				EventKind::DirectoryTokenCreated,
				Some(&row.name),
				request,
			)
			.await
		}
		.await;
		finish(tx, result).await?;

		Ok(DirectoryToken {
			token,
			directory: self.directory_of(organization).await?,
		})
	}

	/// Turns off `organization`'s directory sync: its token stops working,
	/// and the users it kept are forgotten. Their accounts and memberships
	/// stay as they are.
	///
	/// # Errors
	///
	/// [`AuthError::NotFound`] when it has none; as
	/// [`Auth::organization_directory`].
	pub async fn remove_directory(
		&self,
		me: &SignedIn,
		organization: Id<Organization>,
		request: &RequestInfo,
	) -> Result<()> {
		let row = self
			.authority(me, organization, MANAGE_SSO, Some(Part::Directory))
			.await?;
		let tx = self.inner.db.begin().await?;
		let result = async {
			let removed = ScimDirectory::query()
				.filter(|directory| directory.organization_id.eq(organization))
				.delete(&tx)
				.await?;

			if removed == 0 {
				return Err(AuthError::NotFound);
			}

			self.record(
				&tx,
				Some(me.account),
				EventKind::DirectoryRemoved,
				Some(&row.name),
				request,
			)
			.await
		}
		.await;
		finish(tx, result).await
	}

	/// Answers a request to `organization`'s SCIM endpoint, from its
	/// identity provider: discovery (`ServiceProviderConfig`,
	/// `ResourceTypes`, `Schemas`), and `Users`, listed with `eq` filters
	/// and pages, made, read, replaced, patched, and deleted. Every
	/// failure is a SCIM error, never an [`AuthError`].
	pub async fn scim(
		&self,
		organization: Id<Organization>,
		request: &ScimRequest,
		info: &RequestInfo,
	) -> ScimResponse {
		match self.serve_scim(organization, request, info).await {
			Ok(response) => response,
			Err(problem) => ScimResponse::problem(&problem),
		}
	}

	/// The SCIM base URL of `organization`'s directory.
	fn scim_base_url(&self, organization: Id<Organization>) -> Result<String> {
		let origin = self
			.inner
			.origin
			.as_deref()
			.ok_or_else(|| AuthError::Config("directory sync needs `[auth] origin`".into()))?;
		Ok(format!("{origin}/auth/scim/{organization}/v2"))
	}

	/// `organization`'s directory sync as those who set it up see it.
	async fn directory_of(&self, organization: Id<Organization>) -> Result<OrganizationDirectory> {
		let base_url = self.scim_base_url(organization)?;
		let domains = owned_domains(&self.inner.db, organization).await?;

		Ok(OrganizationDirectory {
			base_url,
			domains,
			directory: self.directory_info(organization).await?,
		})
	}

	/// `organization`'s directory, once it has one.
	pub(super) async fn directory_info(
		&self,
		organization: Id<Organization>,
	) -> Result<Option<DirectoryInfo>> {
		let db = &self.inner.db;
		let row = ScimDirectory::query()
			.filter(|directory| directory.organization_id.eq(organization))
			.first(db)
			.await?;
		Ok(match row {
			Some(row) => {
				let users = ScimUser::query()
					.filter(|user| user.directory_id.eq(row.id))
					.count(db)
					.await?;
				let active_users = ScimUser::query()
					.filter(|user| user.directory_id.eq(row.id) & user.active.eq(true))
					.count(db)
					.await?;
				Some(DirectoryInfo {
					id: row.id,
					token_hint: row.token_hint,
					token_created_at: row.token_created_at,
					last_used_at: row.last_used_at,
					users,
					active_users,
					created_at: row.created_at,
				})
			}
			None => None,
		})
	}

	async fn serve_scim(
		&self,
		organization: Id<Organization>,
		request: &ScimRequest,
		info: &RequestInfo,
	) -> Result<ScimResponse, Problem> {
		if self.inner.organizations.is_none() {
			return Err(Problem::not_found("this app has no organizations"));
		}

		let directory = self
			.scim_directory(organization, request.authorization.as_deref())
			.await?;
		let id = directory.id.uuid();

		if let Err(error) = self
			.limit(
				&[b"scim", id.as_bytes()],
				crate::Limit::new(REQUESTS_PER_MINUTE, Duration::from_mins(1)),
			)
			.await
		{
			return match error {
				AuthError::RateLimited { retry_after } => Ok(ScimResponse {
					retry_after: Some(retry_after),
					..ScimResponse::problem(&Problem::new(429, None, error.to_string()))
				}),
				error => Err(error.into()),
			};
		}

		if request.body.len() > MAX_SCIM_BODY {
			return Err(Problem::new(
				413,
				None,
				format!("a request's body may be {MAX_SCIM_BODY} bytes at most"),
			));
		}

		touch(&self.inner.db, &directory).await?;
		let base = self.scim_base_url(organization)?;
		let name = Organization::get(&self.inner.db, organization).await?.name;
		let scim = Directory {
			auth: self,
			row: &directory,
			organization: &name,
			base: &base,
			info,
		};

		match route(&request.method, &request.path)? {
			Route::Config => Ok(ok(&service_provider_config(&base))),
			Route::ResourceTypes(id) => Ok(ok(&described(resource_types(&base), id)?)),
			Route::Schemas(id) => Ok(ok(&described(schemas(&base), id)?)),
			Route::Users => scim.list(&request.query).await,
			Route::CreateUser => scim.create(&request.body).await,
			Route::User(id) => scim.read(id).await,
			Route::ReplaceUser(id) => {
				scim.update(id, |_| resource::read_user(&request.body))
					.await
			}
			Route::PatchUser(id) => {
				scim.update(id, |kept| {
					let mut patched = kept.clone();
					resource::patch(&mut patched, &request.body)?;
					Ok(patched)
				})
				.await
			}
			Route::DeleteUser(id) => scim.delete(id).await,
			Route::Groups => Ok(ok(&list(&[], 0, 1))),
		}
	}

	/// The directory whose token the request carries, for `organization`.
	async fn scim_directory(
		&self,
		organization: Id<Organization>,
		authorization: Option<&str>,
	) -> Result<ScimDirectory, Problem> {
		let unauthorized = || {
			Problem::new(
				401,
				None,
				"the token is missing or wrong: make one in the organization's directory sync \
				 settings",
			)
		};
		let header = authorization.map(str::trim).unwrap_or_default();

		let token = match header.split_once(' ') {
			Some((scheme, token)) if scheme.eq_ignore_ascii_case("bearer") => token.trim(),
			_ => header,
		};

		if !token.starts_with(TOKEN_PREFIX) {
			return Err(unauthorized());
		}

		let hash = crate::secrets::digest_plain(token.as_bytes());
		ScimDirectory::query()
			.filter(|directory| {
				directory.organization_id.eq(organization) & directory.token_hash.eq(hash)
			})
			.first(&self.inner.db)
			.await?
			.ok_or_else(unauthorized)
	}
}

/// One request's directory, and what it acts with.
struct Directory<'a> {
	auth: &'a Auth,
	row: &'a ScimDirectory,
	/// The organization's name, for the audit trail.
	organization: &'a str,
	/// The SCIM base URL.
	base: &'a str,
	info: &'a RequestInfo,
}

/// A user the directory provisioned: the account it stands for, and the
/// address it was provisioned with.
struct Provisioned {
	account: Id<Account>,
	email: Email,
}

impl Directory<'_> {
	/// `GET /Users`: a page of users, filtered.
	async fn list(&self, query: &[(String, String)]) -> Result<ScimResponse, Problem> {
		let conditions = match parameter(query, "filter") {
			Some(filter) => resource::read_filter(filter)?
				.iter()
				.map(Condition::read)
				.collect::<Result<Vec<_>, _>>()?,
			None => Vec::new(),
		};

		let start = number(query, "startIndex")?.unwrap_or(1).max(1);
		let count = number(query, "count")?.unwrap_or(PAGE).min(MAX_PAGE);
		let matching = || {
			conditions.iter().fold(
				ScimUser::query().filter(|user| user.directory_id.eq(self.row.id)),
				|query, condition| condition.filter(query),
			)
		};
		let db = &self.auth.inner.db;
		let total = matching().count(db).await?;
		let users = if count == 0 {
			Vec::new()
		} else {
			matching()
				.order_by(|user| user.created_at.asc())
				.order_by(|user| user.id.asc())
				.offset(start - 1)
				.limit(count)
				.all(db)
				.await?
		};

		let resources: Vec<Value> = users.iter().map(|user| self.render(user)).collect();
		Ok(ok(&list(&resources, total, start)))
	}

	/// `GET /Users/{id}`.
	async fn read(&self, id: &str) -> Result<ScimResponse, Problem> {
		let user = self.find(&self.auth.inner.db, id).await?;
		Ok(ok(&self.render(&user)))
	}

	/// `POST /Users`: keeps the user, and provisions it if it's active.
	async fn create(&self, body: &[u8]) -> Result<ScimResponse, Problem> {
		let resource = resource::read_user(body)?;
		let fields = resource::fields(&resource)?;
		let kept = kept_text(&resource)?;
		let tx = self.auth.inner.db.begin().await?;
		let result = async {
			self.require_unique(&tx, &fields.user_name, None).await?;
			let provisioned = if fields.active {
				Some(self.provision(&tx, &fields, None).await?)
			} else {
				None
			};

			let user = NewScimUser {
				directory_id: self.row.id,
				user_name: fields.user_name.clone(),
				user_name_key: fields.user_name.to_lowercase(),
				external_id: fields.external_id.clone(),
				active: fields.active,
				email: provisioned.as_ref().map(|done| done.email.clone()),
				account_id: provisioned.as_ref().map(|done| done.account),
				resource: kept,
			}
			.insert(&tx)
			.await?;
			Ok(user)
		}
		.await;

		let user = finish_scim(tx, result).await?;

		Ok(ScimResponse {
			location: Some(self.location(user.id)),
			..ScimResponse::json(201, &self.render(&user))
		})
	}

	/// `PUT` or `PATCH /Users/{id}`: keeps what `change` makes of the
	/// user, and provisions or deprovisions it when it's turned on or off.
	async fn update(
		&self,
		id: &str,
		change: impl FnOnce(&Map<String, Value>) -> Result<Map<String, Value>, Problem>,
	) -> Result<ScimResponse, Problem> {
		let tx = self.auth.inner.db.begin().await?;
		let result = async {
			// Read in the transaction, so the change applies to what's kept.
			let user = self.find(&tx, id).await?;
			let kept: Map<String, Value> = serde_json::from_str(&user.resource).unwrap_or_default();
			let changed = change(&kept)?;
			let fields = resource::fields(&changed)?;
			let text = kept_text(&changed)?;
			let key = fields.user_name.to_lowercase();

			if key != user.user_name_key {
				self.require_unique(&tx, &fields.user_name, Some(user.id))
					.await?;
			}

			let (account, email) = match (user.active, fields.active, user.account_id) {
				(true, false, Some(account)) => {
					self.deprovision(&tx, account).await?;
					(Some(account), user.email.clone())
				}
				(false, true, linked) | (true, true, linked @ None) => {
					let done = self.provision(&tx, &fields, linked).await?;

					if linked.is_some() {
						self.record(&tx, done.account, EventKind::Reprovisioned)
							.await?;
					}

					(Some(done.account), Some(done.email))
				}
				_ => (user.account_id, user.email.clone()),
			};

			ScimUser::update()
				.filter(|row| row.id.eq(user.id))
				.set(|row| row.user_name, fields.user_name.clone())
				.set(|row| row.user_name_key, key.clone())
				.set(|row| row.external_id, fields.external_id.clone())
				.set(|row| row.active, fields.active)
				.set(|row| row.email, email)
				.set(|row| row.account_id, account)
				.set(|row| row.resource, text)
				.run(&tx)
				.await?;
			Ok(ScimUser::get(&tx, user.id).await?)
		}
		.await;
		let user = finish_scim(tx, result).await?;
		Ok(ok(&self.render(&user)))
	}

	/// `DELETE /Users/{id}`: deprovisions the user, then forgets it.
	async fn delete(&self, id: &str) -> Result<ScimResponse, Problem> {
		let tx = self.auth.inner.db.begin().await?;
		let result = async {
			let user = self.find(&tx, id).await?;

			if user.active
				&& let Some(account) = user.account_id
			{
				self.deprovision(&tx, account).await?;
			}

			ScimUser::query()
				.filter(|row| row.id.eq(user.id))
				.delete(&tx)
				.await?;
			Ok(())
		}
		.await;
		finish_scim(tx, result).await?;

		Ok(ScimResponse {
			status: 204,
			body: None,
			location: None,
			retry_after: None,
		})
	}

	/// The directory's user `id`.
	async fn find(
		&self,
		connection: &impl leptoskit_db::Connection,
		id: &str,
	) -> Result<ScimUser, Problem> {
		let not_found = || Problem::not_found(format!("there's no user {id}"));
		let id: Id<ScimUser> = id.parse().map_err(|_| not_found())?;
		ScimUser::query()
			.filter(|user| user.id.eq(id) & user.directory_id.eq(self.row.id))
			.first(connection)
			.await?
			.ok_or_else(not_found)
	}

	/// Refuses a `userName` another of the directory's users has.
	async fn require_unique(
		&self,
		tx: &Tx,
		user_name: &str,
		except: Option<Id<ScimUser>>,
	) -> Result<(), Problem> {
		let key = user_name.to_lowercase();
		let mut others = ScimUser::query()
			.filter(|user| user.directory_id.eq(self.row.id) & user.user_name_key.eq(key));

		if let Some(except) = except {
			others = others.filter(|user| user.id.ne(except));
		}

		if others.count(tx).await? > 0 {
			return Err(Problem::uniqueness(format!(
				"a user named {user_name} already exists"
			)));
		}

		Ok(())
	}

	/// Gives the user an account, the one it's linked to or the one with
	/// its address at the organization's domains, enables it if the
	/// directory disabled it, and has it join the organization.
	async fn provision(
		&self,
		tx: &Tx,
		fields: &Fields,
		linked: Option<Id<Account>>,
	) -> Result<Provisioned, Problem> {
		let organization = self.row.organization_id;
		let domains = owned_domains(tx, organization).await?;
		let email = fields
			.addresses
			.iter()
			.filter_map(|address| Email::parse(address).ok())
			.find(|address| domains.iter().any(|domain| domain == domain_of(address)))
			.ok_or_else(|| {
				Problem::invalid_value(format!(
					"none of {}'s addresses is at a domain this organization verified by DNS",
					fields.user_name
				))
			})?;

		let account = match linked {
			Some(account) => account,
			None => self.account_for(tx, &email, fields).await?,
		};

		let row = Account::get(tx, account).await?;

		if row.disabled_at.is_some() && row.disabled_reason.as_deref() == Some(DEPROVISIONED) {
			Account::update()
				.filter(|row| row.id.eq(account))
				.set(|row| row.disabled_at, None)
				.set(|row| row.disabled_reason, None)
				.set(|row| row.disabled_until, None)
				.run(tx)
				.await?;
		}

		let member = Membership::query()
			.filter(|row| row.organization_id.eq(organization) & row.account_id.eq(account))
			.count(tx)
			.await?;

		if member == 0 {
			super::rows::forget_request(tx, organization, account).await?;
			let options = self.auth.organization_options()?;
			self.auth
				.add_member(
					tx,
					organization,
					account,
					&options.default_role,
					super::Joining::Directory,
					None,
				)
				.await?;
			self.record(tx, account, EventKind::OrganizationJoined)
				.await?;
		}

		Ok(Provisioned { account, email })
	}

	/// The account with `address` confirmed, or a new one. An unconfirmed
	/// claim on the address gives way, as the organization controls its
	/// domain.
	async fn account_for(
		&self,
		tx: &Tx,
		address: &Email,
		fields: &Fields,
	) -> Result<Id<Account>, Problem> {
		let holder = EmailAddress::query()
			.filter(|email| email.address.eq(address))
			.first(tx)
			.await?;

		match holder {
			Some(holder) if holder.verified_at.is_some() => return Ok(holder.account_id),
			Some(unconfirmed) => {
				EmailAddress::query()
					.filter(|email| email.id.eq(unconfirmed.id))
					.delete(tx)
					.await?;
			}
			None => {}
		}

		self.auth.check_address(address)?;
		let account = NewAccount {
			disabled_at: None,
			disabled_reason: None,
			disabled_until: None,
			locked_until: None,
			default_factor: None,
		}
		.insert(tx)
		.await?;
		NewEmailAddress {
			account_id: account.id,
			address: address.clone(),
			verified_at: Some(leptoskit_db::now()),
			is_primary: true,
		}
		.insert(tx)
		.await?;
		let profile = Profile {
			email: Some(address.clone()),
			name: fields.name.clone(),
			preferred_username: Some(fields.user_name.clone()),
			picture: None,
		};
		(self.auth.inner.sign_up)(tx, account.id, &profile).await?;
		self.record(tx, account.id, EventKind::SignedUp).await?;
		Ok(account.id)
	}

	/// Turns `account` off: disables it and ends its sessions when the
	/// organization manages it, keeping its membership, or else takes it
	/// out of the organization.
	async fn deprovision(&self, tx: &Tx, account: Id<Account>) -> Result<(), Problem> {
		let organization = self.row.organization_id;

		if manages(tx, organization, account).await? {
			let row = Account::get(tx, account).await?;

			if !crate::email::disabled(&row) {
				Account::update()
					.filter(|row| row.id.eq(account))
					.set(|row| row.disabled_at, Some(leptoskit_db::now()))
					.set(|row| row.disabled_reason, Some(DEPROVISIONED.to_owned()))
					.set(|row| row.disabled_until, None)
					.run(tx)
					.await?;
				crate::sessions::end_all(tx, account, self.info).await?;
			}
		} else if let Some(membership) = Membership::query()
			.filter(|row| row.organization_id.eq(organization) & row.account_id.eq(account))
			.first(tx)
			.await?
		{
			if membership.role == OWNER_ROLE {
				require_another_owner(tx, organization, account).await?;
			}

			self.auth
				.end_membership(tx, &membership, super::Leaving::Directory, None)
				.await?;
			super::rows::turn_away(tx, organization, account).await?;
		}

		self.record(tx, account, EventKind::Deprovisioned).await
	}

	/// Records that `kind` happened to `account`, in the organization.
	async fn record(&self, tx: &Tx, account: Id<Account>, kind: EventKind) -> Result<(), Problem> {
		self.auth
			.record(tx, Some(account), kind, Some(self.organization), self.info)
			.await?;
		Ok(())
	}

	/// The user as SCIM sends it.
	fn render(&self, user: &ScimUser) -> Value {
		let kept: Map<String, Value> = serde_json::from_str(&user.resource).unwrap_or_default();
		let time =
			|at: leptoskit_db::Timestamp| at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
		let meta = json!({
			"resourceType": "User",
			"created": time(user.created_at),
			"lastModified": time(user.updated_at),
			"location": self.location(user.id),
		});
		resource::render(&user.id.to_string(), &kept, meta)
	}

	/// Where user `id` is.
	fn location(&self, id: Id<ScimUser>) -> String {
		format!("{}/Users/{id}", self.base)
	}
}

/// What a request asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Route<'a> {
	Config,
	ResourceTypes(Option<&'a str>),
	Schemas(Option<&'a str>),
	Users,
	CreateUser,
	User(&'a str),
	ReplaceUser(&'a str),
	PatchUser(&'a str),
	DeleteUser(&'a str),
	Groups,
}

/// What `method` on `path` asks for.
fn route<'a>(method: &str, path: &'a str) -> Result<Route<'a>, Problem> {
	const ENDPOINTS: [&str; 5] = [
		"ServiceProviderConfig",
		"ResourceTypes",
		"Schemas",
		"Users",
		"Groups",
	];
	let nothing = || Problem::not_found("there's nothing here");
	let segments: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();

	let (endpoint, id) = match segments.as_slice() {
		[endpoint] => (*endpoint, None),
		[endpoint, id] => (*endpoint, Some(*id)),
		_ => return Err(nothing()),
	};

	let endpoint = ENDPOINTS
		.into_iter()
		.find(|known| known.eq_ignore_ascii_case(endpoint))
		.ok_or_else(nothing)?;
	let method = method.to_ascii_uppercase();

	match (endpoint, method.as_str(), id) {
		("ServiceProviderConfig", "GET", None) => Ok(Route::Config),
		("ResourceTypes", "GET", id) => Ok(Route::ResourceTypes(id)),
		("Schemas", "GET", id) => Ok(Route::Schemas(id)),
		("Users", "GET", None) => Ok(Route::Users),
		("Users", "POST", None) => Ok(Route::CreateUser),
		("Users", "GET", Some(id)) => Ok(Route::User(id)),
		("Users", "PUT", Some(id)) => Ok(Route::ReplaceUser(id)),
		("Users", "PATCH", Some(id)) => Ok(Route::PatchUser(id)),
		("Users", "DELETE", Some(id)) => Ok(Route::DeleteUser(id)),
		("Groups", "GET", None) => Ok(Route::Groups),
		("Groups", "GET", Some(_)) => Err(Problem::not_found("there's no such group")),
		("Groups", ..) => Err(Problem::new(
			501,
			None,
			"groups aren't synced: turn off group provisioning for this app",
		)),
		_ => Err(Problem::new(
			405,
			None,
			format!("{method} isn't supported on {endpoint}"),
		)),
	}
}

/// A comparison `GET /Users` filters by.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Condition {
	UserName(String),
	ExternalId(String),
	/// A user's ID, unless it can't be one.
	Id(Option<Id<ScimUser>>),
	Active(bool),
	/// A user's address, unless it can't be one.
	Email(Option<Email>),
}

impl Condition {
	/// The condition a filter's comparison asks for.
	fn read(equals: &Equals) -> Result<Self, Problem> {
		let attribute = equals.attribute.to_ascii_lowercase();
		let attribute = attribute
			.strip_prefix(&format!("{}:", USER_SCHEMA.to_ascii_lowercase()))
			.unwrap_or(&attribute);
		let text = || {
			equals.value.as_str().map(str::to_owned).ok_or_else(|| {
				Problem::invalid_filter(format!("`{}` compares with a string", equals.attribute))
			})
		};

		match attribute {
			"username" => Ok(Self::UserName(text()?)),
			"externalid" => Ok(Self::ExternalId(text()?)),
			"id" => Ok(Self::Id(text()?.parse().ok())),
			"active" => Ok(Self::Active(resource::boolean(&equals.value, "active")?)),
			"emails.value" | "emails" => Ok(Self::Email(Email::parse(&text()?).ok())),
			_ => Err(Problem::invalid_filter(format!(
				"filtering by `{}` isn't supported: use userName, externalId, id, active, or \
				 emails.value",
				equals.attribute
			))),
		}
	}

	/// Keeps only the users that match.
	fn filter(&self, query: leptoskit_db::Query<ScimUser>) -> leptoskit_db::Query<ScimUser> {
		match self {
			Self::UserName(name) => {
				let key = name.to_lowercase();
				query.filter(|user| user.user_name_key.eq(key))
			}
			Self::ExternalId(id) => {
				let id = id.clone();
				query.filter(|user| user.external_id.eq(Some(id)))
			}
			Self::Id(Some(id)) => query.filter(|user| user.id.eq(*id)),
			Self::Active(active) => query.filter(|user| user.active.eq(*active)),
			Self::Email(Some(address)) => {
				let address = address.clone();
				query.filter(|user| user.email.eq(Some(address)))
			}
			Self::Id(None) | Self::Email(None) => query.filter(|_| leptoskit_db::Expr::never()),
		}
	}
}

/// Writes when the directory was last used, at most once a minute.
async fn touch(db: &leptoskit_db::Db, directory: &ScimDirectory) -> Result<(), Problem> {
	let now = leptoskit_db::now();

	if directory
		.last_used_at
		.is_some_and(|used| now - used < TimeDelta::minutes(1))
	{
		return Ok(());
	}

	ScimDirectory::update()
		.filter(|row| row.id.eq(directory.id))
		.set(|row| row.last_used_at, Some(now))
		.run(db)
		.await?;
	Ok(())
}

/// Commits `tx` when `result` succeeded, and rolls it back when it didn't.
async fn finish_scim<T>(tx: Tx, result: Result<T, Problem>) -> Result<T, Problem> {
	match result {
		Ok(value) => {
			tx.commit().await?;
			Ok(value)
		}
		Err(problem) => {
			tx.rollback().await?;
			Err(problem)
		}
	}
}

/// The domains `organization` proved by DNS.
async fn owned_domains(
	connection: &impl leptoskit_db::Connection,
	organization: Id<Organization>,
) -> Result<Vec<String>> {
	Ok(OrganizationDomain::query()
		.filter(|domain| domain.organization_id.eq(organization) & domain.owned_at.is_not_null())
		.order_by(|domain| domain.domain.asc())
		.all(connection)
		.await?
		.into_iter()
		.map(|domain| domain.domain)
		.collect())
}

/// Whether `organization` manages `account`: its primary address is
/// confirmed at one of the domains the organization proved by DNS.
async fn manages(tx: &Tx, organization: Id<Organization>, account: Id<Account>) -> Result<bool> {
	let Some(primary) = EmailAddress::query()
		.filter(|email| email.account_id.eq(account) & email.is_primary.eq(true))
		.first(tx)
		.await?
	else {
		return Ok(false);
	};

	if primary.verified_at.is_none() {
		return Ok(false);
	}

	let domain = domain_of(&primary.address).to_owned();
	let owned = OrganizationDomain::query()
		.filter(|row| {
			row.organization_id.eq(organization)
				& row.domain.eq(domain)
				& row.owned_at.is_not_null()
		})
		.count(tx)
		.await?;
	Ok(owned > 0)
}

/// The user as it's kept, as JSON text.
fn kept_text(resource: &Map<String, Value>) -> Result<String, Problem> {
	let text = Value::Object(resource.clone()).to_string();

	if text.len() > MAX_SCIM_BODY {
		return Err(Problem::invalid_value(format!(
			"a user may be {MAX_SCIM_BODY} bytes at most"
		)));
	}

	Ok(text)
}

/// The query parameter `name`, matched without case.
fn parameter<'a>(query: &'a [(String, String)], name: &str) -> Option<&'a str> {
	query
		.iter()
		.find(|(key, _)| key.eq_ignore_ascii_case(name))
		.map(|(_, value)| value.as_str())
}

/// A number in the query. A negative one counts as zero, as RFC 7644 says.
fn number(query: &[(String, String)], name: &str) -> Result<Option<u64>, Problem> {
	parameter(query, name)
		.map(|value| {
			value
				.trim()
				.parse::<i64>()
				.map(|number| number.max(0).cast_unsigned())
				.map_err(|_| Problem::invalid_value(format!("`{name}` must be a number")))
		})
		.transpose()
}

/// The part of `address` after the `@`.
fn domain_of(address: &Email) -> &str {
	address
		.as_str()
		.rsplit_once('@')
		.map_or("", |(_, domain)| domain)
}

/// `200 OK` with `body`.
fn ok(body: &Value) -> ScimResponse {
	ScimResponse::json(200, body)
}

/// A page of resources.
fn list(resources: &[Value], total: u64, start: u64) -> Value {
	json!({
		"schemas": [LIST_SCHEMA],
		"totalResults": total,
		"startIndex": start,
		"itemsPerPage": resources.len(),
		"Resources": resources,
	})
}

/// The resource with `id` among `resources`, or all of them as a page.
fn described(resources: Vec<Value>, id: Option<&str>) -> Result<Value, Problem> {
	match id {
		None => {
			let total = resources.len() as u64;
			Ok(list(&resources, total, 1))
		}
		Some(id) => resources
			.into_iter()
			.find(|resource| {
				resource["id"]
					.as_str()
					.is_some_and(|known| known.eq_ignore_ascii_case(id))
			})
			.ok_or_else(|| Problem::not_found(format!("there's no {id}"))),
	}
}

/// What the server supports, for `GET /ServiceProviderConfig`.
fn service_provider_config(base: &str) -> Value {
	json!({
		"schemas": ["urn:ietf:params:scim:schemas:core:2.0:ServiceProviderConfig"],
		"patch": { "supported": true },
		"bulk": { "supported": false, "maxOperations": 0, "maxPayloadSize": 0 },
		"filter": { "supported": true, "maxResults": MAX_PAGE },
		"changePassword": { "supported": false },
		"sort": { "supported": false },
		"etag": { "supported": false },
		"authenticationSchemes": [{
			"type": "oauthbearertoken",
			"name": "Bearer token",
			"description": "The token made in the organization's directory sync settings",
			"primary": true,
		}],
		"meta": {
			"resourceType": "ServiceProviderConfig",
			"location": format!("{base}/ServiceProviderConfig"),
		},
	})
}

/// The resources the server keeps, for `GET /ResourceTypes`.
fn resource_types(base: &str) -> Vec<Value> {
	let kind = |id: &str, endpoint: &str, schema: &str, extensions: Value| {
		json!({
			"schemas": ["urn:ietf:params:scim:schemas:core:2.0:ResourceType"],
			"id": id,
			"name": id,
			"endpoint": endpoint,
			"schema": schema,
			"schemaExtensions": extensions,
			"meta": {
				"resourceType": "ResourceType",
				"location": format!("{base}/ResourceTypes/{id}"),
			},
		})
	};

	vec![
		kind(
			"User",
			"/Users",
			USER_SCHEMA,
			json!([{ "schema": ENTERPRISE_SCHEMA, "required": false }]),
		),
		kind("Group", "/Groups", GROUP_SCHEMA, json!([])),
	]
}

/// The attributes the server knows, for `GET /Schemas`.
fn schemas(base: &str) -> Vec<Value> {
	let schema = |id: &str, name: &str, attributes: Vec<Value>| {
		json!({
			"schemas": ["urn:ietf:params:scim:schemas:core:2.0:Schema"],
			"id": id,
			"name": name,
			"attributes": attributes,
			"meta": {
				"resourceType": "Schema",
				"location": format!("{base}/Schemas/{id}"),
			},
		})
	};
	let text = |name: &str| attribute(name, "string", false, Vec::new());
	let values = |name: &str, sub: &[&str]| {
		let mut attributes: Vec<Value> = sub.iter().map(|sub| text(sub)).collect();
		attributes.push(attribute("primary", "boolean", false, Vec::new()));
		attribute(name, "complex", true, attributes)
	};
	let user = vec![
		text("userName"),
		attribute(
			"name",
			"complex",
			false,
			[
				"formatted",
				"familyName",
				"givenName",
				"middleName",
				"honorificPrefix",
				"honorificSuffix",
			]
			.into_iter()
			.map(text)
			.collect(),
		),
		text("displayName"),
		text("nickName"),
		text("title"),
		text("userType"),
		text("preferredLanguage"),
		text("locale"),
		text("timezone"),
		attribute("active", "boolean", false, Vec::new()),
		values("emails", &["value", "display", "type"]),
		values("phoneNumbers", &["value", "display", "type"]),
		values(
			"addresses",
			&[
				"formatted",
				"streetAddress",
				"locality",
				"region",
				"postalCode",
				"country",
				"type",
			],
		),
	];
	let enterprise = vec![
		text("employeeNumber"),
		text("costCenter"),
		text("organization"),
		text("division"),
		text("department"),
		attribute(
			"manager",
			"complex",
			false,
			vec![text("value"), text("displayName")],
		),
	];
	let group = vec![
		text("displayName"),
		attribute(
			"members",
			"complex",
			true,
			vec![text("value"), text("display")],
		),
	];

	vec![
		schema(USER_SCHEMA, "User", user),
		schema(ENTERPRISE_SCHEMA, "EnterpriseUser", enterprise),
		schema(GROUP_SCHEMA, "Group", group),
	]
}

/// An attribute's description in a schema.
fn attribute(name: &str, kind: &str, multi_valued: bool, sub_attributes: Vec<Value>) -> Value {
	let user_name = name == "userName";
	let mut attribute = json!({
		"name": name,
		"type": kind,
		"multiValued": multi_valued,
		"required": user_name,
		"caseExact": false,
		"mutability": "readWrite",
		"returned": "default",
		"uniqueness": if user_name { "server" } else { "none" },
	});

	if !sub_attributes.is_empty() {
		attribute["subAttributes"] = Value::from(sub_attributes);
	}

	attribute
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn requests_route_by_method_and_path() {
		assert_eq!(route("get", "/Users").unwrap(), Route::Users);
		assert_eq!(route("POST", "/users/").unwrap(), Route::CreateUser);
		assert_eq!(route("PATCH", "/Users/1").unwrap(), Route::PatchUser("1"));
		assert_eq!(
			route("GET", "/ResourceTypes/User").unwrap(),
			Route::ResourceTypes(Some("User"))
		);
		assert_eq!(route("GET", "/Groups").unwrap(), Route::Groups);
		assert_eq!(route("POST", "/Groups").unwrap_err().status, 501);
		assert_eq!(route("PATCH", "/Groups/1").unwrap_err().status, 501);
		assert_eq!(route("GET", "/Groups/1").unwrap_err().status, 404);

		assert_eq!(route("DELETE", "/Users").unwrap_err().status, 405);
		assert_eq!(route("GET", "/Users/1/2").unwrap_err().status, 404);
		assert_eq!(route("GET", "/Bulk").unwrap_err().status, 404);
		assert_eq!(route("GET", "/").unwrap_err().status, 404);
	}

	#[test]
	fn filters_read_as_conditions() {
		let read = |filter: &str| {
			resource::read_filter(filter)
				.unwrap()
				.iter()
				.map(Condition::read)
				.collect::<Result<Vec<_>, _>>()
		};
		assert_eq!(
			read(r#"userName eq "Ada@Acme.com" and active eq "True""#).unwrap(),
			vec![
				Condition::UserName("Ada@Acme.com".into()),
				Condition::Active(true),
			]
		);
		assert_eq!(
			read(r#"urn:ietf:params:scim:schemas:core:2.0:User:externalId eq "00u1""#).unwrap(),
			vec![Condition::ExternalId("00u1".into())]
		);
		assert_eq!(
			read(r#"id eq "not an id""#).unwrap(),
			vec![Condition::Id(None)]
		);
		assert_eq!(
			read(r#"displayName eq "Ada""#).unwrap_err().scim_type,
			Some("invalidFilter")
		);
		assert_eq!(
			read("userName eq 3").unwrap_err().scim_type,
			Some("invalidFilter")
		);
	}

	#[test]
	fn pages_read_numbers() {
		let query = vec![
			("startIndex".to_owned(), "5".to_owned()),
			("COUNT".to_owned(), "-3".to_owned()),
			("filter".to_owned(), "x".to_owned()),
		];
		assert_eq!(number(&query, "startIndex").unwrap(), Some(5));
		assert_eq!(number(&query, "count").unwrap(), Some(0));
		assert!(number(&query, "filter").is_err());
		assert_eq!(number(&query, "missing").unwrap(), None);
	}

	#[test]
	fn discovery_names_the_users_and_their_attributes() {
		let base = "https://app.example/auth/scim/1/v2";
		let config = service_provider_config(base);
		assert_eq!(config["patch"]["supported"], json!(true));
		assert_eq!(config["bulk"]["supported"], json!(false));
		assert_eq!(
			described(resource_types(base), Some("user")).unwrap()["endpoint"],
			json!("/Users")
		);
		let all = described(schemas(base), None).unwrap();
		assert_eq!(all["totalResults"], json!(3));
		let user = described(schemas(base), Some(USER_SCHEMA)).unwrap();

		assert_eq!(user["attributes"][0]["name"], json!("userName"));
		assert_eq!(user["attributes"][0]["uniqueness"], json!("server"));
		assert!(described(schemas(base), Some("urn:nothing")).is_err());
	}
}
