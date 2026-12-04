//! Cloudflare Turnstile, the bot check built in: the browser runs its
//! widget, which most people pass without doing anything, and the server
//! asks Cloudflare whether the token it gave is good.
//!
//! See [server-side validation](https://developers.cloudflare.com/turnstile/get-started/server-side-validation/).

use std::time::Duration;

use serde::Deserialize;
use serde::Serialize;

use crate::AuthError;
use crate::HumanAttempt;
use crate::HumanChallenge;
use crate::HumanCheck;
use crate::Result;

/// Where Turnstile's tokens are checked.
const SITEVERIFY: &str = "https://challenges.cloudflare.com/turnstile/v0/siteverify";

/// Cloudflare Turnstile, for [`AuthBuilder::human_check`](crate::AuthBuilder::human_check).
///
/// The browser client runs the widget in `interaction-only` mode, so most
/// people never see it; the few it isn't sure about get a box to tick, over
/// the page. Each token works once, for five minutes, for the action it
/// was made for, on this site's host.
///
/// Native apps can't run the widget. Turn [`Turnstile::native_apps`] on to
/// let requests that say they come from one through, which any bot can
/// say too, as Clerk's challenges do; leave it off, as it is by default,
/// for an app that's only on the web, and native apps' emailed codes and
/// passwords answer `human_check`.
#[derive(Clone)]
pub struct Turnstile {
	site_key: String,
	secret: String,
	hostname: Option<String>,
	native_apps: bool,
	endpoint: String,
	client: reqwest::Client,
}

impl std::fmt::Debug for Turnstile {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("Turnstile")
			.field("site_key", &self.site_key)
			.field("hostname", &self.hostname)
			.field("native_apps", &self.native_apps)
			.finish_non_exhaustive()
	}
}

impl Turnstile {
	/// The widget's site key, which the browser sees, and its secret key,
	/// which only the server does: both from the Cloudflare dashboard's
	/// Turnstile page.
	pub fn new(site_key: impl Into<String>, secret: impl Into<String>) -> Self {
		Self {
			site_key: site_key.into(),
			secret: secret.into(),
			hostname: None,
			native_apps: false,
			endpoint: SITEVERIFY.to_owned(),
			client: reqwest::Client::builder()
				.timeout(Duration::from_secs(10))
				.redirect(reqwest::redirect::Policy::none())
				.user_agent(concat!("leptoskit-auth/", env!("CARGO_PKG_VERSION")))
				.build()
				.unwrap_or_default(),
		}
	}

	/// The host a token must have been made on, such as `example.com`:
	/// one made on another site is refused. [`Auth::from_config`] sets it
	/// from `[auth] origin`.
	///
	/// [`Auth::from_config`]: crate::Auth::from_config
	#[must_use]
	pub fn hostname(mut self, hostname: impl Into<String>) -> Self {
		self.hostname = Some(hostname.into());
		self
	}

	/// Lets requests that say they come from a native app through without
	/// a token, since native apps can't run the widget. Off by default.
	#[must_use]
	pub fn native_apps(mut self, allow: bool) -> Self {
		self.native_apps = allow;
		self
	}

	/// Checks tokens at `url` instead of Cloudflare's `siteverify`, for
	/// tests.
	#[must_use]
	pub fn endpoint(mut self, url: impl Into<String>) -> Self {
		self.endpoint = url.into();
		self
	}

	/// Asks Cloudflare about `token`.
	async fn verify(&self, token: &str, attempt: &HumanAttempt<'_>) -> Result<Verdict> {
		let ip = attempt.request.ip.map(|ip| ip.to_string());
		let request = Siteverify {
			secret: &self.secret,
			response: token,
			remoteip: ip.as_deref(),
		};
		let body = serde_json::to_vec(&request).map_err(|_| unreachable())?;
		let response = self
			.client
			.post(&self.endpoint)
			.header(reqwest::header::CONTENT_TYPE, "application/json")
			.body(body)
			.send()
			.await
			.map_err(|_| unreachable())?;

		if !response.status().is_success() {
			return Err(unreachable());
		}

		let body = response.bytes().await.map_err(|_| unreachable())?;
		serde_json::from_slice(&body).map_err(|_| unreachable())
	}
}

impl HumanCheck for Turnstile {
	fn challenge(&self) -> HumanChallenge {
		HumanChallenge {
			kind: "turnstile".to_owned(),
			site_key: self.site_key.clone(),
		}
	}

	async fn check(&self, attempt: &HumanAttempt<'_>) -> Result<()> {
		if self.native_apps && attempt.request.native_app {
			return Ok(());
		}

		let Some(token) = attempt.proof else {
			return Err(AuthError::NotHuman);
		};
		let verdict = self.verify(token, attempt).await?;

		if verdict.passes(attempt.action.as_str(), self.hostname.as_deref()) {
			Ok(())
		} else {
			Err(AuthError::NotHuman)
		}
	}
}

/// The body `siteverify` takes.
#[derive(Serialize)]
struct Siteverify<'a> {
	secret: &'a str,
	response: &'a str,
	#[serde(skip_serializing_if = "Option::is_none")]
	remoteip: Option<&'a str>,
}

/// What `siteverify` says about a token.
#[derive(Debug, Default, Deserialize)]
struct Verdict {
	success: bool,
	#[serde(default)]
	action: Option<String>,
	#[serde(default)]
	hostname: Option<String>,
}

impl Verdict {
	/// Whether the token is good, was made for `action`, and, when the app
	/// named its host, on that host.
	fn passes(&self, action: &str, hostname: Option<&str>) -> bool {
		self.success
			&& self.action.as_deref() == Some(action)
			&& hostname.is_none_or(|host| {
				self.hostname
					.as_deref()
					.is_some_and(|made_on| made_on.eq_ignore_ascii_case(host))
			})
	}
}

/// Cloudflare couldn't be asked: the request is refused, since letting it
/// through would let every bot through while Turnstile is down.
fn unreachable() -> AuthError {
	AuthError::NotHuman
}

#[cfg(test)]
mod tests {
	use super::Verdict;

	fn verdict(success: bool, action: &str, hostname: &str) -> Verdict {
		Verdict {
			success,
			action: Some(action.to_owned()),
			hostname: Some(hostname.to_owned()),
		}
	}

	#[test]
	fn a_token_passes_only_for_its_action_and_host() {
		let good = verdict(true, "send_code", "example.com");
		assert!(good.passes("send_code", Some("example.com")));
		assert!(good.passes("send_code", Some("EXAMPLE.com")));
		assert!(
			good.passes("send_code", None),
			"any host when none is named"
		);
		assert!(!good.passes("password_sign_in", Some("example.com")));
		assert!(!good.passes("send_code", Some("example.org")));
		assert!(!verdict(false, "send_code", "example.com").passes("send_code", None));
		assert!(
			!Verdict {
				success: true,
				..Verdict::default()
			}
			.passes("send_code", None),
			"a token made with no action isn't good for one"
		);
	}
}
