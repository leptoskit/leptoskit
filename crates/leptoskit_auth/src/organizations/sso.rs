//! An organization's single sign-on, over OpenID Connect: its people sign
//! in at their company's identity provider, such as Okta, Entra ID, or
//! Google Workspace, as [WorkOS's SSO](https://workos.com/docs/sso) and
//! [Clerk's enterprise connections](https://clerk.com/docs/authentication/enterprise-connections/overview)
//! do.
//!
//! Someone who may (`sso:manage`, owners only unless the app gives it to
//! another role) sets up the provider's issuer, client ID, and secret.
//! Saving reads the issuer's discovery document, through a client that
//! reaches public addresses only, over `https`, so the organization can't
//! point the server at its own network.
//!
//! Signing in through it only works for addresses at the domains the
//! organization proved by DNS: the provider can vouch for those, and for
//! nothing else, so an organization's provider can't sign in as anyone
//! elsewhere. Someone typing such an address is sent there
//! ([`Auth::sso_for_email`]), the identity it gives is kept, or joined to
//! the account that has the address, or a new account is made, and they
//! join the organization with its default role if they weren't in it. The
//! account's own second step is still asked for unless the connection
//! trusts the provider's, and the provider's ID token says it asked for
//! one (`amr`).

use leptoskit_db::Email;
use leptoskit_db::Id;
use leptoskit_db::Tx;

use super::domains::forget_request;
use super::server::permit;
use crate::Account;
use crate::Auth;
use crate::AuthError;
use crate::EventKind;
use crate::Identity;
use crate::MANAGE_SSO;
use crate::Membership;
use crate::NewMembership;
use crate::NewSsoConnection;
use crate::Organization;
use crate::OrganizationDomain;
use crate::OrganizationSso;
use crate::Provider;
use crate::RequestInfo;
use crate::Result;
use crate::SaveSsoConnection;
use crate::SignedIn;
use crate::SsoConnection;
use crate::SsoConnectionInfo;
use crate::SsoRoute;
use crate::auth::finish;
use crate::oauth::SSO_PREFIX;
use crate::providers::ProviderProfile;

/// What an organization's provider may sign someone in as, once checked.
pub(crate) struct SsoSignIn {
	/// The organization whose sign-in it is.
	pub organization: Id<Organization>,
	/// What people call it.
	pub organization_name: String,
	/// The address the provider vouched for, at one of the organization's
	/// domains.
	pub address: Email,
	/// Whether the provider's word that it asked for a second factor counts.
	pub trust_mfa: bool,
}

impl Auth {
	/// `organization`'s single sign-on, for those who may set it up: the
	/// redirect URI to register at the provider, the domains it signs people
	/// in for, and the connection, once it has one.
	///
	/// # Errors
	///
	/// [`AuthError::NotFound`] when `me` isn't in it;
	/// [`AuthError::OrganizationRefused`] when their role may not;
	/// [`AuthError::Unsupported`] when the app has no organizations; when
	/// the database fails.
	pub async fn organization_sso(
		&self,
		me: &SignedIn,
		organization: Id<Organization>,
	) -> Result<OrganizationSso> {
		let options = self.organization_options()?;
		let (_, mine) = self.membership_of(me.account, organization).await?;
		permit(options, &mine, MANAGE_SSO)?;
		let row = connection_of(&self.inner.db, organization).await?;
		self.sso_of(organization, row.as_ref()).await
	}

	/// Sets up `organization`'s single sign-on, or changes it, after a
	/// fresh sign-in: reads the issuer's discovery document, then keeps the
	/// connection, its secret sealed with the server's keys. A new issuer or
	/// client ID forgets the identities the old one gave, since its subjects
	/// may name other people: each signs in again and joins the account
	/// with their address.
	///
	/// # Errors
	///
	/// [`AuthError::OrganizationRefused`] for a missing name or client ID,
	/// or an issuer that isn't `https` at a public address;
	/// [`AuthError::SsoIssuer`] when its discovery document can't be read
	/// or doesn't check out; [`AuthError::StepUpRequired`] or
	/// [`AuthError::Reauthenticate`] without a fresh sign-in; as
	/// [`Auth::organization_sso`].
	pub async fn save_organization_sso(
		&self,
		me: &SignedIn,
		organization: Id<Organization>,
		save: &SaveSsoConnection,
		request: &RequestInfo,
	) -> Result<OrganizationSso> {
		let options = self.organization_options()?;
		let (row, mine) = self.membership_of(me.account, organization).await?;
		permit(options, &mine, MANAGE_SSO)?;
		self.require_fresh(&self.inner.db, me).await?;
		let name = save.name.trim();
		let issuer = save.issuer.trim().trim_end_matches('/');
		let client_id = save.client_id.trim();

		if name.is_empty() || name.chars().count() > 100 {
			return Err(AuthError::OrganizationRefused(
				"name the provider, such as Okta, in 100 characters or fewer",
			));
		}

		if client_id.is_empty() || client_id.len() > 512 {
			return Err(AuthError::OrganizationRefused(
				"enter the client ID the provider gave this app",
			));
		}

		let plain = url::Url::parse(issuer)
			.is_ok_and(|url| url.query().is_none() && url.fragment().is_none());

		if issuer.len() > 2048 || !plain || crate::net::refusal(issuer).is_some() {
			return Err(AuthError::OrganizationRefused(
				"the issuer must be an https URL on the public internet, such as \
				 https://acme.okta.com",
			));
		}

		let existing = connection_of(&self.inner.db, organization).await?;
		let secret = match &save.client_secret {
			None => existing
				.as_ref()
				.map(|row| self.open_secret(row))
				.transpose()?
				.flatten(),
			Some(secret) if secret.trim().is_empty() => None,
			Some(secret) => Some(secret.trim().to_owned()),
		};
		// Read the discovery document now, so a mistyped issuer fails here
		// rather than when someone signs in.
		let checking = Provider::oidc(
			provider_id(organization),
			name,
			issuer,
			client_id,
			secret.clone(),
		)?;
		self.inner
			.organization_providers
			.endpoints(&checking)
			.await
			.map_err(|error| {
				let why = match error {
					AuthError::Provider(why) => why,
					other => other.to_string(),
				};
				AuthError::SsoIssuer(format!(
					"the issuer's OpenID Connect discovery document didn't check out: {why}"
				))
			})?;
		let sealed = secret
			.map(|secret| {
				let id = organization.to_string();
				self.inner
					.keys
					.seal(&secret_context(&id), secret.as_bytes())
			})
			.transpose()?;
		let tx = self.inner.db.begin().await?;
		let result = async {
			let saved = match &existing {
				Some(row) => {
					if row.issuer != issuer || row.client_id != client_id {
						forget_identities(&tx, organization).await?;
					}

					SsoConnection::update()
						.filter(|connection| connection.id.eq(row.id))
						.set(|connection| connection.name, name.to_owned())
						.set(|connection| connection.issuer, issuer.to_owned())
						.set(|connection| connection.client_id, client_id.to_owned())
						.set(|connection| connection.client_secret, sealed.clone())
						.set(|connection| connection.enabled, save.enabled)
						.set(|connection| connection.trust_idp_mfa, save.trust_idp_mfa)
						.run(&tx)
						.await?;
					SsoConnection::get(&tx, row.id).await?
				}
				None => {
					NewSsoConnection {
						organization_id: organization,
						name: name.to_owned(),
						issuer: issuer.to_owned(),
						client_id: client_id.to_owned(),
						client_secret: sealed.clone(),
						enabled: save.enabled,
						trust_idp_mfa: save.trust_idp_mfa,
						created_by: Some(me.account),
					}
					.insert(&tx)
					.await?
				}
			};
			self.record(
				&tx,
				Some(me.account),
				EventKind::SsoConnectionSaved,
				Some(&row.name),
				request,
			)
			.await?;
			Ok(saved)
		}
		.await;
		let saved = finish(tx, result).await?;
		self.sso_of(organization, Some(&saved)).await
	}

	/// Takes away `organization`'s single sign-on, and the identities it
	/// gave: its people sign in the other ways the app offers.
	///
	/// # Errors
	///
	/// [`AuthError::NotFound`] when it has none; as
	/// [`Auth::organization_sso`].
	pub async fn remove_organization_sso(
		&self,
		me: &SignedIn,
		organization: Id<Organization>,
		request: &RequestInfo,
	) -> Result<()> {
		let options = self.organization_options()?;
		let (row, mine) = self.membership_of(me.account, organization).await?;
		permit(options, &mine, MANAGE_SSO)?;
		let tx = self.inner.db.begin().await?;
		let result = async {
			let removed = SsoConnection::query()
				.filter(|connection| connection.organization_id.eq(organization))
				.delete(&tx)
				.await?;

			if removed == 0 {
				return Err(AuthError::NotFound);
			}

			forget_identities(&tx, organization).await?;

			self.record(
				&tx,
				Some(me.account),
				EventKind::SsoConnectionRemoved,
				Some(&row.name),
				request,
			)
			.await
		}
		.await;
		finish(tx, result).await
	}

	/// Where someone signs in whose address is `email`: the single sign-on
	/// of the organization that proved its domain by DNS, when it has one
	/// turned on. `None` for any other address, and for something that
	/// isn't one.
	///
	/// # Errors
	///
	/// When the database fails.
	pub async fn sso_for_email(&self, email: &str) -> Result<Option<SsoRoute>> {
		if self.inner.organizations.is_none() {
			return Ok(None);
		}

		let Ok(address) = Email::parse(email) else {
			return Ok(None);
		};
		let db = &self.inner.db;
		let domain = domain_of(&address).to_owned();
		let Some(owned) = OrganizationDomain::query()
			.filter(|row| row.domain.eq(domain.clone()) & row.owned_at.is_not_null())
			.order_by(|row| row.owned_at.desc())
			.first(db)
			.await?
		else {
			return Ok(None);
		};
		let Some(connection) = SsoConnection::query()
			.filter(|row| row.organization_id.eq(owned.organization_id) & row.enabled.eq(true))
			.first(db)
			.await?
		else {
			return Ok(None);
		};
		let organization = Organization::get(db, owned.organization_id).await?;

		Ok(Some(SsoRoute {
			provider: provider_id(owned.organization_id),
			name: connection.name,
			organization: organization.name,
		}))
	}

	/// The provider `organization`'s connection signs in with, while it's
	/// on.
	pub(crate) async fn sso_provider(&self, organization: Id<Organization>) -> Result<Provider> {
		self.organization_options()
			.map_err(|_| AuthError::UnknownProvider)?;
		let row = SsoConnection::query()
			.filter(|row| row.organization_id.eq(organization) & row.enabled.eq(true))
			.first(&self.inner.db)
			.await?
			.ok_or(AuthError::UnknownProvider)?;
		let secret = self.open_secret(&row)?;
		Provider::oidc(
			provider_id(organization),
			row.name,
			row.issuer,
			row.client_id,
			secret,
		)
	}

	/// Checks what an organization's provider said before it signs anyone
	/// in: the connection is still on, and the address it vouched for is at
	/// a domain the organization proved by DNS.
	pub(crate) async fn sso_checks(
		&self,
		provider: &str,
		profile: &ProviderProfile,
	) -> Result<SsoSignIn> {
		let organization: Id<Organization> = provider
			.strip_prefix(SSO_PREFIX)
			.and_then(|id| id.parse().ok())
			.ok_or(AuthError::UnknownProvider)?;
		let db = &self.inner.db;
		let row = SsoConnection::query()
			.filter(|row| row.organization_id.eq(organization) & row.enabled.eq(true))
			.first(db)
			.await?
			.ok_or(AuthError::OrganizationRefused(
				"this organization's single sign-on is off; sign in another way",
			))?;
		let address = profile
			.email
			.as_deref()
			.and_then(|email| Email::parse(email).ok())
			.ok_or(AuthError::OrganizationRefused(
				"your company's sign-in didn't say your email address",
			))?;
		let domain = domain_of(&address).to_owned();
		let owned = OrganizationDomain::query()
			.filter(|domains| {
				domains.organization_id.eq(row.organization_id)
					& domains.domain.eq(domain.clone())
					& domains.owned_at.is_not_null()
			})
			.count(db)
			.await?;

		if owned == 0 {
			return Err(AuthError::OrganizationRefused(
				"your company's sign-in vouched for an address at a domain this organization \
				 hasn't verified by DNS",
			));
		}

		let organization = Organization::get(db, row.organization_id).await?;

		Ok(SsoSignIn {
			organization: row.organization_id,
			organization_name: organization.name,
			address,
			trust_mfa: row.trust_idp_mfa,
		})
	}

	/// Has `account` join the organization it signed in through, with the
	/// default role, unless it's in it already: its provider vouched for
	/// them, so it's the provider that decides who's in.
	pub(crate) async fn join_through_sso(
		&self,
		tx: &Tx,
		account: Id<Account>,
		sso: &SsoSignIn,
		request: &RequestInfo,
	) -> Result<()> {
		let options = self.organization_options()?;
		let member = Membership::query()
			.filter(|row| row.organization_id.eq(sso.organization) & row.account_id.eq(account))
			.count(tx)
			.await?;

		if member > 0 {
			return Ok(());
		}

		forget_request(tx, sso.organization, account).await?;
		NewMembership {
			organization_id: sso.organization,
			account_id: account,
			role: options.default_role.clone(),
		}
		.insert(tx)
		.await?;
		self.record(
			tx,
			Some(account),
			EventKind::OrganizationJoined,
			Some(&sso.organization_name),
			request,
		)
		.await
	}

	/// The connection's client secret, opened.
	fn open_secret(&self, row: &SsoConnection) -> Result<Option<String>> {
		row.client_secret
			.as_ref()
			.map(|sealed| {
				let id = row.organization_id.to_string();
				let secret = self.inner.keys.open(&secret_context(&id), sealed)?;
				String::from_utf8(secret)
					.map_err(|_| AuthError::Config("a client secret couldn't be read".into()))
			})
			.transpose()
	}

	/// `organization`'s single sign-on as those who set it up see it.
	async fn sso_of(
		&self,
		organization: Id<Organization>,
		row: Option<&SsoConnection>,
	) -> Result<OrganizationSso> {
		let domains = OrganizationDomain::query()
			.filter(|domains| {
				domains.organization_id.eq(organization) & domains.owned_at.is_not_null()
			})
			.order_by(|domains| domains.domain.asc())
			.all(&self.inner.db)
			.await?
			.into_iter()
			.map(|domain| domain.domain)
			.collect();

		Ok(OrganizationSso {
			// It names the organization, so it's known before the connection
			// is set up, while the app is being registered at the provider.
			redirect_uri: self.redirect_uri_for(&provider_id(organization))?,
			domains,
			connection: row.map(|row| SsoConnectionInfo {
				id: row.id,
				name: row.name.clone(),
				issuer: row.issuer.clone(),
				client_id: row.client_id.clone(),
				has_secret: row.client_secret.is_some(),
				enabled: row.enabled,
				trust_idp_mfa: row.trust_idp_mfa,
				created_at: row.created_at,
				updated_at: row.updated_at,
			}),
		})
	}
}

/// `organization`'s connection, if it has one.
async fn connection_of(
	connection: &impl leptoskit_db::Connection,
	organization: Id<Organization>,
) -> Result<Option<SsoConnection>> {
	Ok(SsoConnection::query()
		.filter(|row| row.organization_id.eq(organization))
		.first(connection)
		.await?)
}

/// The provider ID an organization's single sign-on signs in with, which
/// names the organization: one connection each.
pub(crate) fn provider_id(organization: Id<Organization>) -> String {
	format!("{SSO_PREFIX}{organization}")
}

/// Forgets the identities `organization`'s provider gave, when it changes or
/// goes: another provider's subjects may name other people.
async fn forget_identities(tx: &Tx, organization: Id<Organization>) -> Result<()> {
	let provider = provider_id(organization);
	Identity::query()
		.filter(|identity| identity.provider.eq(provider.clone()))
		.delete(tx)
		.await?;
	Ok(())
}

/// What an organization's client secret is sealed under: its ID, so a
/// sealed secret can't be moved to another organization's row.
fn secret_context(organization: &str) -> [&[u8]; 2] {
	[b"sso-client-secret", organization.as_bytes()]
}

/// The part of `address` after the `@`.
fn domain_of(address: &Email) -> &str {
	address
		.as_str()
		.rsplit_once('@')
		.map_or("", |(_, domain)| domain)
}

/// Whether an ID token's claims say the provider asked for more than one
/// factor: `amr` ([RFC 8176](https://www.rfc-editor.org/rfc/rfc8176)) has
/// `mfa`, or methods of two different kinds, such as `pwd` (something the
/// person knows) and `otp` (something they have). Methods that aren't
/// factors, such as `rba` (risk-based) or `geo`, don't count.
pub(crate) fn strong_amr(claims: Option<&serde_json::Map<String, serde_json::Value>>) -> bool {
	let Some(methods) = claims
		.and_then(|claims| claims.get("amr"))
		.and_then(serde_json::Value::as_array)
	else {
		return false;
	};
	let methods: Vec<&str> = methods
		.iter()
		.filter_map(serde_json::Value::as_str)
		.collect();

	if methods.contains(&"mfa") {
		return true;
	}

	let mut kinds: Vec<u8> = methods
		.iter()
		.filter_map(|method| {
			match *method {
				// Something the person knows.
				"pwd" | "pin" | "kba" => Some(0),
				// Something they have.
				"otp" | "sms" | "tel" | "hwk" | "swk" | "sc" | "pop" => Some(1),
				// Something they are.
				"face" | "fpt" | "iris" | "retina" | "vbm" => Some(2),
				_ => None,
			}
		})
		.collect();
	kinds.sort_unstable();
	kinds.dedup();
	kinds.len() >= 2
}

#[cfg(test)]
mod tests {
	use serde_json::json;

	use super::strong_amr;

	fn claims(value: serde_json::Value) -> serde_json::Map<String, serde_json::Value> {
		match value {
			serde_json::Value::Object(claims) => claims,
			other => panic!("not claims: {other}"),
		}
	}

	#[test]
	fn amr_counts_mfa_or_two_kinds_of_factor() {
		assert!(strong_amr(Some(&claims(json!({ "amr": ["pwd", "mfa"] })))));
		assert!(strong_amr(Some(&claims(json!({ "amr": ["mfa"] })))));
		assert!(strong_amr(Some(&claims(json!({ "amr": ["pwd", "otp"] })))));
		assert!(!strong_amr(Some(&claims(json!({ "amr": ["pwd"] })))));
		assert!(!strong_amr(Some(&claims(json!({ "amr": ["pwd", "pwd"] })))));
		assert!(!strong_amr(Some(&claims(json!({ "amr": ["pwd", "kba"] })))));
		assert!(!strong_amr(Some(&claims(json!({ "amr": ["pwd", "rba"] })))));
		assert!(strong_amr(Some(&claims(json!({ "amr": ["hwk", "pin"] })))));
		assert!(strong_amr(Some(&claims(json!({ "amr": ["swk", "face"] })))));
		assert!(!strong_amr(Some(&claims(json!({ "amr": "mfa" })))));
		assert!(!strong_amr(Some(&claims(json!({})))));
		assert!(!strong_amr(None));
	}
}
