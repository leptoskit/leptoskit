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

use super::rows::forget_request;
use super::setup::Part;
use crate::Account;
use crate::Auth;
use crate::AuthError;
use crate::EventKind;
use crate::Identity;
use crate::MANAGE_SSO;
use crate::Membership;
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
use crate::SsoProtocol;
use crate::SsoRoute;
use crate::SsoTestInfo;
use crate::Transport;
use crate::auth::finish;
use crate::oauth::ProviderOptions;
use crate::oauth::ProviderStart;
use crate::oauth::SSO_PREFIX;
use crate::oauth::Starting;
use crate::providers::CallbackParams;
use crate::providers::Flow;
use crate::providers::Intent;
use crate::providers::ProviderProfile;

/// What an organization's single sign-on signs in with.
pub(crate) enum SsoProvider {
	/// An OpenID Connect provider.
	Oidc(Box<Provider>),
	/// A SAML identity provider.
	#[cfg(feature = "saml")]
	Saml(Box<crate::saml::IdentityProvider>),
}

/// A connection's settings, checked, as they're kept.
struct Settings {
	protocol: SsoProtocol,
	issuer: String,
	client_id: Option<String>,
	/// The client secret, sealed.
	client_secret: Option<Vec<u8>>,
	sso_url: Option<String>,
	sso_binding: crate::SamlBinding,
	certificates: Option<String>,
}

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
		self.authority(me, organization, MANAGE_SSO, Some(Part::Sso))
			.await?;
		let row = connection_of(&self.inner.db, organization).await?;
		self.sso_of(organization, row.as_ref()).await
	}

	/// Sets up `organization`'s single sign-on, or changes it, after a
	/// fresh sign-in. For OpenID Connect, reads the issuer's discovery
	/// document, then keeps the connection, its secret sealed with the
	/// server's keys. For SAML, reads the identity provider's metadata when
	/// it's given, and its certificates. Another protocol, issuer, or
	/// client ID forgets the identities the old one gave, since its
	/// subjects may name other people: each signs in again and joins the
	/// account with their address.
	///
	/// # Errors
	///
	/// [`AuthError::OrganizationRefused`] for a missing name, client ID,
	/// entity ID, or SSO URL, or an issuer that isn't `https` at a public
	/// address; [`AuthError::SsoIssuer`] when its discovery document,
	/// metadata, or certificates can't be read or don't check out;
	/// [`AuthError::Unsupported`] for SAML without the `saml` feature;
	/// [`AuthError::StepUpRequired`] or [`AuthError::Reauthenticate`]
	/// without a fresh sign-in; as [`Auth::organization_sso`].
	pub async fn save_organization_sso(
		&self,
		me: &SignedIn,
		organization: Id<Organization>,
		save: &SaveSsoConnection,
		request: &RequestInfo,
	) -> Result<OrganizationSso> {
		let row = self
			.authority(me, organization, MANAGE_SSO, Some(Part::Sso))
			.await?;
		self.require_fresh(&self.inner.db, me).await?;
		let name = save.name.trim();

		if name.is_empty() || name.chars().count() > 100 {
			return Err(AuthError::organization_refused(
				"name the provider, such as Okta, in 100 characters or fewer",
			));
		}

		let existing = connection_of(&self.inner.db, organization).await?;

		let settings = match save.protocol {
			SsoProtocol::Oidc => {
				self.oidc_settings(organization, name, save, existing.as_ref())
					.await?
			}
			SsoProtocol::Saml => self.saml_settings(save, existing.as_ref()).await?,
		};

		let tx = self.inner.db.begin().await?;
		let result = async {
			let saved = match &existing {
				Some(row) => {
					if row.protocol != settings.protocol
						|| row.issuer != settings.issuer
						|| row.client_id != settings.client_id
					{
						forget_identities(&tx, organization).await?;
					}

					// Its last test was of where it signed in, and how.
					let retest = row.protocol != settings.protocol
						|| row.issuer != settings.issuer
						|| row.client_id != settings.client_id
						|| row.sso_url != settings.sso_url
						|| row.sso_binding != settings.sso_binding
						|| row.certificates != settings.certificates
						|| (settings.protocol == SsoProtocol::Oidc && save.client_secret.is_some());
					let mut update = SsoConnection::update();

					if retest {
						update = update
							.set(|connection| connection.tested_at, None)
							.set(|connection| connection.test_error, None)
							.set(|connection| connection.test_email, None)
							.set(|connection| connection.test_subject, None)
							.set(|connection| connection.test_mfa, false)
							.set(|connection| connection.test_claims, None);
					}

					update
						.filter(|connection| connection.id.eq(row.id))
						.set(|connection| connection.name, name.to_owned())
						.set(|connection| connection.protocol, settings.protocol)
						.set(|connection| connection.issuer, settings.issuer.clone())
						.set(
							|connection| connection.client_id,
							settings.client_id.clone(),
						)
						.set(
							|connection| connection.client_secret,
							settings.client_secret.clone(),
						)
						.set(|connection| connection.sso_url, settings.sso_url.clone())
						.set(|connection| connection.sso_binding, settings.sso_binding)
						.set(
							|connection| connection.certificates,
							settings.certificates.clone(),
						)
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
						protocol: settings.protocol,
						issuer: settings.issuer.clone(),
						client_id: settings.client_id.clone(),
						client_secret: settings.client_secret.clone(),
						sso_url: settings.sso_url.clone(),
						sso_binding: settings.sso_binding,
						certificates: settings.certificates.clone(),
						enabled: save.enabled,
						trust_idp_mfa: save.trust_idp_mfa,
						tested_at: None,
						test_error: None,
						test_email: None,
						test_subject: None,
						test_mfa: false,
						test_claims: None,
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

	/// The settings of an OpenID Connect connection, checked: its client
	/// ID, and an issuer whose discovery document is read now, so a
	/// mistyped one fails here rather than when someone signs in.
	async fn oidc_settings(
		&self,
		organization: Id<Organization>,
		name: &str,
		save: &SaveSsoConnection,
		existing: Option<&SsoConnection>,
	) -> Result<Settings> {
		let issuer = save.issuer.trim().trim_end_matches('/');
		let client_id = save.client_id.trim();

		if client_id.is_empty() || client_id.len() > 512 {
			return Err(AuthError::organization_refused(
				"enter the client ID the provider gave this app",
			));
		}

		let plain = url::Url::parse(issuer)
			.is_ok_and(|url| url.query().is_none() && url.fragment().is_none());

		if issuer.len() > 2048 || !plain || crate::net::refusal(issuer).is_some() {
			return Err(AuthError::organization_refused(
				"the issuer must be an https URL on the public internet, such as \
				 https://acme.okta.com",
			));
		}

		let secret = match &save.client_secret {
			None => existing
				.map(|row| self.open_secret(row))
				.transpose()?
				.flatten(),

			Some(secret) if secret.trim().is_empty() => None,
			Some(secret) => Some(secret.trim().to_owned()),
		};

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
		let client_secret = secret
			.map(|secret| {
				let id = organization.to_string();
				self.inner
					.keys
					.seal(&secret_context(&id), secret.as_bytes())
			})
			.transpose()?;

		Ok(Settings {
			protocol: SsoProtocol::Oidc,
			issuer: issuer.to_owned(),
			client_id: Some(client_id.to_owned()),
			client_secret,
			sso_url: None,
			sso_binding: crate::SamlBinding::default(),
			certificates: None,
		})
	}

	/// The settings of a SAML connection, checked: the entity ID, SSO URL,
	/// and certificates given, or else read from the metadata, or else the
	/// ones kept. The binding goes with the SSO URL, unless it's given.
	#[cfg(feature = "saml")]
	async fn saml_settings(
		&self,
		save: &SaveSsoConnection,
		existing: Option<&SsoConnection>,
	) -> Result<Settings> {
		let metadata = match save
			.metadata
			.as_deref()
			.map(str::trim)
			.filter(|metadata| !metadata.is_empty())
		{
			None => None,
			Some(metadata) => {
				let fetched;
				let xml = if metadata.starts_with('<') {
					metadata
				} else {
					fetched = self
						.inner
						.organization_providers
						.text(metadata)
						.await
						.map_err(|error| {
							let why = match error {
								AuthError::Provider(why) => why,
								other => other.to_string(),
							};

							AuthError::SsoIssuer(format!(
								"the identity provider's metadata couldn't be read: {why}"
							))
						})?;
					&fetched
				};

				let read = crate::saml::read_metadata(xml).map_err(|why| {
					AuthError::SsoIssuer(format!(
						"the identity provider's metadata didn't check out: {why}"
					))
				})?;
				Some(read)
			}
		};
		let kept = existing.filter(|row| row.protocol == SsoProtocol::Saml);
		let given = |value: Option<&str>| {
			value
				.map(str::trim)
				.filter(|value| !value.is_empty())
				.map(str::to_owned)
		};
		let issuer = given(Some(&save.issuer))
			.or_else(|| metadata.as_ref().map(|read| read.entity_id.clone()))
			.ok_or(AuthError::organization_refused(
				"enter the identity provider's entity ID, or its metadata",
			))?;
		let (sso_url, sso_binding) = given(save.sso_url.as_deref())
			.map(|url| {
				let binding = kept
					.filter(|row| row.sso_url.as_ref() == Some(&url))
					.map(|row| row.sso_binding);
				(url, binding.unwrap_or_default())
			})
			.or_else(|| {
				metadata
					.as_ref()
					.map(|read| (read.sso_url.clone(), read.binding))
			})
			.or_else(|| kept.and_then(|row| Some((row.sso_url.clone()?, row.sso_binding))))
			.ok_or(AuthError::organization_refused(
				"enter the identity provider's single sign-on URL, or its metadata",
			))?;
		let sso_binding = save.sso_binding.unwrap_or(sso_binding);
		let certificates = given(save.certificates.as_deref())
			.or_else(|| metadata.as_ref().map(|read| read.certificates.clone()))
			.or_else(|| kept.and_then(|row| row.certificates.clone()))
			.ok_or(AuthError::organization_refused(
				"enter the certificate the identity provider signs with, or its metadata",
			))?;

		if issuer.len() < 9 || issuer.len() > 1024 || issuer.contains(char::is_whitespace) {
			return Err(AuthError::organization_refused(
				"the entity ID must be 9 to 1,024 characters with no spaces, as the identity \
				 provider shows it",
			));
		}

		let secure = url::Url::parse(&sso_url)
			.is_ok_and(|url| url.scheme() == "https" && url.fragment().is_none());

		if sso_url.len() > 2048 || !secure {
			return Err(AuthError::organization_refused(
				"the single sign-on URL must be an https URL, as the identity provider shows it",
			));
		}

		let pems = crate::saml::split_certificates(&certificates);

		if pems.is_empty() || pems.len() > 4 {
			return Err(AuthError::organization_refused(
				"give one to four certificates the identity provider signs with",
			));
		}

		for pem in &pems {
			crate::xmldsig::Certificate::read(pem).map_err(|why| {
				AuthError::SsoIssuer(format!("a certificate didn't check out: {why}"))
			})?;
		}

		Ok(Settings {
			protocol: SsoProtocol::Saml,
			issuer,
			client_id: None,
			client_secret: None,
			sso_url: Some(sso_url),
			sso_binding,
			certificates: Some(pems.concat()),
		})
	}

	#[cfg(not(feature = "saml"))]
	#[allow(
		clippy::unused_async,
		clippy::unused_async_trait_impl,
		reason = "it stands in for SAML"
	)]
	async fn saml_settings(
		&self,
		_save: &SaveSsoConnection,
		_existing: Option<&SsoConnection>,
	) -> Result<Settings> {
		Err(AuthError::Unsupported(
			"SAML single sign-on needs the server's `saml` feature",
		))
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
		let row = self
			.authority(me, organization, MANAGE_SSO, Some(Part::Sso))
			.await?;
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

	/// Starts a test sign-in through `organization`'s single sign-on, on
	/// or off, as [Clerk](https://clerk.com/changelog/2026-02-23-test-enterprise-connections)
	/// and [WorkOS](https://workos.com/docs/sso/test-sso) have before a
	/// connection goes live: send the browser to the [`ProviderStart`]'s
	/// URL, keeping its binding in the cookie a provider sign-in keeps it
	/// in. The identity provider sends it back to `redirect_to` with
	/// `auth=sso_tested`, and what it said, or why it failed, is kept with
	/// the connection ([`SsoConnectionInfo::last_test`]). No one signs in,
	/// and nothing else changes: whoever signs in at the provider needn't
	/// be the person testing.
	///
	/// # Errors
	///
	/// [`AuthError::NotFound`] when it has no single sign-on;
	/// [`AuthError::Unsupported`] in a native app, or for SAML without the
	/// `saml` feature; [`AuthError::InvalidRedirect`],
	/// [`AuthError::RateLimited`], or [`AuthError::Provider`] when the
	/// provider's discovery document can't be read; as
	/// [`Auth::organization_sso`].
	pub async fn test_organization_sso(
		&self,
		me: &SignedIn,
		organization: Id<Organization>,
		redirect_to: Option<&str>,
		request: &RequestInfo,
	) -> Result<ProviderStart> {
		self.authority(me, organization, MANAGE_SSO, Some(Part::Sso))
			.await?;

		if request.transport == Transport::Bearer {
			return Err(AuthError::Unsupported(
				"test single sign-on in a browser, which the identity provider sends back",
			));
		}

		let row = connection_of(&self.inner.db, organization)
			.await?
			.ok_or(AuthError::NotFound)?;

		if cfg!(not(feature = "saml")) && row.protocol == SsoProtocol::Saml {
			return Err(AuthError::Unsupported(
				"SAML single sign-on needs the server's `saml` feature",
			));
		}

		let intent = Intent::Test {
			organization,
			account: me.account,
		};
		self.begin_provider(
			&provider_id(organization),
			Starting::Test(intent),
			redirect_to,
			None,
			ProviderOptions::new(),
			request,
		)
		.await
	}

	/// Finishes a test sign-in, `flow`, with what the identity provider
	/// sent back: keeps who it said signed in, or why it failed, with the
	/// connection, and records the test. No one signs in.
	///
	/// # Errors
	///
	/// [`AuthError::SignInExpired`] for a flow that isn't a test, and when
	/// the database fails. What the provider sent failing to check out is
	/// the test's result, not an error.
	pub(crate) async fn finish_sso_test(
		&self,
		flow: &Flow,
		params: &CallbackParams,
		request: &RequestInfo,
	) -> Result<()> {
		let Intent::Test {
			organization,
			account,
		} = flow.intent
		else {
			return Err(AuthError::SignInExpired);
		};
		let profile = self.flow_profile(flow, params).await;
		let db = &self.inner.db;
		let Some(row) = connection_of(db, organization).await? else {
			// It was removed while the test ran.
			return Ok(());
		};

		let test = match &profile {
			Ok(profile) => tested(row.protocol, profile),
			Err(error) => Tested::failed(failure(error)),
		};

		let name = Organization::get(db, organization).await?.name;
		let tx = db.begin().await?;
		let result = async {
			SsoConnection::update()
				.filter(|connection| connection.id.eq(row.id))
				.set(|connection| connection.tested_at, Some(leptoskit_db::now()))
				.set(|connection| connection.test_error, test.error.clone())
				.set(|connection| connection.test_email, test.email.clone())
				.set(|connection| connection.test_subject, test.subject.clone())
				.set(|connection| connection.test_mfa, test.mfa)
				.set(|connection| connection.test_claims, test.claims.clone())
				.run(&tx)
				.await?;
			self.record(
				&tx,
				Some(account),
				EventKind::SsoTested,
				Some(&name),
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
			required: organization.require_sso,
		}))
	}

	/// The provider `organization`'s connection signs in with, while it's
	/// on, or while it's `off` too, for a test sign-in.
	pub(crate) async fn sso_provider(
		&self,
		organization: Id<Organization>,
		off: bool,
	) -> Result<SsoProvider> {
		self.organization_options()
			.map_err(|_| AuthError::UnknownProvider)?;
		let row = connection_of(&self.inner.db, organization)
			.await?
			.filter(|row| row.enabled || off)
			.ok_or(AuthError::UnknownProvider)?;

		match row.protocol {
			SsoProtocol::Oidc => {
				let secret = self.open_secret(&row)?;
				let client_id = row.client_id.ok_or(AuthError::UnknownProvider)?;
				let provider = Provider::oidc(
					provider_id(organization),
					row.name,
					row.issuer,
					client_id,
					secret,
				)?;
				Ok(SsoProvider::Oidc(Box::new(provider)))
			}
			#[cfg(feature = "saml")]
			SsoProtocol::Saml => {
				let keys = crate::saml::split_certificates(
					row.certificates.as_deref().unwrap_or_default(),
				)
				.iter()
				.filter_map(|pem| crate::xmldsig::PublicKey::from_certificate(pem).ok())
				.collect();
				Ok(SsoProvider::Saml(Box::new(crate::saml::IdentityProvider {
					name: row.name,
					entity_id: row.issuer,
					sso_url: row.sso_url.ok_or(AuthError::UnknownProvider)?,
					binding: row.sso_binding,
					keys,
				})))
			}
			// Without SAML, a SAML connection signs no one in.
			#[cfg(not(feature = "saml"))]
			SsoProtocol::Saml => Err(AuthError::UnknownProvider),
		}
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
			.ok_or(AuthError::organization_refused(
				"this organization's single sign-on is off; sign in another way",
			))?;
		let address = profile
			.email
			.as_deref()
			.and_then(|email| Email::parse(email).ok())
			.ok_or(AuthError::organization_refused(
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
			return Err(AuthError::organization_refused(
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
		self.add_member(
			tx,
			sso.organization,
			account,
			&options.default_role,
			super::Joining::SingleSignOn,
			None,
		)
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

	/// `organization`'s single sign-on connection, as an operator sees it.
	pub(super) async fn sso_connection(
		&self,
		organization: Id<Organization>,
	) -> Result<Option<SsoConnectionInfo>> {
		let Some(row) = connection_of(&self.inner.db, organization).await? else {
			return Ok(None);
		};
		let domains = self.sso_domains(organization).await?;
		Ok(Some(connection_info(&row, &domains)))
	}

	/// The domains `organization` proved it owns, which its single sign-on
	/// signs people in for.
	async fn sso_domains(&self, organization: Id<Organization>) -> Result<Vec<String>> {
		Ok(OrganizationDomain::query()
			.filter(|domains| {
				domains.organization_id.eq(organization) & domains.owned_at.is_not_null()
			})
			.order_by(|domains| domains.domain.asc())
			.all(&self.inner.db)
			.await?
			.into_iter()
			.map(|domain| domain.domain)
			.collect())
	}

	/// `organization`'s single sign-on as those who set it up see it.
	async fn sso_of(
		&self,
		organization: Id<Organization>,
		row: Option<&SsoConnection>,
	) -> Result<OrganizationSso> {
		let domains = self.sso_domains(organization).await?;

		#[cfg(feature = "saml")]
		let saml = Some(self.saml_service_provider(organization)?);
		#[cfg(not(feature = "saml"))]
		let saml = None;

		Ok(OrganizationSso {
			// It names the organization, so it's known before the connection
			// is set up, while the app is being registered at the provider.
			redirect_uri: self.redirect_uri_for(&provider_id(organization))?,
			saml,
			connection: row.map(|row| connection_info(row, &domains)),
			domains,
		})
	}
}

/// `row` as those who set it up see it, `domains` being those its
/// organization owns.
fn connection_info(row: &SsoConnection, domains: &[String]) -> SsoConnectionInfo {
	SsoConnectionInfo {
		id: row.id,
		name: row.name.clone(),
		protocol: row.protocol,
		issuer: row.issuer.clone(),
		client_id: row.client_id.clone(),
		has_secret: row.client_secret.is_some(),
		sso_url: row.sso_url.clone(),
		sso_binding: row.sso_binding,
		certificates: certificates_of(row),
		enabled: row.enabled,
		trust_idp_mfa: row.trust_idp_mfa,
		last_test: row.tested_at.map(|tested_at| SsoTestInfo {
			tested_at,
			error: row.test_error.clone(),
			domain_verified: row
				.test_email
				.as_ref()
				.is_some_and(|email| domains.iter().any(|domain| domain == domain_of(email))),
			email: row.test_email.clone(),
			subject: row.test_subject.clone(),
			mfa: row.test_mfa,
			claims: row
				.test_claims
				.as_deref()
				.map(|claims| claims.lines().map(str::to_owned).collect())
				.unwrap_or_default(),
		}),
		created_at: row.created_at,
		updated_at: row.updated_at,
	}
}

/// The certificates a SAML connection signs with, as those who set it up
/// see them.
fn certificates_of(row: &SsoConnection) -> Vec<crate::SsoCertificate> {
	#[cfg(feature = "saml")]
	{
		let now = leptoskit_db::now();
		let soon = now + chrono::TimeDelta::days(30);

		crate::saml::split_certificates(row.certificates.as_deref().unwrap_or_default())
			.iter()
			.filter_map(|pem| crate::xmldsig::Certificate::read(pem).ok())
			.map(|certificate| crate::SsoCertificate {
				expired: certificate.expires_at <= now,
				expires_soon: certificate.expires_at > now && certificate.expires_at <= soon,
				subject: certificate.subject,
				sha256: certificate.sha256,
				expires_at: certificate.expires_at,
			})
			.collect()
	}
	#[cfg(not(feature = "saml"))]
	{
		let _ = row;
		Vec::new()
	}
}

/// What a test sign-in found, as it's kept.
#[derive(Debug, Default, PartialEq, Eq)]
struct Tested {
	error: Option<String>,
	email: Option<Email>,
	subject: Option<String>,
	mfa: bool,
	claims: Option<String>,
}

impl Tested {
	fn failed(error: String) -> Self {
		Self {
			error: Some(error),
			..Self::default()
		}
	}
}

/// The most claims a test keeps the names of.
const KEPT_CLAIMS: usize = 60;

/// The claims every ID token carries, which say nothing of the person.
const PROTOCOL_CLAIMS: &[&str] = &[
	"iss",
	"sub",
	"aud",
	"exp",
	"iat",
	"nbf",
	"nonce",
	"at_hash",
	"c_hash",
	"azp",
	"jti",
	"sid",
	"auth_time",
	"acr",
	"amr",
	"ver",
	"uti",
	"rh",
	"aio",
	"tid",
	"idp",
];

/// What a test found in what the provider said, checked as a sign-in
/// checks it: an address, and an ID an identity can keep. Whether the
/// address's domain is verified is read when the test is shown, since
/// that may change after.
fn tested(protocol: SsoProtocol, profile: &ProviderProfile) -> Tested {
	let claims = profile.claims.as_ref();

	let names: Vec<String> = match protocol {
		SsoProtocol::Saml => claims
			.and_then(|claims| claims.get("attributes"))
			.and_then(serde_json::Value::as_object)
			.map(|attributes| attributes.keys().cloned().collect())
			.unwrap_or_default(),
		SsoProtocol::Oidc => claims
			.map(|claims| {
				claims
					.keys()
					.filter(|name| !PROTOCOL_CLAIMS.contains(&name.as_str()))
					.cloned()
					.collect()
			})
			.unwrap_or_default(),
	};

	let names: Vec<String> = names
		.into_iter()
		.filter(|name| !name.is_empty() && name.len() <= 200 && !name.contains('\n'))
		.take(KEPT_CLAIMS)
		.collect();
	let email = profile
		.email
		.as_deref()
		.and_then(|email| Email::parse(email).ok());
	let error = if email.is_none() {
		Some(match protocol {
			SsoProtocol::Oidc => "the provider signed someone in but didn't say their email \
			                      address: have it send the `email` claim, which the `email` \
			                      scope asks for"
				.to_owned(),
			SsoProtocol::Saml => "the identity provider signed someone in but didn't say their \
			                      email address: send it as an `email` attribute, or as the \
			                      NameID in the emailAddress format"
				.to_owned(),
		})
	} else if profile.subject.chars().count() > 255 {
		Some(
			"the provider's ID for whoever signed in is longer than 255 characters, which an \
			 account can't keep: send a shorter NameID or `sub`"
				.to_owned(),
		)
	} else {
		None
	};

	Tested {
		error,
		email,
		subject: Some(profile.subject.chars().take(255).collect()),
		mfa: strong_amr(claims),
		claims: (!names.is_empty()).then(|| names.join("\n")),
	}
}

/// Why a test failed, for those setting up the connection to fix. A
/// provider's refusal or an answer that didn't check out says what it
/// was: it's their own provider's.
fn failure(error: &AuthError) -> String {
	let why = match error {
		AuthError::Provider(why) => why.clone(),
		AuthError::Cancelled => "the identity provider said the sign-in was cancelled or refused \
		                         (access_denied): check the app is assigned to whoever signs \
		                         in to test it"
			.to_owned(),
		AuthError::UnknownProvider => {
			"the connection was removed or changed while the test ran".to_owned()
		}
		AuthError::SignInExpired => "the test took too long; run it again".to_owned(),
		_ => "the test couldn't finish; run it again".to_owned(),
	};

	// Kept to the column's length, on a character's edge.
	why.chars().take(1000).collect()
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
