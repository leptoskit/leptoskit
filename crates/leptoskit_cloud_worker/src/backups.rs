//! Managed Postgres backup storage (local directory and S3/R2 bucket) with
//! atomic writes, sidecar ownership metadata, integrity verification, and
//! expiry cleanup.

use std::path::Path;
use std::path::PathBuf;

use chrono::DateTime;
use chrono::Utc;
use leptoskit_cloud::workers::MAX_BACKUP_LOCATION;
use sha2::Digest as _;
use tokio::io::AsyncReadExt as _;
use tokio::io::AsyncWriteExt as _;
use uuid::Uuid;

use crate::s3::S3Client;

/// Maximum size of a backup `.meta.json` sidecar file.
const MAX_META_BYTES: u64 = 64 * 1024;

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
	let mut removed = 0_usize;

	for key in keys {
		let Some(stem) = key.strip_suffix(".meta.json") else {
			continue;
		};
		let Ok(raw) = client.get_object(&key, Some(MAX_META_BYTES)).await else {
			continue;
		};

		let Ok(meta) = serde_json::from_slice::<BackupMetadata>(&raw) else {
			continue;
		};

		if meta.expires_at <= now {
			let dump_key = format!("{stem}.dump");
			client.delete_object(&dump_key).await?;
			client.delete_object(&key).await?;
			removed += 1;
		}
	}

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
	let mut removed = 0_usize;

	for key in keys {
		if is_dump_extension(&key) {
			removed += 1;
		}

		client.delete_object(&key).await?;
	}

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
	use chrono::Duration as ChronoDuration;

	use super::*;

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
}
