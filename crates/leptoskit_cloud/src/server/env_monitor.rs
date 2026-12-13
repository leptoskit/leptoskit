//! Control-plane environment variable change detection and operator email
//! alerts.
//!
//! On every startup of `leptoskit-cloud-control`, this module computes a
//! vault-keyed HMAC-SHA256 fingerprint for each tracked environment variable
//! (never storing raw values or unkeyed hashes in the database), compares it
//! against the previous snapshot stored in `control_env_snapshots`, records
//! an immutable `control.env.changed` audit entry in the same transaction,
//! and emails every active cloud operator with a branded warning email in
//! case the change was unexpected.
//!
//! Concurrent replicas rolling out together coordinate through optimistic
//! concurrency (`#[db(version)]`) on the singleton `control` row so admins
//! receive one alert per change rather than one per replica.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use hmac::Mac as _;
use leptoskit_auth::Account;
use leptoskit_auth::Keys;
use leptoskit_auth::Mailer as _;
use leptoskit_db::Db;
use leptoskit_db::DbError;
use leptoskit_db::Json;
use leptoskit_db::Timestamp;
use subtle::ConstantTimeEq as _;

use super::SharedMailer;
use super::audit;
use super::emails::EnvironmentVariableChange;
use super::emails::EnvironmentVariableChangeKind;
use super::emails::EnvironmentVariablesChangedEmail;
use super::emails::environment_variables_changed_mail;
use super::primary_email;
use crate::tables::ControlEnvSnapshot;
use crate::tables::NewControlEnvSnapshot;
use crate::tables::Operator;

type HmacSha256 = hmac::Hmac<sha2::Sha256>;

/// Singleton slot name in `control_env_snapshots`.
const CONTROL_SLOT: &str = "control";

/// Key-derivation purpose for control-plane environment variable fingerprints.
const FINGERPRINT_PURPOSE: &[u8] = b"leptoskit-cloud control env fingerprint v1";

/// Fixed domain constant MAC'd as `key_check` so restarts confirm the stored
/// `key_id` still refers to the same key material before comparing entries.
const KEY_CHECK_MESSAGE: &[u8] = b"leptoskit-cloud control env key check v1";

/// Environment variable name holding the vault's master key ring.
const VAULT_KEYS_ENV: &str = "LEPTOSKIT_CLOUD_VAULT_KEYS";

/// Maximum optimistic-concurrency retries when multiple replicas start
/// simultaneously.
const MAX_CONFLICT_RETRIES: usize = 8;

/// Maximum target length accepted by an audit entry (`max_len = 400`).
const MAX_AUDIT_TARGET_LEN: usize = 400;

/// A snapshot of the control plane's environment variables (`name -> value`).
///
/// Its `Debug` implementation prints only variable names, never values, and
/// it intentionally does not implement `Serialize`.
#[derive(Clone, Default)]
pub struct EnvironmentSnapshot(BTreeMap<String, String>);

impl EnvironmentSnapshot {
	/// Builds a snapshot from `entries`. Blank variable names or blank values
	/// are ignored to match how `leptoskit-cloud-control` reads its
	/// environment.
	#[must_use]
	pub fn new(entries: BTreeMap<String, String>) -> Self {
		let mut cleaned = BTreeMap::new();

		for (name, value) in entries {
			let name = name.trim();
			let value = value.trim();

			if !name.is_empty() && !value.is_empty() {
				cleaned.insert(name.to_owned(), value.to_owned());
			}
		}

		Self(cleaned)
	}

	/// Inserts one variable into the snapshot (ignoring blank names or values).
	pub fn insert(&mut self, name: impl Into<String>, value: impl Into<String>) {
		let name = name.into();
		let value = value.into();
		let name = name.trim();
		let value = value.trim();

		if !name.is_empty() && !value.is_empty() {
			self.0.insert(name.to_owned(), value.to_owned());
		}
	}

	/// Whether the snapshot holds no variables.
	#[must_use]
	pub fn is_empty(&self) -> bool {
		self.0.is_empty()
	}

	/// Number of tracked variables in the snapshot.
	#[must_use]
	pub fn len(&self) -> usize {
		self.0.len()
	}

	/// Whether `name` is present in the snapshot.
	#[must_use]
	pub fn contains(&self, name: &str) -> bool {
		self.0.contains_key(name)
	}

	/// Iterates over `(name, value)` pairs in sorted variable-name order.
	pub(crate) fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
		self.0.iter().map(|(k, v)| (k.as_str(), v.as_str()))
	}
}

impl<K, V> FromIterator<(K, V)> for EnvironmentSnapshot
where
	K: Into<String>,
	V: Into<String>,
{
	fn from_iter<T: IntoIterator<Item = (K, V)>>(iter: T) -> Self {
		let mut snapshot = Self::default();

		for (k, v) in iter {
			snapshot.insert(k, v);
		}

		snapshot
	}
}

impl std::fmt::Debug for EnvironmentSnapshot {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter.debug_set().entries(self.0.keys()).finish()
	}
}

/// Outcome of a startup environment-variable reconciliation pass.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvironmentCheckOutcome {
	/// Changes detected relative to the previous recorded snapshot (empty on
	/// initial baseline or unchanged restarts).
	pub changes: Vec<EnvironmentVariableChange>,
	/// True when the previous snapshot's fingerprint key was no longer in the
	/// active vault key ring, so unchanged variable values could not be
	/// cryptographically re-verified.
	pub key_rotated_without_previous_key: bool,
	/// Number of active cloud operators emailed about the change.
	pub operators_emailed: usize,
}

/// Internal result of the atomic DB snapshot update.
struct RecordedChanges {
	changes: Vec<EnvironmentVariableChange>,
	key_rotated_without_previous_key: bool,
	detected_at: Timestamp,
}

/// Reconciles `snapshot` against `control_env_snapshots`, records an audit
/// entry if anything changed, and emails every active cloud operator using the
/// branded `leptoskit_email` alert template.
///
/// An empty `snapshot` is a no-op (for unit tests that construct a
/// `ControlConfig` directly without an environment). Mail delivery errors are
/// logged to `stderr` per recipient without failing control-plane startup so a
/// transient SMTP outage never takes down the console.
///
/// # Errors
///
/// Returns [`DbError`] if the database cannot be read or updated.
pub(crate) async fn check_and_notify(
	db: &Db,
	vault: &Keys,
	mailer: &SharedMailer,
	origin: &str,
	snapshot: &EnvironmentSnapshot,
	is_dev: bool,
) -> Result<EnvironmentCheckOutcome, DbError> {
	if snapshot.is_empty() {
		return Ok(EnvironmentCheckOutcome {
			changes: Vec::new(),
			key_rotated_without_previous_key: false,
			operators_emailed: 0,
		});
	}

	let Some(recorded) = reconcile_snapshot(db, vault, snapshot, is_dev).await? else {
		return Ok(EnvironmentCheckOutcome {
			changes: Vec::new(),
			key_rotated_without_previous_key: false,
			operators_emailed: 0,
		});
	};

	let recipients = active_operator_emails(db).await?;

	if recipients.is_empty() {
		let summary =
			format_audit_target(&recorded.changes, recorded.key_rotated_without_previous_key);
		eprintln!(
			"leptoskit-cloud: environment variables changed ({summary}), but no active operator \
			 has a verified email address to notify"
		);
		return Ok(EnvironmentCheckOutcome {
			changes: recorded.changes,
			key_rotated_without_previous_key: recorded.key_rotated_without_previous_key,
			operators_emailed: 0,
		});
	}

	let mut emailed = 0usize;

	for recipient in recipients {
		let mail = environment_variables_changed_mail(&EnvironmentVariablesChangedEmail {
			to: &recipient,
			origin,
			detected_at: recorded.detected_at,
			changes: &recorded.changes,
			key_rotated_without_previous_key: recorded.key_rotated_without_previous_key,
		});

		match mailer.send(mail).await {
			Ok(()) => emailed += 1,
			Err(error) => {
				eprintln!(
					"leptoskit-cloud: failed to send environment-variable change alert email: \
					 {error}"
				);
			}
		}
	}

	Ok(EnvironmentCheckOutcome {
		changes: recorded.changes,
		key_rotated_without_previous_key: recorded.key_rotated_without_previous_key,
		operators_emailed: emailed,
	})
}

/// Atomically compares and updates the singleton `control_env_snapshots` row.
///
/// Returns `Ok(Some(...))` only for the replica that actually wins the update
/// for a non-empty diff. Returns `Ok(None)` on first baseline creation,
/// unchanged restarts, ephemeral dev-key refreshes, or when a peer replica
/// already recorded the exact same update first.
async fn reconcile_snapshot(
	db: &Db,
	vault: &Keys,
	snapshot: &EnvironmentSnapshot,
	is_dev: bool,
) -> Result<Option<RecordedChanges>, DbError> {
	let db = db.system("cloud: control env monitor");
	let newest_key_id = vault.newest().to_owned();
	let newest_key = derive_fingerprint_key(vault, &newest_key_id)
		.expect("vault.newest() is always present in the key ring");
	let newest_check = compute_key_check(&newest_key);
	let newest_fingerprints = compute_fingerprints(&newest_key, snapshot);

	let mut attempt = 0usize;

	loop {
		let tx = db.begin().await?;
		let existing = ControlEnvSnapshot::query()
			.filter(|row| row.slot.eq(CONTROL_SLOT))
			.first(&tx)
			.await?;

		let Some(mut row) = existing else {
			match (NewControlEnvSnapshot {
				slot: CONTROL_SLOT.to_owned(),
				key_id: newest_key_id.clone(),
				key_check: newest_check.clone(),
				fingerprints: Json(newest_fingerprints.clone()),
			})
			.insert(&tx)
			.await
			{
				Ok(_) => {
					tx.commit().await?;
					return Ok(None);
				}
				Err(DbError::Conflict { .. } | DbError::Stale { .. })
					if attempt + 1 < MAX_CONFLICT_RETRIES =>
				{
					let _ = tx.rollback().await;
					attempt += 1;
					continue;
				}
				Err(error) => {
					let _ = tx.rollback().await;
					return Err(error);
				}
			}
		};

		let diff = diff_against_stored(&row, vault, snapshot, is_dev);

		match diff {
			DiffOutcome::Unchanged => {
				tx.commit().await?;
				return Ok(None);
			}
			DiffOutcome::SilentDevRefresh => {
				row.key_id.clone_from(&newest_key_id);
				row.key_check.clone_from(&newest_check);
				row.fingerprints = Json(newest_fingerprints.clone());
				match row.save(&tx).await {
					Ok(()) => {
						tx.commit().await?;
						return Ok(None);
					}
					Err(DbError::Conflict { .. } | DbError::Stale { .. })
						if attempt + 1 < MAX_CONFLICT_RETRIES =>
					{
						let _ = tx.rollback().await;
						attempt += 1;
					}
					Err(error) => {
						let _ = tx.rollback().await;
						return Err(error);
					}
				}
			}
			DiffOutcome::Changed {
				changes,
				key_rotated_without_previous_key,
			} => {
				row.key_id.clone_from(&newest_key_id);
				row.key_check.clone_from(&newest_check);
				row.fingerprints = Json(newest_fingerprints.clone());
				match row.save(&tx).await {
					Ok(()) => {
						let target =
							format_audit_target(&changes, key_rotated_without_previous_key);
						audit::record_system(&tx, "control.env.changed", Some(target)).await?;
						tx.commit().await?;
						return Ok(Some(RecordedChanges {
							changes,
							key_rotated_without_previous_key,
							detected_at: chrono::Utc::now(),
						}));
					}
					Err(DbError::Conflict { .. } | DbError::Stale { .. })
						if attempt + 1 < MAX_CONFLICT_RETRIES =>
					{
						let _ = tx.rollback().await;
						attempt += 1;
					}
					Err(error) => {
						let _ = tx.rollback().await;
						return Err(error);
					}
				}
			}
		}
	}
}

enum DiffOutcome {
	Unchanged,
	SilentDevRefresh,
	Changed {
		changes: Vec<EnvironmentVariableChange>,
		key_rotated_without_previous_key: bool,
	},
}

fn diff_against_stored(
	stored: &ControlEnvSnapshot,
	vault: &Keys,
	current: &EnvironmentSnapshot,
	is_dev: bool,
) -> DiffOutcome {
	let stored_map = &stored.fingerprints.0;

	// Check whether the exact vault key that computed the stored snapshot is
	// still present in the active key ring (including during normal rotations
	// where a new key is prepended while keeping the old key).
	if let Some(prev_key) = derive_fingerprint_key(vault, &stored.key_id)
		&& constant_time_hex_eq(&compute_key_check(&prev_key), &stored.key_check)
	{
		let current_under_prev = compute_fingerprints(&prev_key, current);
		let mut changes = Vec::new();
		let mut all_names: BTreeSet<&str> = BTreeSet::new();
		all_names.extend(stored_map.keys().map(String::as_str));
		all_names.extend(current_under_prev.keys().map(String::as_str));

		for name in all_names {
			match (stored_map.get(name), current_under_prev.get(name)) {
				(None, Some(_)) => {
					changes.push(EnvironmentVariableChange {
						name: name.to_owned(),
						kind: EnvironmentVariableChangeKind::Added,
					});
				}
				(Some(_), None) => {
					changes.push(EnvironmentVariableChange {
						name: name.to_owned(),
						kind: EnvironmentVariableChangeKind::Removed,
					});
				}

				(Some(old_mac), Some(new_mac)) if !constant_time_hex_eq(old_mac, new_mac) => {
					changes.push(EnvironmentVariableChange {
						name: name.to_owned(),
						kind: EnvironmentVariableChangeKind::Changed,
					});
				}

				_ => {}
			}
		}

		return if changes.is_empty() {
			DiffOutcome::Unchanged
		} else {
			DiffOutcome::Changed {
				changes,
				key_rotated_without_previous_key: false,
			}
		};
	}

	// The previous fingerprint key is no longer present. In `--dev` mode when
	// neither run configured `LEPTOSKIT_CLOUD_VAULT_KEYS`, `serve --dev` makes
	// a fresh ephemeral key each run, so refresh the baseline silently.
	if is_dev && !current.contains(VAULT_KEYS_ENV) && !stored_map.contains_key(VAULT_KEYS_ENV) {
		return DiffOutcome::SilentDevRefresh;
	}

	// Otherwise, the vault key was retired or replaced without keeping the
	// previous key: compare all variable names and flag
	// `LEPTOSKIT_CLOUD_VAULT_KEYS` as changed while warning admins that
	// existing values couldn't be re-verified.
	let mut changes = Vec::new();
	let mut all_names: BTreeSet<&str> = BTreeSet::new();
	all_names.extend(stored_map.keys().map(String::as_str));
	all_names.extend(current.iter().map(|(name, _)| name));

	for name in all_names {
		match (stored_map.contains_key(name), current.contains(name)) {
			(false, true) => {
				changes.push(EnvironmentVariableChange {
					name: name.to_owned(),
					kind: EnvironmentVariableChangeKind::Added,
				});
			}
			(true, false) => {
				changes.push(EnvironmentVariableChange {
					name: name.to_owned(),
					kind: EnvironmentVariableChangeKind::Removed,
				});
			}

			(true, true) if name == VAULT_KEYS_ENV => {
				changes.push(EnvironmentVariableChange {
					name: name.to_owned(),
					kind: EnvironmentVariableChangeKind::Changed,
				});
			}

			_ => {}
		}
	}

	if changes.is_empty() {
		changes.push(EnvironmentVariableChange {
			name: VAULT_KEYS_ENV.to_owned(),
			kind: EnvironmentVariableChangeKind::Changed,
		});
	}

	DiffOutcome::Changed {
		changes,
		key_rotated_without_previous_key: true,
	}
}

/// Returns the deduplicated, sorted verified email addresses of every active
/// (non-disabled) cloud operator.
async fn active_operator_emails(db: &Db) -> Result<Vec<String>, DbError> {
	let db = db.system("cloud: env monitor operator emails");
	let rows = Operator::query()
		.order_by(|operator| operator.created_at.asc())
		.all(&db)
		.await?;
	let mut emails = BTreeSet::new();

	for row in rows {
		let Some(account) = Account::query()
			.filter(|account| account.id.eq(row.account_id))
			.first(&db)
			.await?
		else {
			continue;
		};

		if account.disabled_at.is_some() {
			continue;
		}

		if let Some(address) = primary_email(&db, row.account_id).await? {
			emails.insert(address);
		}
	}

	Ok(emails.into_iter().collect())
}

fn derive_fingerprint_key(vault: &Keys, key_id: &str) -> Option<[u8; 32]> {
	vault.derive(key_id, FINGERPRINT_PURPOSE)
}

fn compute_key_check(key: &[u8; 32]) -> String {
	let mut mac = <HmacSha256 as hmac::Mac>::new_from_slice(key).expect("HMAC takes any key size");
	mac.update(KEY_CHECK_MESSAGE);
	hex::encode(mac.finalize().into_bytes())
}

fn compute_fingerprints(
	key: &[u8; 32],
	snapshot: &EnvironmentSnapshot,
) -> BTreeMap<String, String> {
	let mut out = BTreeMap::new();

	for (name, value) in snapshot.iter() {
		let mut mac =
			<HmacSha256 as hmac::Mac>::new_from_slice(key).expect("HMAC takes any key size");
		// Length-prefix both parts so ("AB", "C") and ("A", "BC") never
		// collide.
		mac.update(&(name.len() as u64).to_be_bytes());
		mac.update(name.as_bytes());
		mac.update(&(value.len() as u64).to_be_bytes());
		mac.update(value.as_bytes());
		out.insert(name.to_owned(), hex::encode(mac.finalize().into_bytes()));
	}

	out
}

fn constant_time_hex_eq(a: &str, b: &str) -> bool {
	a.len() == b.len() && bool::from(a.as_bytes().ct_eq(b.as_bytes()))
}

fn format_audit_target(
	changes: &[EnvironmentVariableChange],
	key_rotated_without_previous_key: bool,
) -> String {
	let mut parts: Vec<String> = changes
		.iter()
		.map(|change| {
			let prefix = match change.kind {
				EnvironmentVariableChangeKind::Added => '+',
				EnvironmentVariableChangeKind::Changed => '~',
				EnvironmentVariableChangeKind::Removed => '-',
			};

			format!("{prefix}{}", change.name)
		})
		.collect();

	if key_rotated_without_previous_key {
		parts.push("(vault key replaced)".to_owned());
	}

	let joined = parts.join(", ");

	if joined.len() <= MAX_AUDIT_TARGET_LEN {
		return joined;
	}

	let suffix = format!(" (+{} total)", changes.len());
	let budget = MAX_AUDIT_TARGET_LEN.saturating_sub(suffix.len());
	let mut end = budget.min(joined.len());

	while end > 0 && !joined.is_char_boundary(end) {
		end -= 1;
	}

	format!("{}{suffix}", &joined[..end])
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn environment_snapshot_debug_never_leaks_values() {
		let mut snap = EnvironmentSnapshot::default();
		snap.insert(
			"LEPTOSKIT_CLOUD_SMTP_URL",
			"smtps://user:TOP-SECRET-PASS@smtp.example.com",
		);
		snap.insert(
			"LEPTOSKIT_CLOUD_MAIL_FROM",
			"LeptosKit Cloud <cloud@leptoskit.com>",
		);
		let debug = format!("{snap:?}");
		assert!(debug.contains("LEPTOSKIT_CLOUD_SMTP_URL"));
		assert!(debug.contains("LEPTOSKIT_CLOUD_MAIL_FROM"));
		assert!(!debug.contains("TOP-SECRET-PASS"));
		assert!(!debug.contains("cloud@leptoskit.com"));
	}

	#[test]
	fn audit_target_respects_max_length_and_names_kinds() {
		let changes = vec![
			EnvironmentVariableChange {
				name: "LEPTOSKIT_CLOUD_INVITE_ONLY".to_owned(),
				kind: EnvironmentVariableChangeKind::Added,
			},
			EnvironmentVariableChange {
				name: "LEPTOSKIT_CLOUD_MAIL_FROM".to_owned(),
				kind: EnvironmentVariableChangeKind::Changed,
			},
			EnvironmentVariableChange {
				name: "LEPTOSKIT_CLOUD_STRIPE_KEY".to_owned(),
				kind: EnvironmentVariableChangeKind::Removed,
			},
		];
		assert_eq!(
			format_audit_target(&changes, false),
			"+LEPTOSKIT_CLOUD_INVITE_ONLY, ~LEPTOSKIT_CLOUD_MAIL_FROM, -LEPTOSKIT_CLOUD_STRIPE_KEY"
		);

		let many: Vec<_> = (0..50)
			.map(|i| EnvironmentVariableChange {
				name: format!("LEPTOSKIT_CLOUD_CUSTOM_LONG_VARIABLE_NAME_{i:02}"),
				kind: EnvironmentVariableChangeKind::Changed,
			})
			.collect();
		let truncated = format_audit_target(&many, false);
		assert!(truncated.len() <= MAX_AUDIT_TARGET_LEN);
		assert!(truncated.ends_with("(+50 total)"));
	}
}
