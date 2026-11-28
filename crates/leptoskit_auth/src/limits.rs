//! Rate limits: how often one source may try one action.

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use leptoskit_db::Db;
use leptoskit_db::DbError;

use crate::AuthError;
use crate::NewRateLimit;
use crate::RateLimit;
use crate::Result;

/// At most `max` attempts per `window`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limit {
	/// Attempts allowed in a window.
	pub max: u32,
	/// How long a window lasts.
	pub window: Duration,
}

impl Limit {
	/// At most `max` attempts per `window`.
	pub const fn new(max: u32, window: Duration) -> Self {
		Self { max, window }
	}
}

/// A future a [`RateLimiter`] returns.
pub type LimitFuture<'a> = Pin<Box<dyn Future<Output = Result<()>> + Send + 'a>>;

/// Counts attempts. The default keeps its counters in `auth.rate_limits`;
/// implement this to keep them somewhere faster, such as Redis.
pub trait RateLimiter: Send + Sync + 'static {
	/// Counts an attempt under `key`, or fails with
	/// [`AuthError::RateLimited`] when `limit` is already used up. The key
	/// is a hash, never an address.
	fn hit<'a>(&'a self, key: &'a [u8], limit: Limit) -> LimitFuture<'a>;
}

/// Fixed-window counters in the database, updated with compare-and-set, so
/// concurrent attempts on Postgres can't both take the last one.
#[derive(Clone)]
pub struct DbRateLimiter {
	db: Db,
}

impl DbRateLimiter {
	/// Counters in `db`'s `auth.rate_limits`.
	pub fn new(db: &Db) -> Self {
		Self {
			db: db.system("auth: count attempts"),
		}
	}

	async fn count(&self, key: &[u8], limit: Limit) -> Result<()> {
		let window = chrono::TimeDelta::from_std(limit.window)
			.map_err(|_| AuthError::Config("a rate limit window is too long".into()))?;
		let max = i32::try_from(limit.max).unwrap_or(i32::MAX);

		// Each pass reads the counter, then changes it only if nobody else did
		// in between. A lost race reads again; a busy key that keeps losing
		// is refused rather than let through.
		for _ in 0..8 {
			if self.count_once(key, window, max).await? {
				return Ok(());
			}
		}

		Err(AuthError::RateLimited {
			retry_after: Duration::from_secs(1),
		})
	}

	/// One read-then-update pass. Says whether the counter was updated: a
	/// lost race says no, so the caller reads again.
	async fn count_once(&self, key: &[u8], window: chrono::TimeDelta, max: i32) -> Result<bool> {
		let now = leptoskit_db::now();
		let row = RateLimit::query()
			.filter(|limit| limit.key.eq(key.to_vec()))
			.first(&self.db)
			.await?;
		let Some(row) = row else {
			return match self.insert_first(key, now).await {
				Ok(()) => Ok(true),
				Err(Some(error)) => Err(error),
				Err(None) => Ok(false),
			};
		};
		let ends = row.window_start + window;
		let (window_start, count) = next_count(&row, now, ends, max)?;

		let changed = RateLimit::update()
			.filter(|limit| {
				limit.id.eq(row.id)
					& limit.window_start.eq(row.window_start)
					& limit.count.eq(row.count)
			})
			.set(|limit| limit.window_start, window_start)
			.set(|limit| limit.count, count)
			.run(&self.db)
			.await?;

		Ok(changed == 1)
	}

	/// Inserts the first counter for `key`. A conflict means another
	/// request got there first, which is a lost race.
	async fn insert_first(
		&self,
		key: &[u8],
		now: leptoskit_db::Timestamp,
	) -> std::result::Result<(), Option<AuthError>> {
		let inserted = NewRateLimit {
			key: key.to_vec(),
			window_start: now,
			count: 1,
		}
		.insert(&self.db)
		.await;

		match inserted {
			Ok(_) => Ok(()),
			Err(DbError::Conflict { .. }) => Err(None),
			Err(error) => Err(Some(error.into())),
		}
	}
}

/// Where the window stands after this request, or the refusal when the
/// limit is reached.
fn next_count(
	row: &RateLimit,
	now: leptoskit_db::Timestamp,
	ends: leptoskit_db::Timestamp,
	max: i32,
) -> Result<(leptoskit_db::Timestamp, i32)> {
	if now >= ends {
		return Ok((now, 1));
	}

	if row.count >= max {
		return Err(AuthError::RateLimited {
			retry_after: (ends - now).to_std().unwrap_or_default(),
		});
	}

	Ok((row.window_start, row.count + 1))
}

impl RateLimiter for DbRateLimiter {
	fn hit<'a>(&'a self, key: &'a [u8], limit: Limit) -> LimitFuture<'a> {
		Box::pin(self.count(key, limit))
	}
}

/// The limits on each sign-in step. Those per IP address count an IPv6
/// network's `/64` as one address, since one network gives a machine all of
/// it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
	/// Codes sent to one address.
	pub code_per_address: Limit,
	/// Codes requested from one IP address.
	pub code_per_ip: Limit,
	/// Codes tried from one IP address: emailed codes, authenticator codes,
	/// and recovery codes.
	pub verify_per_ip: Limit,
	/// Authenticator and recovery codes tried for one account, from
	/// anywhere.
	pub second_factor_per_account: Limit,
	/// Passwords tried for one address, whether or not it has an account.
	pub password_per_address: Limit,
	/// Passkey and third-party sign-ins started from one IP address. Each
	/// start stores a short-lived challenge, so this bounds the table.
	pub ceremony_per_ip: Limit,
	/// Wrong second factors for one account (authenticator codes, recovery
	/// codes, and passkeys, at sign-in or step-up) before it locks for
	/// [`Limits::lock_for`] and its owner is emailed. Emailed codes don't
	/// count: anyone who knows an address can get those wrong, and locking
	/// on them would let anyone lock anyone out. Wrong passwords count for
	/// the address instead, and pause only password sign-in, for
	/// [`Limits::lock_for`], so the account's other ways in keep working.
	pub failures_before_lock: Limit,
	/// How long a locked account refuses to sign in.
	pub lock_for: Duration,
}

impl Default for Limits {
	fn default() -> Self {
		Self {
			code_per_address: Limit::new(5, Duration::from_mins(15)),
			code_per_ip: Limit::new(20, Duration::from_hours(1)),
			verify_per_ip: Limit::new(30, Duration::from_mins(15)),
			second_factor_per_account: Limit::new(10, Duration::from_mins(15)),
			password_per_address: Limit::new(10, Duration::from_mins(15)),
			ceremony_per_ip: Limit::new(120, Duration::from_mins(15)),
			failures_before_lock: Limit::new(20, Duration::from_hours(24)),
			lock_for: Duration::from_hours(1),
		}
	}
}

#[cfg(all(
	test,
	feature = "oauth",
	feature = "passkey",
	feature = "password",
	feature = "solana",
	feature = "sqlite"
))]
mod tests {
	use leptoskit_db::Id;
	use leptoskit_db::Pubkey;
	use leptoskit_db::Signature;

	use super::*;
	use crate::Aal;
	use crate::Auth;
	use crate::Mailbox;
	use crate::PasswordOptions;
	use crate::Provider;
	use crate::RequestInfo;
	use crate::SessionToken;
	use crate::SignedIn;
	use crate::SolanaOptions;
	use crate::WalletProof;

	/// Each step that has a limit per address.
	#[derive(Clone, Copy, Debug)]
	enum Step {
		CodeSent,
		CodeChecked,
		PasswordTried,
		PasswordReset,
		PasskeyStarted,
		PasskeyFinished,
		ProviderStarted,
		SecondStepFinished,
		SteppedUp,
		WalletStarted,
		WalletFinished,
	}

	const STEPS: [Step; 11] = [
		Step::CodeSent,
		Step::CodeChecked,
		Step::PasswordTried,
		Step::PasswordReset,
		Step::PasskeyStarted,
		Step::PasskeyFinished,
		Step::ProviderStarted,
		Step::SecondStepFinished,
		Step::SteppedUp,
		Step::WalletStarted,
		Step::WalletFinished,
	];

	fn from(ip: &str) -> RequestInfo {
		RequestInfo {
			ip: Some(ip.parse().expect("an IP address")),
			..RequestInfo::default()
		}
	}

	/// Sign-in over a fresh database, with every way to sign in on, and one
	/// attempt per address at each step that has a limit per address.
	async fn sign_in() -> Auth {
		let db = leptoskit_db::testing::sqlite().await;
		Auth::builder(&db, crate::Keys::single("test", [3; 32]))
			.mailer(Mailbox::new())
			.origin("https://notes.example")
			.provider(Provider::github("client", "secret"))
			.passwords(PasswordOptions::default())
			.solana(SolanaOptions {
				sign_in: true,
				..SolanaOptions::default()
			})
			.limits(Limits {
				code_per_ip: Limit::new(1, Duration::from_mins(15)),
				verify_per_ip: Limit::new(1, Duration::from_mins(15)),
				ceremony_per_ip: Limit::new(1, Duration::from_mins(15)),
				..Limits::default()
			})
			.build()
			.expect("sign-in builds")
	}

	/// Whether `result` says a limit per address refused it.
	fn limited<T>(result: Result<T>) -> bool {
		result.is_err_and(|error| matches!(error, AuthError::RateLimited { .. }))
	}

	/// Asks for `step` from `request`: whether a limit per address refused it.
	async fn refused(step: Step, auth: &Auth, request: &RequestInfo) -> bool {
		match step {
			Step::CodeSent => limited(auth.send_email_code("ada@example.com", request).await),
			Step::CodeChecked => {
				limited(
					auth.verify_email_code("ada@example.com", "AAAA-AAAA", request)
						.await,
				)
			}
			Step::PasswordTried => {
				limited(
					auth.sign_in_with_password("ada@example.com", "a wrong password", request)
						.await,
				)
			}
			Step::PasswordReset => {
				limited(
					auth.reset_password("ada@example.com", "AAAA-AAAA", "short", request)
						.await,
				)
			}
			Step::PasskeyStarted => limited(auth.begin_passkey_sign_in(request).await),
			Step::PasskeyFinished => {
				// Nothing of the answer is read before the limit.
				let credential = serde_json::from_value(serde_json::json!({
					"id": "AA",
					"rawId": "AA",
					"type": "public-key",
					"extensions": {},
					"response": {
						"authenticatorData": "AA",
						"clientDataJSON": "AA",
						"signature": "AA"
					}
				}))
				.expect("a passkey's answer");
				limited(
					auth.finish_passkey_sign_in(
						&SessionToken::new("unissued"),
						&credential,
						request,
					)
					.await,
				)
			}
			Step::ProviderStarted => {
				limited(auth.start_provider("github", None, None, request).await)
			}
			Step::SecondStepFinished => {
				limited(
					auth.complete_sign_in(&SessionToken::new("unissued"), "123456", request)
						.await,
				)
			}
			Step::SteppedUp => {
				let me = SignedIn {
					account: Id::new(),
					session: Id::new(),
					aal: Aal::One,
					authenticated_at: leptoskit_db::now(),
					mfa_at: None,
				};
				limited(auth.step_up(&me, "123456", request).await)
			}
			Step::WalletStarted => limited(auth.begin_wallet_sign_in(request).await),
			Step::WalletFinished => {
				let proof = WalletProof {
					address: Pubkey::from_bytes([1; 32]),
					message: String::new(),
					signature: Signature::from_bytes([2; 64]),
				};
				limited(
					auth.finish_wallet_sign_in(&SessionToken::new("unissued"), &proof, request)
						.await,
				)
			}
		}
	}

	/// Whether the limit per address that `first` used refuses `second` at
	/// `step`.
	async fn refused_after(first: &str, second: &str, step: Step) -> bool {
		let auth = sign_in().await;
		assert!(
			!refused(step, &auth, &from(first)).await,
			"{step:?}: {first} is the first request"
		);
		refused(step, &auth, &from(second)).await
	}

	#[tokio::test]
	async fn addresses_of_one_ipv6_network_share_the_limits_per_address() {
		for step in STEPS {
			assert!(
				refused_after("2001:db8:1:2::1", "2001:db8:1:2::1", step).await,
				"{step:?}"
			);
			assert!(
				refused_after("2001:db8:1:2::1", "2001:db8:1:2::2", step).await,
				"{step:?}"
			);
		}
	}

	#[tokio::test]
	async fn other_ipv6_networks_and_other_ipv4_addresses_count_apart() {
		for step in STEPS {
			assert!(
				!refused_after("2001:db8:1:2::1", "2001:db8:1:3::1", step).await,
				"{step:?}"
			);
			assert!(
				!refused_after("203.0.113.9", "203.0.113.10", step).await,
				"{step:?}"
			);
		}
	}

	#[tokio::test]
	async fn an_ipv4_address_written_as_ipv6_is_still_that_address() {
		for step in STEPS {
			assert!(
				refused_after("203.0.113.9", "::ffff:203.0.113.9", step).await,
				"{step:?}"
			);
			assert!(
				!refused_after("::ffff:203.0.113.9", "::ffff:203.0.113.10", step).await,
				"{step:?}"
			);
		}
	}
}
