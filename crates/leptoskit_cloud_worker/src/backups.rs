//! Managed Postgres backup storage (local directory and S3/R2 bucket) with
//! atomic writes, sidecar ownership metadata, integrity verification, and
//! expiry cleanup.

use std::future;
use std::path::Path;
use std::path::PathBuf;

use chrono::DateTime;
use chrono::Utc;
use futures::StreamExt as _;
use futures::TryStreamExt as _;
use leptoskit_cloud::workers::MAX_BACKUP_LOCATION;
use sha2::Digest as _;
use tokio::io::AsyncReadExt as _;
use tokio::io::AsyncWriteExt as _;
use uuid::Uuid;

use crate::s3::S3Client;

/// Maximum size of a backup `.meta.json` sidecar file.
const MAX_META_BYTES: u64 = 64 * 1024;

/// Maximum concurrent S3 object `GET` or `DELETE` calls during backup cleanup.
const S3_PRUNE_CONCURRENCY: usize = 16;

/// Ownership and integrity metadata written alongside every dump so a restore
/// can prove the dump belongs to the target database and has not been altered.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BackupMetadata {
	pub backup_id: Uuid,
	pub environment_id: Uuid,
	pub database: String,
	pub expires_at: DateTime<Utc>,
	pub sha256: String,
	pub bytes: u64,
}

/// Where a cluster worker stores and retrieves database backup dumps.
#[derive(Clone, Debug)]
pub enum BackupStore {
	/// Local filesystem directory with atomic writes and `.meta.json` sidecars.
	Local { root: PathBuf },
	/// S3/R2 bucket accessed with `SigV4` credentials.
	S3(Box<S3Client>),
}

impl BackupStore {
	/// Creates a local directory backup store rooted at `root`.
	#[must_use]
	pub fn local(root: PathBuf) -> Self {
		Self::Local { root }
	}

	/// Creates an S3/R2 backup store backed by `client`.
	#[must_use]
	pub fn s3(client: S3Client) -> Self {
		Self::S3(Box::new(client))
	}

	/// Persists a completed dump file from `temp_dump` together with its
	/// sidecar ownership metadata, returning a credential-free `location`
	/// string bounded by [`MAX_BACKUP_LOCATION`].
	///
	/// # Errors
	///
	/// Returns a sanitized error message if storage fails; leaves no partial
	/// artifact behind on failure.
	pub async fn store_from_file(
		&self,
		temp_dump: &Path,
		metadata: &BackupMetadata,
	) -> Result<String, String> {
		validate_managed_db_name(&metadata.database)?;
		let meta_bytes = serde_json::to_vec_pretty(metadata)
			.map_err(|error| format!("couldn't encode backup metadata: {error}"))?;

		let location = match self {
			Self::Local { root } => store_local(root, temp_dump, metadata, &meta_bytes).await?,
			Self::S3(client) => store_s3(client, temp_dump, metadata, meta_bytes).await?,
		};

		validate_location_shape(&location)?;
		Ok(location)
	}

	/// Validates `location`, verifies sidecar metadata ownership against
	/// `expected_database` and `expected_environment`, streams/downloads the
	/// dump into `dest_dump`, and verifies exact byte size and SHA-256 digest.
	///
	/// # Errors
	///
	/// Fails without touching the live database if `location` is invalid,
	/// metadata is missing or belongs to another database/environment, or the
	/// dump checksum/size does not match metadata.
	pub async fn load_verified(
		&self,
		location: &str,
		expected_database: &str,
		expected_environment: Uuid,
		dest_dump: &Path,
	) -> Result<BackupMetadata, String> {
		validate_location_shape(location)?;
		validate_managed_db_name(expected_database)?;

		let meta = match self {
			Self::Local { root } => {
				load_local_verified(
					root,
					location,
					expected_database,
					expected_environment,
					dest_dump,
				)
				.await?
			}
			Self::S3(client) => {
				load_s3_verified(
					client,
					location,
					expected_database,
					expected_environment,
					dest_dump,
				)
				.await?
			}
		};

		Ok(meta)
	}

	/// Deletes all stored backups whose `expires_at <= now`. Returns the
	/// number of expired dumps removed.
	///
	/// # Errors
	///
	/// Returns an error if the store cannot be scanned.
	pub async fn prune_expired(&self, now: DateTime<Utc>) -> Result<usize, String> {
		match self {
			Self::Local { root } => prune_local_expired(root, now).await,
			Self::S3(client) => prune_s3_expired(client, now).await,
		}
	}

	/// Deletes all stored backups belonging to `database` (called when an
	/// environment is destroyed). Returns the number of dumps removed.
	///
	/// # Errors
	///
	/// Returns an error if `database` is not a managed database name or
	/// deletion fails.
	pub async fn delete_for_database(&self, database: &str) -> Result<usize, String> {
		validate_managed_db_name(database)?;

		match self {
			Self::Local { root } => delete_local_for_database(root, database).await,
			Self::S3(client) => delete_s3_for_database(client, database).await,
		}
	}
}

/// Validates a `BackupTaken::location` against length, control characters,
/// path traversal, and embedded credentials.
///
/// # Errors
///
/// Returns an error string when `location` violates contract invariants.
pub fn validate_location_shape(location: &str) -> Result<(), String> {
	if location.is_empty() || location.len() > MAX_BACKUP_LOCATION {
		return Err(format!(
			"backup location must be between 1 and {MAX_BACKUP_LOCATION} characters"
		));
	}

	if location
		.chars()
		.any(|c| c.is_control() || c.is_whitespace() || matches!(c, '\\' | '?' | '#' | '@' | '%'))
	{
		return Err("backup location contains forbidden characters".to_owned());
	}

	if location.contains("..") {
		return Err("backup location must not contain path traversal segments".to_owned());
	}

	Ok(())
}

/// Ensures `name` is an `env_<32hex>` or `ntf_<32hex>` managed database name.
fn validate_managed_db_name(name: &str) -> Result<(), String> {
	let hex = name
		.strip_prefix("env_")
		.or_else(|| name.strip_prefix("ntf_"))
		.unwrap_or_default();

	if hex.len() == 32
		&& hex
			.bytes()
			.all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
	{
		Ok(())
	} else {
		Err("database name isn't an environment's".to_owned())
	}
}

fn verify_metadata_ownership(
	meta: &BackupMetadata,
	expected_database: &str,
	expected_environment: Uuid,
) -> Result<(), String> {
	if meta.database != expected_database {
		return Err(format!(
			"backup metadata is for database `{}`, not `{expected_database}`",
			meta.database
		));
	}

	if meta.environment_id != expected_environment {
		return Err("backup metadata belongs to a different environment".to_owned());
	}

	if meta.sha256.len() != 64 || !meta.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
		return Err("backup metadata has an invalid sha256 digest".to_owned());
	}

	Ok(())
}

fn parse_local_location(location: &str) -> Result<(&str, Uuid), String> {
	let rest = location
		.strip_prefix("local://")
		.ok_or_else(|| "backup location does not match local backup storage".to_owned())?;
	let (database, filename) = rest
		.split_once('/')
		.ok_or_else(|| "malformed local backup location".to_owned())?;

	if filename.contains('/') {
		return Err("malformed local backup location".to_owned());
	}

	validate_managed_db_name(database)?;
	let raw_id = filename
		.strip_suffix(".dump")
		.ok_or_else(|| "backup location must reference a `.dump` artifact".to_owned())?;
	let backup_id = Uuid::parse_str(raw_id)
		.map_err(|_| "backup location has an invalid backup identifier".to_owned())?;
	Ok((database, backup_id))
}

fn parse_s3_location<'a>(client: &S3Client, location: &'a str) -> Result<&'a str, String> {
	let prefix = format!("s3://{}/", client.bucket());
	let key = location.strip_prefix(&prefix).ok_or_else(|| {
		"backup location does not match this worker's configured S3 backup bucket".to_owned()
	})?;

	if key.is_empty()
		|| !is_dump_extension(key)
		|| key
			.split('/')
			.any(|seg| seg.is_empty() || seg == "." || seg == "..")
	{
		return Err("malformed S3 backup location key".to_owned());
	}
	let expected_root = client.prefixed_key("backups/");

	if !key.starts_with(&expected_root) {
		return Err("S3 backup location is outside the worker's backups prefix".to_owned());
	}

	Ok(key)
}

fn is_dump_extension(name: &str) -> bool {
	Path::new(name)
		.extension()
		.is_some_and(|ext| ext.eq_ignore_ascii_case("dump"))
}

async fn store_local(
	root: &Path,
	temp_dump: &Path,
	metadata: &BackupMetadata,
	meta_bytes: &[u8],
) -> Result<String, String> {
	let db_dir = root.join(&metadata.database);
	tokio::fs::create_dir_all(&db_dir)
		.await
		.map_err(|error| format!("couldn't create backup directory: {error}"))?;

	let nonce = Uuid::new_v4().simple();
	let tmp_dump_path = db_dir.join(format!(".tmp-{nonce}.dump"));
	let tmp_meta_path = db_dir.join(format!(".tmp-{nonce}.meta.json"));
	let final_dump_path = db_dir.join(format!("{}.dump", metadata.backup_id));
	let final_meta_path = db_dir.join(format!("{}.meta.json", metadata.backup_id));

	// Copy into the destination directory first so final rename is atomic on
	// the same filesystem even when temp_dump lives in /tmp.
	if let Err(error) = copy_and_sync(temp_dump, &tmp_dump_path).await {
		let _ = tokio::fs::remove_file(&tmp_dump_path).await;

		return Err(error);
	}

	if let Err(error) = write_and_sync(&tmp_meta_path, meta_bytes).await {
		let _ = tokio::fs::remove_file(&tmp_dump_path).await;
		let _ = tokio::fs::remove_file(&tmp_meta_path).await;

		return Err(error);
	}

	if let Err(error) = tokio::fs::rename(&tmp_dump_path, &final_dump_path).await {
		let _ = tokio::fs::remove_file(&tmp_dump_path).await;
		let _ = tokio::fs::remove_file(&tmp_meta_path).await;

		return Err(format!("couldn't commit backup dump atomically: {error}"));
	}

	if let Err(error) = tokio::fs::rename(&tmp_meta_path, &final_meta_path).await {
		let _ = tokio::fs::remove_file(&tmp_meta_path).await;
		let _ = tokio::fs::remove_file(&final_dump_path).await;
		return Err(format!(
			"couldn't commit backup metadata atomically: {error}"
		));
	}

	Ok(format!(
		"local://{}/{}.dump",
		metadata.database, metadata.backup_id
	))
}

async fn store_s3(
	client: &S3Client,
	temp_dump: &Path,
	metadata: &BackupMetadata,
	meta_bytes: Vec<u8>,
) -> Result<String, String> {
	let dump_key = client.prefixed_key(&format!(
		"backups/{}/{}.dump",
		metadata.database, metadata.backup_id
	));
	let meta_key = client.prefixed_key(&format!(
		"backups/{}/{}.meta.json",
		metadata.database, metadata.backup_id
	));
	let location = client.s3_uri(&dump_key);
	validate_location_shape(&location)?;

	client.put_dump(&dump_key, temp_dump, metadata).await?;

	if let Err(error) = client
		.put_object(&meta_key, meta_bytes, Some("application/json"), None, None)
		.await
	{
		let _ = client.delete_object(&dump_key).await;

		return Err(error);
	}

	Ok(location)
}

async fn load_local_verified(
	root: &Path,
	location: &str,
	expected_database: &str,
	expected_environment: Uuid,
	dest_dump: &Path,
) -> Result<BackupMetadata, String> {
	let (database, backup_id) = parse_local_location(location)?;
	let db_dir = root.join(database);
	let dump_path = db_dir.join(format!("{backup_id}.dump"));
	let meta_path = db_dir.join(format!("{backup_id}.meta.json"));

	let meta_file = tokio::fs::metadata(&meta_path)
		.await
		.map_err(|_| "backup sidecar metadata is missing".to_owned())?;

	if meta_file.len() > MAX_META_BYTES {
		return Err("backup sidecar metadata exceeds maximum allowed size".to_owned());
	}

	let meta_raw = tokio::fs::read(&meta_path)
		.await
		.map_err(|error| format!("couldn't read backup metadata: {error}"))?;
	let meta: BackupMetadata = serde_json::from_slice(&meta_raw)
		.map_err(|error| format!("invalid backup metadata JSON: {error}"))?;
	verify_metadata_ownership(&meta, expected_database, expected_environment)?;

	if database != expected_database || backup_id != meta.backup_id {
		return Err("backup sidecar does not match the requested artifact".into());
	}

	let mut source = tokio::fs::File::open(&dump_path)
		.await
		.map_err(|_| "backup dump file is missing".to_owned())?;
	let mut dest = tokio::fs::File::create(dest_dump)
		.await
		.map_err(|error| format!("couldn't stage restore dump: {error}"))?;

	let mut hasher = sha2::Sha256::new();
	let mut total = 0_u64;
	let mut buf = vec![0_u8; 64 * 1024];

	loop {
		let read = source
			.read(&mut buf)
			.await
			.map_err(|error| format!("couldn't read backup dump: {error}"))?;

		if read == 0 {
			break;
		}

		total = total.saturating_add(read as u64);

		if total > meta.bytes {
			drop(dest);
			let _ = tokio::fs::remove_file(dest_dump).await;

			return Err("backup dump size exceeds recorded metadata size".to_owned());
		}

		hasher.update(&buf[..read]);
		dest.write_all(&buf[..read])
			.await
			.map_err(|error| format!("couldn't write staged restore dump: {error}"))?;
	}

	dest.flush()
		.await
		.map_err(|error| format!("couldn't flush staged restore dump: {error}"))?;
	drop(dest);

	let actual_sha256 = hex::encode(hasher.finalize());

	if total != meta.bytes || !actual_sha256.eq_ignore_ascii_case(&meta.sha256) {
		let _ = tokio::fs::remove_file(dest_dump).await;
		return Err(
			"backup dump failed integrity verification (size or sha256 mismatch)".to_owned(),
		);
	}

	Ok(meta)
}

async fn load_s3_verified(
	client: &S3Client,
	location: &str,
	expected_database: &str,
	expected_environment: Uuid,
	dest_dump: &Path,
) -> Result<BackupMetadata, String> {
	let dump_key = parse_s3_location(client, location)?;
	let meta_key = format!(
		"{}.meta.json",
		dump_key
			.strip_suffix(".dump")
			.ok_or_else(|| "malformed S3 backup location key".to_owned())?
	);

	let meta_raw = client
		.get_object(&meta_key, Some(MAX_META_BYTES))
		.await
		.map_err(|error| format!("couldn't fetch backup sidecar metadata: {error}"))?;
	let meta: BackupMetadata = serde_json::from_slice(&meta_raw)
		.map_err(|error| format!("invalid backup metadata JSON: {error}"))?;
	verify_metadata_ownership(&meta, expected_database, expected_environment)?;

	if dump_key
		!= client.prefixed_key(&format!(
			"backups/{expected_database}/{}.dump",
			meta.backup_id
		)) {
		return Err("backup sidecar does not match the requested artifact".into());
	}
	let mut response = client
		.get_response(dump_key, Some(meta.bytes))
		.await
		.map_err(|error| format!("couldn't fetch backup dump: {error}"))?;
	let mut bytes = 0_u64;
	let mut digest = sha2::Sha256::new();
	let mut file = tokio::fs::File::create(dest_dump)
		.await
		.map_err(|error| error.to_string())?;

	while let Some(chunk) = response.chunk().await.map_err(|error| error.to_string())? {
		bytes = bytes.saturating_add(chunk.len() as u64);

		if bytes > meta.bytes {
			return Err("backup dump exceeds recorded size".into());
		}

		digest.update(&chunk);
		file.write_all(&chunk)
			.await
			.map_err(|error| error.to_string())?;
	}

	file.flush().await.map_err(|error| error.to_string())?;
	let actual_sha256 = hex::encode(digest.finalize());

	if bytes != meta.bytes || !actual_sha256.eq_ignore_ascii_case(&meta.sha256) {
		return Err(
			"backup dump failed integrity verification (size or sha256 mismatch)".to_owned(),
		);
	}

	Ok(meta)
}

async fn prune_local_expired(root: &Path, now: DateTime<Utc>) -> Result<usize, String> {
	let mut entries = match tokio::fs::read_dir(root).await {
		Ok(entries) => entries,

		Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
		Err(error) => return Err(format!("couldn't read backup root: {error}")),
	};

	let mut removed = 0_usize;

	while let Some(db_entry) = entries
		.next_entry()
		.await
		.map_err(|error| format!("couldn't iterate backup root: {error}"))?
	{
		let db_path = db_entry.path();
		let Ok(file_type) = db_entry.file_type().await else {
			continue;
		};

		if !file_type.is_dir() {
			continue;
		}

		let Ok(mut files) = tokio::fs::read_dir(&db_path).await else {
			continue;
		};

		while let Ok(Some(file_entry)) = files.next_entry().await {
			let meta_path = file_entry.path();
			let Some(name) = meta_path.file_name().and_then(|n| n.to_str()) else {
				continue;
			};
			let Some(stem) = name.strip_suffix(".meta.json") else {
				continue;
			};
			let Ok(raw) = tokio::fs::read(&meta_path).await else {
				continue;
			};

			let Ok(meta) = serde_json::from_slice::<BackupMetadata>(&raw) else {
				continue;
			};

			if meta.expires_at <= now {
				let dump_path = db_path.join(format!("{stem}.dump"));
				remove_artifact(&dump_path).await?;
				remove_artifact(&meta_path).await?;
				removed += 1;
			}
		}

		// Remove empty database directory best-effort.
		let _ = tokio::fs::remove_dir(&db_path).await;
	}
	Ok(removed)
}

async fn prune_s3_expired(client: &S3Client, now: DateTime<Utc>) -> Result<usize, String> {
	let prefix = client.prefixed_key("backups/");
	let keys = client.list_keys(&prefix).await?;
	let candidates: Vec<(String, String)> = keys
		.into_iter()
		.filter_map(|key| {
			let stem = key.strip_suffix(".meta.json")?;
			let dump_key = format!("{stem}.dump");
			Some((key, dump_key))
		})
		.collect();

	let expired: Vec<(String, String)> = futures::stream::iter(candidates)
		.map(|(meta_key, dump_key)| async move {
			let raw = client
				.get_object(&meta_key, Some(MAX_META_BYTES))
				.await
				.ok()?;
			let meta = serde_json::from_slice::<BackupMetadata>(&raw).ok()?;
			(meta.expires_at <= now).then_some((meta_key, dump_key))
		})
		.buffer_unordered(S3_PRUNE_CONCURRENCY)
		.filter_map(future::ready)
		.collect()
		.await;

	let removed = expired.len();
	futures::stream::iter(expired)
		.map(|(meta_key, dump_key)| async move {
			// Delete the dump before its sidecar so a partial failure leaves
			// the backup discoverable on the next cleanup pass.
			client.delete_object(&dump_key).await?;
			client.delete_object(&meta_key).await?;
			Ok::<(), String>(())
		})
		.buffer_unordered(S3_PRUNE_CONCURRENCY)
		.try_collect::<Vec<()>>()
		.await?;

	Ok(removed)
}

async fn remove_artifact(path: &Path) -> Result<(), String> {
	match tokio::fs::remove_file(path).await {
		Ok(()) => Ok(()),

		Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
		Err(error) => Err(format!("couldn't remove backup artifact: {error}")),
	}
}

async fn delete_local_for_database(root: &Path, database: &str) -> Result<usize, String> {
	let db_dir = root.join(database);

	let mut entries = match tokio::fs::read_dir(&db_dir).await {
		Ok(entries) => entries,

		Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
		Err(error) => return Err(format!("couldn't read database backup dir: {error}")),
	};

	let mut removed = 0_usize;

	while let Some(entry) = entries
		.next_entry()
		.await
		.map_err(|error| format!("couldn't iterate database backup dir: {error}"))?
	{
		let path = entry.path();

		if path
			.file_name()
			.and_then(|n| n.to_str())
			.is_some_and(is_dump_extension)
		{
			removed += 1;
		}
		remove_artifact(&path).await?;
	}
	let _ = tokio::fs::remove_dir(&db_dir).await;
	Ok(removed)
}

async fn delete_s3_for_database(client: &S3Client, database: &str) -> Result<usize, String> {
	let prefix = client.prefixed_key(&format!("backups/{database}/"));
	let keys = client.list_keys(&prefix).await?;
	let removed = keys.iter().filter(|key| is_dump_extension(key)).count();

	futures::stream::iter(keys)
		.map(|key| async move { client.delete_object(&key).await })
		.buffer_unordered(S3_PRUNE_CONCURRENCY)
		.try_collect::<Vec<()>>()
		.await?;

	Ok(removed)
}

async fn copy_and_sync(from: &Path, to: &Path) -> Result<(), String> {
	let mut src = tokio::fs::File::open(from)
		.await
		.map_err(|error| format!("couldn't open staged backup: {error}"))?;
	let mut dst = tokio::fs::File::create(to)
		.await
		.map_err(|error| format!("couldn't create backup artifact: {error}"))?;
	tokio::io::copy(&mut src, &mut dst)
		.await
		.map_err(|error| format!("couldn't copy backup artifact: {error}"))?;
	dst.sync_all()
		.await
		.map_err(|error| format!("couldn't sync backup artifact: {error}"))?;
	Ok(())
}

async fn write_and_sync(path: &Path, bytes: &[u8]) -> Result<(), String> {
	let mut file = tokio::fs::File::create(path)
		.await
		.map_err(|error| format!("couldn't create file: {error}"))?;
	file.write_all(bytes)
		.await
		.map_err(|error| format!("couldn't write file: {error}"))?;
	file.sync_all()
		.await
		.map_err(|error| format!("couldn't sync file: {error}"))?;
	Ok(())
}

#[cfg(test)]
mod tests {
	use std::collections::BTreeMap;
	use std::sync::Arc;
	use std::sync::Mutex;
	use std::sync::atomic::AtomicUsize;
	use std::sync::atomic::Ordering;
	use std::time::Duration;

	use chrono::Duration as ChronoDuration;
	use leptoskit_axum::axum::Router;
	use leptoskit_axum::axum::body::Bytes;
	use leptoskit_axum::axum::extract::State;
	use leptoskit_axum::axum::http::Method;
	use leptoskit_axum::axum::http::StatusCode;
	use leptoskit_axum::axum::http::Uri;
	use leptoskit_axum::axum::response::IntoResponse as _;
	use leptoskit_axum::axum::response::Response;
	use leptoskit_axum::axum::routing::any;

	use super::*;
	use crate::s3::S3Credentials;
	use crate::s3::S3Target;

	#[tokio::test]
	async fn local_store_round_trips_verifies_ownership_integrity_and_prunes_expired() {
		let dir = tempfile::tempdir().expect("tempdir");
		let store = BackupStore::local(dir.path().join("backups"));
		let env_a = Uuid::from_u128(1);
		let env_b = Uuid::from_u128(2);
		let db_a = format!("env_{}", env_a.simple());
		let db_b = format!("env_{}", env_b.simple());

		let payload = b"PGDMP-fake-custom-dump-bytes";
		let sha256 = hex::encode(sha2::Sha256::digest(payload));
		let staged = dir.path().join("staged.dump");
		tokio::fs::write(&staged, payload).await.expect("write");

		let meta = BackupMetadata {
			backup_id: Uuid::from_u128(100),
			environment_id: env_a,
			database: db_a.clone(),
			expires_at: Utc::now() - ChronoDuration::hours(1),
			sha256,
			bytes: payload.len() as u64,
		};
		let location = store
			.store_from_file(&staged, &meta)
			.await
			.expect("store backup");
		assert_eq!(location, format!("local://{db_a}/{}.dump", meta.backup_id));

		// Valid restore load succeeds and matches bytes.
		let restored = dir.path().join("restored.dump");
		let loaded = store
			.load_verified(&location, &db_a, env_a, &restored)
			.await
			.expect("verified load");
		assert_eq!(loaded, meta);
		assert_eq!(tokio::fs::read(&restored).await.expect("read"), payload);

		// Cross-database spoofing is rejected.
		let err = store
			.load_verified(&location, &db_b, env_b, &restored)
			.await
			.expect_err("reject cross-db");
		assert!(err.contains("not"), "{err}");

		// Path traversal & bad schemes are rejected.
		for bad in [
			"local://../etc/passwd.dump",
			"file:///tmp/x.dump",
			"s3://bucket/key.dump",
			"local://env_00000000000000000000000000000001/bad\nid.dump",
		] {
			assert!(
				store
					.load_verified(bad, &db_a, env_a, &restored)
					.await
					.is_err(),
				"must reject {bad}"
			);
		}

		// Corrupting dump bytes fails SHA-256 verification.
		let on_disk = dir
			.path()
			.join("backups")
			.join(&db_a)
			.join(format!("{}.dump", meta.backup_id));
		tokio::fs::write(&on_disk, b"PGDMP-corrupted-bytes-123456")
			.await
			.expect("corrupt");
		let err = store
			.load_verified(&location, &db_a, env_a, &restored)
			.await
			.expect_err("reject corrupted");
		assert!(err.contains("integrity"), "{err}");

		// Expired backup is pruned cleanly.
		let pruned = store.prune_expired(Utc::now()).await.expect("prune");
		assert_eq!(pruned, 1);
		assert!(!on_disk.exists());
	}

	#[derive(Default)]
	struct FakeS3State {
		objects: Mutex<BTreeMap<String, Vec<u8>>>,
		active_gets: AtomicUsize,
		peak_gets: AtomicUsize,
		active_deletes: AtomicUsize,
		peak_deletes: AtomicUsize,
		delete_order: Mutex<Vec<String>>,
		fail_delete_path: Mutex<Option<String>>,
		delay: Duration,
	}

	struct InFlightGuard<'a>(&'a AtomicUsize);

	impl Drop for InFlightGuard<'_> {
		fn drop(&mut self) {
			self.0.fetch_sub(1, Ordering::SeqCst);
		}
	}

	fn enter_inflight<'a>(active: &'a AtomicUsize, peak: &AtomicUsize) -> InFlightGuard<'a> {
		let current = active.fetch_add(1, Ordering::SeqCst) + 1;
		peak.fetch_max(current, Ordering::SeqCst);
		InFlightGuard(active)
	}

	fn list_s3_response(state: &FakeS3State, bucket: &str, query: &str) -> Response {
		let requested_prefix = url::form_urlencoded::parse(query.as_bytes())
			.find_map(|(key, value)| (key == "prefix").then(|| value.into_owned()))
			.unwrap_or_default();
		let bucket_prefix = format!("{bucket}/");
		let guard = state.objects.lock().expect("lock");
		let mut xml = String::from("<ListBucketResult>");

		for full_key in guard.keys() {
			if let Some(rel) = full_key.strip_prefix(&bucket_prefix)
				&& rel.starts_with(&requested_prefix)
			{
				xml.push_str("<Contents><Key>");
				xml.push_str(rel);
				xml.push_str("</Key></Contents>");
			}
		}

		xml.push_str("</ListBucketResult>");
		(StatusCode::OK, xml).into_response()
	}

	async fn fake_s3_handler(
		State(state): State<Arc<FakeS3State>>,
		method: Method,
		uri: Uri,
		body: Bytes,
	) -> Response {
		let path = uri.path().trim_start_matches('/');

		if method == Method::GET && uri.query().is_some_and(|q| q.contains("list-type=2")) {
			return list_s3_response(&state, path, uri.query().unwrap_or_default());
		}

		match method {
			Method::PUT => {
				state
					.objects
					.lock()
					.expect("lock")
					.insert(path.to_owned(), body.to_vec());
				StatusCode::OK.into_response()
			}
			Method::GET => {
				let _guard = enter_inflight(&state.active_gets, &state.peak_gets);

				if !state.delay.is_zero() {
					tokio::time::sleep(state.delay).await;
				}

				let found = state.objects.lock().expect("lock").get(path).cloned();

				match found {
					Some(bytes) => (StatusCode::OK, bytes).into_response(),
					None => StatusCode::NOT_FOUND.into_response(),
				}
			}
			Method::DELETE => {
				let _guard = enter_inflight(&state.active_deletes, &state.peak_deletes);

				if !state.delay.is_zero() {
					tokio::time::sleep(state.delay).await;
				}

				let should_fail =
					state.fail_delete_path.lock().expect("lock").as_deref() == Some(path);

				if should_fail {
					return StatusCode::INTERNAL_SERVER_ERROR.into_response();
				}

				state
					.delete_order
					.lock()
					.expect("lock")
					.push(path.to_owned());
				state.objects.lock().expect("lock").remove(path);
				StatusCode::NO_CONTENT.into_response()
			}
			_ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
		}
	}

	async fn spawn_fake_s3(
		delay: Duration,
	) -> (BackupStore, Arc<FakeS3State>, tokio::task::JoinHandle<()>) {
		let state = Arc::new(FakeS3State {
			delay,
			..Default::default()
		});
		let app = Router::new()
			.fallback(any(fake_s3_handler))
			.with_state(Arc::clone(&state));
		let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
			.await
			.expect("bind");
		let addr = listener.local_addr().expect("addr");
		let task = tokio::spawn(async move {
			leptoskit_axum::axum::serve(listener, app)
				.await
				.expect("serve");
		});
		let client = S3Client::new(
			S3Target {
				bucket: "test-backups".to_owned(),
				endpoint: format!("http://{addr}"),
				region: "auto".to_owned(),
				prefix: Some("prod".to_owned()),
			},
			S3Credentials::new("AKIA-TEST", "test-secret").expect("creds"),
		)
		.expect("s3 client");
		(BackupStore::s3(client), state, task)
	}

	fn seed_s3_backup(
		state: &FakeS3State,
		bucket_prefix: &str,
		env_id: Uuid,
		backup_id: Uuid,
		expires_at: DateTime<Utc>,
	) -> (String, String) {
		let db_name = format!("env_{}", env_id.simple());
		let payload = b"PGDMP-test-payload";
		let meta = BackupMetadata {
			backup_id,
			environment_id: env_id,
			database: db_name.clone(),
			expires_at,
			sha256: hex::encode(sha2::Sha256::digest(payload)),
			bytes: payload.len() as u64,
		};
		let dump_path = format!("{bucket_prefix}/backups/{db_name}/{backup_id}.dump");
		let meta_path = format!("{bucket_prefix}/backups/{db_name}/{backup_id}.meta.json");
		let meta_bytes = serde_json::to_vec(&meta).expect("encode meta");

		let mut objects = state.objects.lock().expect("lock");
		objects.insert(dump_path.clone(), payload.to_vec());
		objects.insert(meta_path.clone(), meta_bytes);
		(dump_path, meta_path)
	}

	#[tokio::test]
	async fn s3_prune_expired_inspects_and_deletes_concurrently() {
		let (store, state, task) = spawn_fake_s3(Duration::from_millis(25)).await;
		let now = Utc::now();
		let bucket_prefix = "test-backups/prod";
		let alpha_env = Uuid::from_u128(10);
		let beta_env = Uuid::from_u128(11);

		let mut expired_pairs = Vec::new();

		for idx in 0..6_u128 {
			let env = if idx.is_multiple_of(2) {
				alpha_env
			} else {
				beta_env
			};
			expired_pairs.push(seed_s3_backup(
				&state,
				bucket_prefix,
				env,
				Uuid::from_u128(1_000 + idx),
				now - ChronoDuration::hours(1),
			));
		}

		let mut active_pairs = Vec::new();

		for idx in 0..3_u128 {
			active_pairs.push(seed_s3_backup(
				&state,
				bucket_prefix,
				alpha_env,
				Uuid::from_u128(2_000 + idx),
				now + ChronoDuration::hours(24),
			));
		}

		let malformed_meta = format!("{bucket_prefix}/backups/corrupt.meta.json");
		let unrelated_note = format!("{bucket_prefix}/backups/readme.txt");
		{
			let mut objects = state.objects.lock().expect("lock");
			objects.insert(malformed_meta.clone(), b"{not-json".to_vec());
			objects.insert(unrelated_note.clone(), b"keep".to_vec());
		}

		let pruned = store.prune_expired(now).await.expect("prune expired");
		assert_eq!(pruned, 6);
		assert!(state.peak_gets.load(Ordering::SeqCst) > 1);
		assert!(state.peak_deletes.load(Ordering::SeqCst) > 1);

		let remaining = state.objects.lock().expect("lock").clone();

		for (dump_path, meta_path) in &expired_pairs {
			assert!(!remaining.contains_key(dump_path));
			assert!(!remaining.contains_key(meta_path));
		}

		for (dump_path, meta_path) in &active_pairs {
			assert!(remaining.contains_key(dump_path));
			assert!(remaining.contains_key(meta_path));
		}

		assert!(remaining.contains_key(&malformed_meta));
		assert!(remaining.contains_key(&unrelated_note));

		// For each expired backup, the dump must be deleted before its sidecar.
		let delete_order = state.delete_order.lock().expect("lock").clone();

		for (dump_path, meta_path) in &expired_pairs {
			let dump_pos = delete_order
				.iter()
				.position(|entry| entry == dump_path)
				.expect("dump deleted");
			let meta_pos = delete_order
				.iter()
				.position(|entry| entry == meta_path)
				.expect("meta deleted");
			assert!(dump_pos < meta_pos);
		}

		// A delete failure propagates an error and leaves that backup's
		// sidecar intact for retry.
		let (failing_dump, failing_meta) = seed_s3_backup(
			&state,
			bucket_prefix,
			alpha_env,
			Uuid::from_u128(3_000),
			now - ChronoDuration::hours(2),
		);
		*state.fail_delete_path.lock().expect("lock") = Some(failing_dump);
		assert!(store.prune_expired(now).await.is_err());
		assert!(
			state
				.objects
				.lock()
				.expect("lock")
				.contains_key(&failing_meta)
		);

		task.abort();
	}

	#[tokio::test]
	async fn s3_delete_for_database_removes_only_target_database_concurrently() {
		let (store, state, task) = spawn_fake_s3(Duration::from_millis(25)).await;
		let now = Utc::now();
		let bucket_prefix = "test-backups/prod";
		let alpha_env = Uuid::from_u128(20);
		let beta_env = Uuid::from_u128(21);
		let alpha_db = format!("env_{}", alpha_env.simple());

		for idx in 0..4_u128 {
			seed_s3_backup(
				&state,
				bucket_prefix,
				alpha_env,
				Uuid::from_u128(4_000 + idx),
				now + ChronoDuration::hours(24),
			);
		}

		let mut beta_pairs = Vec::new();

		for idx in 0..2_u128 {
			beta_pairs.push(seed_s3_backup(
				&state,
				bucket_prefix,
				beta_env,
				Uuid::from_u128(5_000 + idx),
				now + ChronoDuration::hours(24),
			));
		}

		let removed = store
			.delete_for_database(&alpha_db)
			.await
			.expect("delete db");
		assert_eq!(removed, 4);
		assert!(state.peak_deletes.load(Ordering::SeqCst) > 1);

		let remaining = state.objects.lock().expect("lock").clone();
		assert_eq!(remaining.len(), 4);

		for (dump_path, meta_path) in &beta_pairs {
			assert!(remaining.contains_key(dump_path));
			assert!(remaining.contains_key(meta_path));
		}

		task.abort();
	}
}
