//! The platform hosting the app, such as LeptosKit Cloud: its team acts on
//! the app's accounts through the `/auth/operator` routes, as the app's own
//! operators do through the admin, with a token the platform signs for one
//! operation on this deployment, which works once and lasts minutes.

use std::time::Duration;

use leptoskit_db::Timestamp;

use crate::Auth;
use crate::AuthError;
use crate::Limit;
use crate::PLATFORM_TOKEN_LIFETIME;
use crate::PLATFORM_TOKEN_TYPE;
use crate::PlatformClaims;
use crate::PlatformOperation;
use crate::Result;

/// The environment variable naming the platform's issuer, which
/// [`Auth::from_config`] reads: LeptosKit Cloud sets it for each release.
pub const PLATFORM_ISSUER_ENV: &str = "LEPTOSKIT_PLATFORM_ISSUER";

/// The environment variable naming this deployment, as the platform's
/// tokens must, such as an environment's ID.
pub const PLATFORM_AUDIENCE_ENV: &str = "LEPTOSKIT_PLATFORM_AUDIENCE";

/// The environment variable holding the platform's name, as the audit
/// trail says it, such as "LeptosKit Cloud". Without it, the issuer's host.
pub const PLATFORM_NAME_ENV: &str = "LEPTOSKIT_PLATFORM_NAME";

/// The longest name of a person acting for the platform kept, in
/// characters.
const NAME_LENGTH: usize = 100;

/// The longest reason kept, in characters: it's an event's detail.
const REASON_LENGTH: usize = 200;

/// The shortest token ID taken, so that IDs can't be guessed or reused by
/// chance.
const MIN_JTI: usize = 16;

/// The longest token ID taken.
const MAX_JTI: usize = 200;

/// How far the platform's clock may be from this server's, in seconds.
const SKEW: i64 = 60;

/// The platform an app trusts to act on its accounts, for
/// [`AuthBuilder::platform`](crate::AuthBuilder::platform).
///
/// Its tokens arrive in [`PLATFORM_HEADER`](crate::PLATFORM_HEADER) on the
/// `/auth/operator` routes: a JWS of the type
/// [`PLATFORM_TOKEN_TYPE`](crate::PLATFORM_TOKEN_TYPE), signed with a key
/// the issuer's OpenID discovery document publishes, whose
/// [`PlatformClaims`] name this deployment, one operation, and the person.
/// Each works once and lives five minutes at most. The person acts as an
/// [`Operator`](crate::Operator) does, and the audit trail names them as
/// the platform does, such as "LeptosKit Cloud: Ana Lima".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Platform {
	/// Its issuer, such as `https://cloud.leptoskit.dev`: `https`, or
	/// `http` on this machine.
	pub issuer: String,
	/// This deployment, as its tokens must name it, such as an environment's
	/// ID.
	pub audience: String,
	/// Its name, as the audit trail says it, such as "LeptosKit Cloud".
	pub name: String,
}

impl Platform {
	/// The platform the environment names, with
	/// [`PLATFORM_ISSUER_ENV`] and [`PLATFORM_AUDIENCE_ENV`], and
	/// [`PLATFORM_NAME_ENV`] or the issuer's host: `None` unless both are
	/// set.
	pub fn from_env() -> Option<Self> {
		let read = |name: &str| {
			std::env::var(name)
				.ok()
				.map(|value| value.trim().to_owned())
				.filter(|value| !value.is_empty())
		};
		let issuer = read(PLATFORM_ISSUER_ENV)?;
		let audience = read(PLATFORM_AUDIENCE_ENV)?;
		let name = read(PLATFORM_NAME_ENV).unwrap_or_else(|| host(&issuer));
		Some(Self {
			issuer,
			audience,
			name,
		})
	}
}

/// `issuer`'s host, as a name for its platform.
fn host(issuer: &str) -> String {
	url::Url::parse(issuer)
		.ok()
		.and_then(|url| url.host_str().map(str::to_owned))
		.unwrap_or_else(|| issuer.to_owned())
}

/// The platform the app trusts, and its keys as they were fetched.
pub(crate) struct Trusted {
	pub platform: Platform,
	pub keys: crate::oauth::Providers,
}

impl Trusted {
	/// Checks `platform` makes sense, with its keys fetched through `http`,
	/// or the network.
	pub(crate) fn new(
		platform: Platform,
		http: Option<std::sync::Arc<dyn crate::ProviderHttp>>,
	) -> Result<Self> {
		let platform = Platform {
			issuer: platform.issuer.trim().trim_end_matches('/').to_owned(),
			name: platform.name.trim().to_owned(),
			..platform
		};

		if platform.audience.trim().is_empty() || platform.name.is_empty() {
			return Err(AuthError::Config(
				"a platform needs an audience and a name".into(),
			));
		}

		// Checks the issuer is `https`, or `http` on this machine.
		crate::Provider::oidc("platform", "Platform", &platform.issuer, "platform", None)?;
		Ok(Self {
			platform,
			keys: crate::oauth::Providers::new(Vec::new(), http),
		})
	}
}

/// Who acts for the platform, from a token it signed, and what it lets them
/// do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlatformActor {
	/// The platform's name and theirs, as the audit trail says it.
	pub name: String,
	/// The one thing the token lets them do.
	pub operation: PlatformOperation,
	/// When they last proved who they are at the platform.
	pub authenticated_at: Timestamp,
	/// Why, as they said it.
	pub reason: Option<String>,
	/// Cloud-attested environment kind, if present in the token.
	pub env_kind: Option<crate::TestEnvironmentKind>,
	/// Cloud-attested environment slug, if present in the token.
	pub env_name: Option<String>,
	/// Optional Cloud-side test bounds carried by a test-harness token.
	pub test_policy: Option<crate::PlatformTestPolicy>,
}

impl Auth {
	/// Whether the app trusts a platform to act on its accounts.
	pub fn has_platform(&self) -> bool {
		self.inner.platform.is_some()
	}

	/// Verifies a platform-signed `lk-platform+jwt` token and ensures it
	/// authorizes `expected_operation`. Single-use (`jti` consumed via the
	/// rate limiter).
	///
	/// # Errors
	///
	/// [`AuthError::PlatformToken`] when the app trusts no platform, the token
	/// fails signature/audience/expiry/replay checks, or its operation does not
	/// match `expected_operation`.
	pub async fn verify_platform_token(
		&self,
		token: &str,
		expected_operation: PlatformOperation,
	) -> Result<PlatformActor> {
		let actor = self.platform_actor(token).await?;
		if actor.operation != expected_operation {
			return Err(AuthError::PlatformToken(
				"the platform's token is for another operation",
			));
		}
		Ok(actor)
	}

	/// Who acts for the platform, from `token`, after checking it: the
	/// issuer's signature and token type, the issuer, this deployment as
	/// its audience, its times, and that it wasn't used before.
	///
	/// # Errors
	///
	/// [`AuthError::PlatformToken`] when the app trusts no platform, or the
	/// token fails a check; [`AuthError::Config`] when the issuer's keys
	/// couldn't be read; when the rate limiter fails.
	pub(crate) async fn platform_actor(&self, token: &str) -> Result<PlatformActor> {
		let trusted = self
			.inner
			.platform
			.as_ref()
			.ok_or(AuthError::PlatformToken("this app trusts no platform"))?;
		let platform = &trusted.platform;
		let payload = trusted
			.keys
			.issuer_signed(&platform.issuer, token, PLATFORM_TOKEN_TYPE)
			.await
			.map_err(|error| match error {
				AuthError::Provider(why) | AuthError::Config(why) => {
					AuthError::Config(format!("the platform's keys couldn't be read: {why}"))
				}
				other => other,
			})?
			.ok_or(AuthError::PlatformToken(
				"the platform's token isn't one it signed",
			))?;
		let claims: PlatformClaims = serde_json::from_slice(&payload).map_err(|_| {
			AuthError::PlatformToken("the platform's token doesn't say what it should")
		})?;
		let actor = check(platform, &claims, leptoskit_db::now().timestamp())?;
		let used = self
			.limit_attempts(
				"platform-token",
				&format!("{}\n{}", claims.iss, claims.jti),
				Limit::new(
					1,
					Duration::from_secs(PLATFORM_TOKEN_LIFETIME + 2 * SKEW.unsigned_abs()),
				),
			)
			.await;

		match used {
			Ok(()) => Ok(actor),
			Err(AuthError::RateLimited { .. }) => Err(AuthError::PlatformToken(
				"the platform's token was already used",
			)),
			Err(error) => Err(error),
		}
	}
}

/// Checks `claims` for `platform` at `now`, in seconds since the epoch, and
/// says who they name.
fn check(platform: &Platform, claims: &PlatformClaims, now: i64) -> Result<PlatformActor> {
	let refused = |why| Err(AuthError::PlatformToken(why));

	if claims.iss != platform.issuer {
		return refused("the platform's token is from another issuer");
	}

	if claims.aud != platform.audience {
		return refused("the platform's token is for another deployment");
	}

	if claims.exp <= now - SKEW {
		return refused("the platform's token has expired");
	}

	let lifetime = i64::try_from(PLATFORM_TOKEN_LIFETIME).unwrap_or(i64::MAX);

	if claims.iat > now + SKEW
		|| claims.exp < claims.iat
		|| claims.exp - claims.iat > lifetime
		|| claims.auth_time > now + SKEW
	{
		return refused("the platform's token has times that don't fit");
	}

	if !(MIN_JTI..=MAX_JTI).contains(&claims.jti.len()) || claims.sub.trim().is_empty() {
		return refused("the platform's token doesn't say what it should");
	}

	let name: String = claims.name.trim().chars().take(NAME_LENGTH).collect();

	if name.is_empty() {
		return refused("the platform's token doesn't name who's acting");
	}

	let reason = claims
		.reason
		.as_deref()
		.map(|reason| {
			reason
				.trim()
				.chars()
				.take(REASON_LENGTH)
				.collect::<String>()
		})
		.filter(|reason| !reason.is_empty());
	let env_name = claims
		.env_name
		.as_deref()
		.map(|name| name.trim().chars().take(64).collect::<String>())
		.filter(|name| !name.is_empty());
	let authenticated_at = Timestamp::from_timestamp(claims.auth_time, 0).ok_or(
		AuthError::PlatformToken("the platform's token has times that don't fit"),
	)?;

	Ok(PlatformActor {
		name: format!("{}: {name}", platform.name),
		operation: claims.operation,
		authenticated_at,
		reason,
		env_kind: claims.env_kind,
		env_name,
		test_policy: claims.test_policy.clone(),
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	fn platform() -> Platform {
		Platform {
			issuer: "https://cloud.example".into(),
			audience: "env_1".into(),
			name: "Cloud".into(),
		}
	}

	fn claims(now: i64) -> PlatformClaims {
		PlatformClaims {
			iss: "https://cloud.example".into(),
			aud: "env_1".into(),
			sub: "person-1".into(),
			name: "  Ana Lima ".into(),
			iat: now,
			exp: now + 120,
			auth_time: now - 30,
			jti: "0123456789abcdef".into(),
			operation: PlatformOperation::Disable,
			reason: Some("  ".into()),
			env_kind: None,
			env_name: None,
			test_policy: None,
		}
	}

	#[test]
	fn a_good_token_names_the_platform_and_the_person() {
		let now = 1_800_000_000;
		let actor = check(&platform(), &claims(now), now).unwrap();
		assert_eq!(actor.name, "Cloud: Ana Lima");
		assert_eq!(actor.operation, PlatformOperation::Disable);
		assert_eq!(actor.reason, None);
		assert_eq!(actor.authenticated_at.timestamp(), now - 30);
	}

	#[test]
	fn tokens_for_elsewhere_or_out_of_time_are_refused() {
		let now = 1_800_000_000;
		let refused = |change: fn(&mut PlatformClaims)| {
			let mut claims = claims(now);
			change(&mut claims);
			check(&platform(), &claims, now).unwrap_err().to_string()
		};

		assert!(refused(|claims| claims.iss = "https://evil.example".into()).contains("issuer"));
		assert!(refused(|claims| claims.aud = "env_2".into()).contains("deployment"));
		assert!(refused(|claims| claims.exp -= 300).contains("expired"));
		assert!(refused(|claims| claims.exp += 600).contains("times"));
		assert!(refused(|claims| claims.iat += 600).contains("times"));
		assert!(refused(|claims| claims.auth_time += 600).contains("times"));
		assert!(refused(|claims| claims.jti = "short".into()).contains("say"));
		assert!(refused(|claims| claims.sub = " ".into()).contains("say"));
		assert!(refused(|claims| claims.name = " ".into()).contains("name"));
	}

	#[test]
	fn a_platform_without_a_name_is_called_by_its_host() {
		assert_eq!(host("https://cloud.leptoskit.dev"), "cloud.leptoskit.dev");
		assert_eq!(host("not a url"), "not a url");
	}
}
