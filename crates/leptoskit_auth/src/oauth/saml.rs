//! Signing in through an organization's SAML identity provider: the flow
//! around [`crate::saml`]'s checks, which shares the OAuth flows' routes,
//! binding cookie, and single-use state. The sign-in request's ID is made
//! from the flow's nonce, sealed on the server, so only the response to
//! this browser's request is accepted, and only once.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use leptoskit_db::Id;

use super::FLOW_LIFETIME;
use super::Mode;
use super::ProviderOptions;
use super::ProviderStart;
use super::SSO_PREFIX;
use super::refusal;
use crate::Auth;
use crate::AuthError;
use crate::Organization;
use crate::Purpose;
use crate::RequestInfo;
use crate::Result;
use crate::SamlServiceProvider;
use crate::SessionToken;
use crate::providers::CallbackParams;
use crate::providers::Flow;
use crate::providers::Intent;
use crate::providers::ProviderProfile;
use crate::providers::binding_subject;
use crate::saml::IdentityProvider;
use crate::secrets;

/// The most a decoded response may hold: far more than an identity
/// provider sends, even with a long list of groups.
const MAX_RESPONSE: usize = 256 * 1024;

/// The most of a native app's response that's kept for it: room for the
/// largest response this takes, even wrapped across lines.
pub(super) const MAX_KEPT: usize = 2 * MAX_RESPONSE.div_ceil(3) * 4;

impl Auth {
	/// Starts signing in through `idp`, `provider`'s SAML identity
	/// provider: keeps the flow, and sends the browser there with a sign-in
	/// request, the flow's state riding along as its `RelayState`.
	pub(super) async fn begin_saml(
		&self,
		provider: &str,
		idp: &IdentityProvider,
		redirect_to: Option<&str>,
		native: Option<&crate::NativeStart>,
		options: ProviderOptions,
		request: &RequestInfo,
	) -> Result<ProviderStart> {
		if matches!(native, Some(crate::NativeStart::AppleId)) {
			return Err(AuthError::Unsupported(
				"Sign in with Apple on the device works only with the `apple` provider",
			));
		}

		let organization = organization_of(provider)?;
		let redirect_to = crate::providers::return_path(redirect_to)?;
		let options = options.asked_on_the_way_to(&redirect_to);
		let max_age = options.max_age.map(|max_age| max_age.as_secs());

		if let Some(ip) = request.limit_ip_text() {
			self.limit(
				&[b"ceremony-ip", ip.as_bytes()],
				self.inner.limits.ceremony_per_ip,
			)
			.await?;
		}

		let app = self.saml_service_provider(organization)?;
		let nonce = URL_SAFE_NO_PAD.encode(secrets::random::<32>()?);
		let binding = SessionToken::generate()?;
		let flow = Flow {
			provider: provider.to_owned(),
			verifier: String::new(),
			nonce,
			redirect_to,
			intent: Intent::SignIn,
			native: native.cloned(),
			max_age,
			saml_response: None,
		};
		let state = self
			.store_ceremony_for(
				&self.inner.db,
				Purpose::Provider,
				&binding_subject(&binding),
				&flow.seal()?,
				FLOW_LIFETIME,
			)
			.await?;
		// A fresh sign-in can't be asked for by age, as OpenID Connect's
		// `max_age` does, so it's forced, and the assertion's
		// `AuthnInstant` is checked when it comes back.
		let force = max_age.is_some() || options.prompt == Some(crate::Prompt::Login);
		let authn_request = crate::saml::authn_request(
			&request_id(&flow.nonce),
			leptoskit_db::now(),
			&app.entity_id,
			&app.acs_url,
			&idp.sso_url,
			force,
		);
		let url = crate::saml::redirect_url(&idp.sso_url, &authn_request, state.expose())
			.ok_or_else(|| {
				AuthError::Config(format!("`{provider}` has a bad single sign-on URL"))
			})?;

		Ok(ProviderStart {
			url,
			binding,
			nonce: None,
		})
	}

	/// Who `idp` says signed in, from the response it posted back, after
	/// checking the flow started in this browser, or in the native app
	/// finishing it, and the response answers it. A browser posts the
	/// response with `params`; a native app's was kept with the flow when
	/// its system browser posted it here. The flow is used up either way.
	pub(super) async fn saml_profile(
		&self,
		provider: &str,
		idp: &IdentityProvider,
		binding: &SessionToken,
		params: &CallbackParams,
		mode: Mode,
	) -> Result<(Flow, ProviderProfile)> {
		if let Some(error) = &params.error {
			return Err(refusal(error));
		}

		let state = params.state.as_deref().ok_or(AuthError::SignInExpired)?;
		let sealed = self
			.take_ceremony(
				Purpose::Provider,
				&binding_subject(binding),
				Some(&SessionToken::new(state)),
			)
			.await?
			.ok_or(AuthError::SignInExpired)?;
		let flow = Flow::open(&sealed)?;

		let native = match &flow.native {
			None => false,
			Some(crate::NativeStart::Browser { .. }) => true,
			Some(crate::NativeStart::AppleId) => return Err(AuthError::SignInExpired),
		};

		if flow.provider != provider || native != (mode == Mode::NativeBrowser) {
			return Err(AuthError::SignInExpired);
		}

		let encoded = if native {
			flow.saml_response.as_deref()
		} else {
			params.saml_response.as_deref()
		}
		.ok_or_else(|| AuthError::Provider("the identity provider sent no SAML response".into()))?;
		let xml = decode(encoded)?;
		let app = self.saml_service_provider(organization_of(provider)?)?;
		let request_id = request_id(&flow.nonce);
		let expected = crate::saml::Expected {
			issuer: &idp.entity_id,
			audience: &app.entity_id,
			recipient: &app.acs_url,
			request_id: &request_id,
			now: leptoskit_db::now(),
			max_age: flow.max_age,
		};
		let assertion = crate::saml::check_response(&xml, &idp.keys, &expected).map_err(|why| {
			AuthError::Provider(format!(
				"{}'s SAML response didn't check out: {why}",
				idp.name
			))
		})?;
		let profile = ProviderProfile {
			subject: assertion.name_id.clone(),
			email: assertion.email(),
			// The organization's domain check decides what it may vouch for.
			email_verified: false,
			name: assertion.name(),
			preferred_username: None,
			picture: None,
			claims: Some(assertion.claims()),
			grant: None,
			// Like an ID token's `auth_time`: only for a flow that asked
			// for a fresh sign-in, which checked it.
			authenticated_at: flow
				.max_age
				.and(assertion.authn_instant)
				.map(|at| at.timestamp()),
		};

		Ok((flow, profile))
	}

	/// The app as `organization`'s SAML identity provider knows it: its
	/// entity ID, which is where its metadata is, and where responses are
	/// posted, the same callback an OpenID Connect provider returns to.
	pub(crate) fn saml_service_provider(
		&self,
		organization: Id<Organization>,
	) -> Result<SamlServiceProvider> {
		let origin = self
			.inner
			.origin
			.as_deref()
			.ok_or_else(|| AuthError::Config("single sign-on needs `[auth] origin`".into()))?;
		let entity_id = format!("{origin}/auth/sso/{organization}/metadata");

		Ok(SamlServiceProvider {
			entity_id: entity_id.clone(),
			acs_url: self.redirect_uri_for(&crate::organizations::provider_id(organization))?,
			metadata_url: entity_id,
		})
	}

	/// The app's SAML metadata for `organization`'s identity provider, which
	/// `GET /auth/sso/{organization}/metadata` serves: there's nothing
	/// secret in it, so it's served whether or not the organization has
	/// SAML set up, as its owner sets it up.
	///
	/// # Errors
	///
	/// [`AuthError::Unsupported`] when the app has no organizations, and
	/// [`AuthError::Config`] without `[auth] origin`.
	pub(crate) fn saml_metadata(&self, organization: Id<Organization>) -> Result<String> {
		self.organization_options()?;
		let app = self.saml_service_provider(organization)?;
		Ok(crate::saml::service_provider_metadata(
			&app.entity_id,
			&app.acs_url,
		))
	}
}

/// The ID of the sign-in request a flow with `nonce` sends: an XML name,
/// which can't start with a digit.
fn request_id(nonce: &str) -> String {
	format!("_{nonce}")
}

/// The organization whose single sign-on `provider` is.
fn organization_of(provider: &str) -> Result<Id<Organization>> {
	provider
		.strip_prefix(SSO_PREFIX)
		.and_then(|id| id.parse().ok())
		.ok_or(AuthError::UnknownProvider)
}

/// The XML in a `SAMLResponse`: base64, which some identity providers wrap
/// across lines.
fn decode(encoded: &str) -> Result<String> {
	let compact: String = encoded.split_ascii_whitespace().collect();

	if compact.len() > MAX_RESPONSE.div_ceil(3) * 4 {
		return Err(AuthError::Provider(
			"the identity provider's SAML response is too large".into(),
		));
	}

	let bytes = STANDARD.decode(compact).map_err(|_| {
		AuthError::Provider("the identity provider's SAML response isn't base64".into())
	})?;
	String::from_utf8(bytes).map_err(|_| {
		AuthError::Provider("the identity provider's SAML response isn't UTF-8".into())
	})
}
