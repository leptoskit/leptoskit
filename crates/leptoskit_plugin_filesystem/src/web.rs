//! Origin-private storage. Requires a secure context and OPFS support.
//!
//! Each call opens only handles beneath the origin's `leptoskit` directory
//! ([`StorageRoot::Data`]) or its sibling `leptoskit-cache` directory
//! ([`StorageRoot::Cache`]). Writes use a browser writable-file transaction and
//! commit on `close`. Rename requires the browser's `FileSystemHandle.move`
//! implementation.
use js_sys::Array;
use js_sys::Function;
use js_sys::Promise;
use js_sys::Reflect;
use js_sys::Uint8Array;
use wasm_bindgen::JsCast;
use wasm_bindgen::JsValue;
use wasm_bindgen_futures::JsFuture;

use super::*;

const DATA_DIR: &str = "leptoskit";
const CACHE_DIR: &str = "leptoskit-cache";

const fn root_dir_name(root: StorageRoot) -> &'static str {
	match root {
		StorageRoot::Data => DATA_DIR,
		StorageRoot::Cache => CACHE_DIR,
	}
}

// Consumes the platform error at the intentionally small bridge error boundary.
#[allow(clippy::needless_pass_by_value)]
fn failure(error: JsValue) -> Error {
	match error
		.dyn_ref::<web_sys::DomException>()
		.map(web_sys::DomException::name)
		.as_deref()
	{
		Some("NotAllowedError" | "SecurityError") => Error::PermissionDenied,
		Some("NotSupportedError") => Error::Unavailable,
		Some("QuotaExceededError") => Error::TooLarge,
		Some("TypeMismatchError" | "InvalidModificationError") => Error::InvalidArgument,
		_ => Error::Native,
	}
}

fn get(object: &JsValue, key: &str) -> Result<JsValue, Error> {
	Reflect::get(object, &key.into()).map_err(failure)
}

async fn call(object: &JsValue, name: &str, args: &[JsValue]) -> Result<JsValue, JsValue> {
	let method = Reflect::get(object, &name.into())?;
	let function = method.dyn_into::<Function>().map_err(|_| {
		web_sys::DomException::new_with_message_and_name(
			"OPFS method unavailable",
			"NotSupportedError",
		)
		.map_or(JsValue::UNDEFINED, Into::into)
	})?;
	let arguments = Array::new();

	for arg in args {
		arguments.push(arg);
	}

	let promise = function.apply(object, &arguments)?.dyn_into::<Promise>()?;
	JsFuture::from(promise).await
}

fn options(create: bool) -> Result<JsValue, Error> {
	let options = js_sys::Object::new();
	Reflect::set(&options, &"create".into(), &create.into()).map_err(failure)?;
	Ok(options.into())
}

async fn root_dir(storage_root: StorageRoot) -> Result<JsValue, Error> {
	let window = web_sys::window().ok_or(Error::Unavailable)?;

	if !window.is_secure_context() {
		return Err(Error::PermissionDenied);
	}

	let storage = get(window.navigator().as_ref(), "storage")?;

	if storage.is_undefined() {
		return Err(Error::Unavailable);
	}

	let origin_root = call(&storage, "getDirectory", &[]).await.map_err(failure)?;
	call(
		&origin_root,
		"getDirectoryHandle",
		&[root_dir_name(storage_root).into(), options(true)?],
	)
	.await
	.map_err(failure)
}

async fn directory(storage_root: StorageRoot, path: &str, create: bool) -> Result<JsValue, Error> {
	validate_path(path, true)?;
	let mut handle = root_dir(storage_root).await?;

	if !path.is_empty() {
		for name in path.split('/') {
			handle = call(
				&handle,
				"getDirectoryHandle",
				&[name.into(), options(create)?],
			)
			.await
			.map_err(failure)?;
		}
	}

	Ok(handle)
}

async fn parent(storage_root: StorageRoot, path: &str) -> Result<(JsValue, &str), Error> {
	validate_path(path, false)?;
	let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
	Ok((directory(storage_root, parent, false).await?, name))
}

async fn file(storage_root: StorageRoot, path: &str, create: bool) -> Result<JsValue, Error> {
	let (parent, name) = parent(storage_root, path).await?;
	call(&parent, "getFileHandle", &[name.into(), options(create)?])
		.await
		.map_err(failure)
}

fn byte_length(value: &JsValue) -> Result<u64, Error> {
	let value = get(value, "size")?.as_f64().ok_or(Error::Native)?;

	if !(0.0..=js_sys::Number::MAX_SAFE_INTEGER).contains(&value) || value.fract() != 0.0 {
		return Err(Error::Native);
	}

	// Validated nonnegative safe integer, representable by u64.
	#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
	Ok(value as u64)
}

/// Reads at most [`MAX_FILE_BYTES`] bytes from an origin-private regular file
/// in [`StorageRoot::Data`].
pub async fn read(path: &str) -> Result<Bytes, Error> {
	read_in(StorageRoot::Data, path).await
}

/// Reads at most [`MAX_FILE_BYTES`] bytes from an origin-private regular file
/// in `root`.
pub async fn read_in(root: StorageRoot, path: &str) -> Result<Bytes, Error> {
	let snapshot = call(&file(root, path, false).await?, "getFile", &[])
		.await
		.map_err(failure)?;

	if byte_length(&snapshot)? > MAX_FILE_BYTES as u64 {
		return Err(Error::TooLarge);
	}

	let buffer = call(&snapshot, "arrayBuffer", &[]).await.map_err(failure)?;
	let bytes = Uint8Array::new(&buffer);

	if bytes.length() as usize > MAX_FILE_BYTES {
		return Err(Error::TooLarge);
	}

	Ok(bytes.to_vec().into())
}

/// Commits a file replacement in [`StorageRoot::Data`] through an OPFS writable
/// transaction. The browser may reject quota exhaustion or concurrent writer
/// contention.
pub async fn write(path: &str, bytes: &[u8]) -> Result<(), Error> {
	write_in(StorageRoot::Data, path, bytes).await
}

/// Commits a file replacement in `root` through an OPFS writable transaction.
/// The browser may reject quota exhaustion or concurrent writer contention.
pub async fn write_in(root: StorageRoot, path: &str, bytes: &[u8]) -> Result<(), Error> {
	validate_path(path, false)?;

	if bytes.len() > MAX_FILE_BYTES {
		return Err(Error::TooLarge);
	}

	let stream = call(&file(root, path, true).await?, "createWritable", &[])
		.await
		.map_err(failure)?;
	let result = call(&stream, "write", &[Uint8Array::from(bytes).into()]).await;

	if let Err(error) = result {
		// Abort releases the browser transaction. Preserve the original write
		// error.
		let _ = call(&stream, "abort", &[]).await;

		return Err(failure(error));
	}

	call(&stream, "close", &[]).await.map_err(failure)?;
	Ok(())
}

/// Lists sorted immediate names in [`StorageRoot::Data`], failing rather than
/// truncating large results.
pub async fn list(path: &str) -> Result<Vec<String>, Error> {
	list_in(StorageRoot::Data, path).await
}

/// Lists sorted immediate names in `root`, failing rather than truncating large
/// results.
pub async fn list_in(root: StorageRoot, path: &str) -> Result<Vec<String>, Error> {
	let dir = directory(root, path, false).await?;
	let method = get(&dir, "keys")?
		.dyn_into::<Function>()
		.map_err(|_| Error::Unavailable)?;
	let iterator = method.call0(&dir).map_err(failure)?;
	let mut names = Vec::new();
	let mut size = 4;

	loop {
		let next = call(&iterator, "next", &[]).await.map_err(failure)?;

		if get(&next, "done")?.as_bool() == Some(true) {
			break;
		}

		let name = get(&next, "value")?.as_string().ok_or(Error::Native)?;
		validate_path(&name, false)?;

		if name.contains('/') {
			return Err(Error::Native);
		}

		size += name.len() + 4;

		if names.len() >= MAX_ENTRIES || size > MAX_LIST_BYTES {
			return Err(Error::TooLarge);
		}

		names.push(name);
	}

	names.sort_unstable();
	Ok(names)
}

/// Creates directories recursively in [`StorageRoot::Data`]. Existing
/// directories succeed.
pub async fn mkdir(path: &str) -> Result<(), Error> {
	mkdir_in(StorageRoot::Data, path).await
}

/// Creates directories recursively in `root`. Existing directories succeed.
pub async fn mkdir_in(root: StorageRoot, path: &str) -> Result<(), Error> {
	validate_path(path, false)?;
	directory(root, path, true).await?;
	Ok(())
}

/// Removes a file or empty directory in [`StorageRoot::Data`], never
/// recursively.
pub async fn remove(path: &str) -> Result<(), Error> {
	remove_in(StorageRoot::Data, path).await
}

/// Removes a file or empty directory in `root`, never recursively.
pub async fn remove_in(root: StorageRoot, path: &str) -> Result<(), Error> {
	let (parent, name) = parent(root, path).await?;
	call(&parent, "removeEntry", &[name.into()])
		.await
		.map_err(failure)?;
	Ok(())
}

/// Queries regular-file length or directory type in [`StorageRoot::Data`].
pub async fn stat(path: &str) -> Result<Metadata, Error> {
	stat_in(StorageRoot::Data, path).await
}

/// Queries regular-file length or directory type in `root`.
pub async fn stat_in(root: StorageRoot, path: &str) -> Result<Metadata, Error> {
	validate_path(path, true)?;

	if path.is_empty() {
		root_dir(root).await?;
		return Ok(Metadata {
			kind: Kind::Directory,
			len: 0,
		});
	}

	let (parent, name) = parent(root, path).await?;

	match call(&parent, "getFileHandle", &[name.into()]).await {
		Ok(handle) => {
			let file = call(&handle, "getFile", &[]).await.map_err(failure)?;
			Ok(Metadata {
				kind: Kind::File,
				len: byte_length(&file)?,
			})
		}
		Err(error)
			if error
				.dyn_ref::<web_sys::DomException>()
				.is_some_and(|error| error.name() == "TypeMismatchError") =>
		{
			call(&parent, "getDirectoryHandle", &[name.into()])
				.await
				.map_err(failure)?;
			Ok(Metadata {
				kind: Kind::Directory,
				len: 0,
			})
		}
		Err(error) => Err(failure(error)),
	}
}

/// Moves a regular file within [`StorageRoot::Data`] when
/// `FileSystemFileHandle.move` is available. Directory moves and browsers
/// lacking this method return [`Error::Unavailable`]; no non-atomic copy/delete
/// fallback is performed.
pub async fn rename(source: &str, destination: &str) -> Result<(), Error> {
	rename_in(StorageRoot::Data, source, destination).await
}

/// Moves a regular file within `root` when `FileSystemFileHandle.move` is
/// available. Directory moves and browsers lacking this method return
/// [`Error::Unavailable`]; no non-atomic copy/delete fallback is performed.
pub async fn rename_in(root: StorageRoot, source: &str, destination: &str) -> Result<(), Error> {
	validate_path(source, false)?;
	validate_path(destination, false)?;

	if stat_in(root, source).await?.kind != Kind::File {
		return Err(Error::Unavailable);
	}

	let file = file(root, source, false).await?;
	let (parent, name) = parent(root, destination).await?;
	call(&file, "move", &[parent, name.into()])
		.await
		.map_err(failure)?;
	Ok(())
}
