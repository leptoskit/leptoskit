//! Handing a build's image over to the cloud, for a build whose input says
//! `image_upload`.
//!
//! The build command writes the image as an OCI layout in the build's own
//! directory ([`IMAGE_LAYOUT`]) and holds no credential for anywhere. The
//! worker then asks the control plane where each layer goes, puts the ones
//! the project doesn't have straight into the cloud's object store, and
//! sends the manifest last. Each address is bound to one layer's size and
//! SHA-256, so what the build command left there can only ever be stored as
//! what it is.

use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;

use futures::StreamExt as _;
use futures::TryStreamExt as _;
use leptoskit_cloud::archive::Digest;
use leptoskit_cloud::deployments::UploadTicket;
use leptoskit_cloud::workers::BuildServerOutput;
use leptoskit_cloud::workers::BuiltImage;
use leptoskit_cloud::workers::ImageBlob;
use leptoskit_cloud::workers::ImageUpload;
use leptoskit_cloud::workers::MAX_IMAGE_BLOBS;
use leptoskit_cloud::workers::MAX_IMAGE_MANIFEST_BYTES;
use tokio::io::AsyncReadExt as _;
use uuid::Uuid;

use crate::client::CallError;
use crate::client::Control;
use crate::client::private_transport;
use crate::logs::LogSink;

/// The directory under a build's scratch directory its image is written to.
pub(crate) const IMAGE_LAYOUT: &str = "image";

/// How many layers are sent at once.
const CONCURRENT_UPLOADS: usize = 4;

/// How many times a layer, or a question to the control plane, is tried.
const TRIES: u32 = 4;

/// The longest one layer may take: at 5 MiB a second, the largest there is
/// gets through.
const UPLOAD_TIMEOUT: Duration = Duration::from_mins(15);

/// Why an image wasn't handed over.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ImageError {
	/// The image itself is at fault, or the control plane won't have it:
	/// building it again would end the same way.
	#[error("{0}")]
	Refused(String),
	/// The store or the control plane couldn't be reached, however often it
	/// was tried.
	#[error("{0}")]
	Unavailable(String),
}

impl From<CallError> for ImageError {
	fn from(error: CallError) -> Self {
		if error.is_transient() {
			Self::Unavailable(error.to_string())
		} else {
			Self::Refused(format!("the image was refused: {error}"))
		}
	}
}

/// What a manifest names, as far as handing it over needs.
#[derive(serde::Deserialize)]
struct Manifest {
	config: ImageBlob,
	layers: Vec<ImageBlob>,
}

/// One attempt at a job, as the control plane is told of it.
#[derive(Clone, Copy)]
pub(crate) struct Attempt {
	pub(crate) job: Uuid,
	pub(crate) number: u32,
}

/// Hands every image `output` names over from the layout at `layout`.
///
/// # Errors
///
/// [`ImageError`].
pub(crate) async fn hand_over(
	control: &Control,
	http: &reqwest::Client,
	attempt: Attempt,
	layout: &Path,
	output: &BuildServerOutput,
	log: &LogSink,
) -> Result<(), ImageError> {
	let mut done: Vec<&BuiltImage> = Vec::new();

	for image in output.images() {
		if !done.contains(&image) {
			one(control, http, attempt, layout, image, log).await?;
			done.push(image);
		}
	}

	Ok(())
}

async fn one(
	control: &Control,
	http: &reqwest::Client,
	attempt: Attempt,
	layout: &Path,
	image: &BuiltImage,
	log: &LogSink,
) -> Result<(), ImageError> {
	let text = manifest_text(layout, &image.digest).await?;
	let blobs = pieces(&text)?;
	let places =
		asked(|| control.begin_image_upload(attempt.job, attempt.number, blobs.clone())).await?;

	if places.len() != blobs.len() {
		return Err(ImageError::Unavailable(
			"the control plane answered for other layers than it was asked about".to_owned(),
		));
	}

	let missing: Vec<(ImageBlob, UploadTicket)> = blobs
		.iter()
		.cloned()
		.zip(places)
		.filter_map(|(blob, place)| match place {
			ImageUpload::Stored => None,
			ImageUpload::Upload { ticket } => Some((blob, ticket)),
		})
		.collect();
	log.line(format!(
		"worker: storing the image: {} of its {} layers are new, {}",
		missing.len(),
		blobs.len(),
		mebibytes(missing.iter().map(|(blob, _)| blob.size).sum())
	));
	futures::stream::iter(missing)
		.map(|(blob, ticket)| send(control, http, attempt, layout, blob, ticket))
		.buffer_unordered(CONCURRENT_UPLOADS)
		.try_collect::<Vec<()>>()
		.await?;
	let stored =
		asked(|| control.complete_image_upload(attempt.job, attempt.number, text.clone())).await?;

	if stored != *image {
		return Err(ImageError::Refused(
			"the build named its image something other than what it was stored as".to_owned(),
		));
	}

	log.line(format!("worker: stored the image {}", image.digest));
	Ok(())
}

fn mebibytes(bytes: u64) -> String {
	format!(
		"{}.{} MiB",
		bytes / 1024 / 1024,
		bytes / 1024 % 1024 * 10 / 1024
	)
}

/// Asks the control plane, again after a pause while it doesn't answer.
async fn asked<T, F>(mut ask: impl FnMut() -> F) -> Result<T, CallError>
where
	F: Future<Output = Result<T, CallError>>,
{
	let mut tried = 0;

	loop {
		match ask().await {
			Err(error) if error.is_transient() && tried + 1 < TRIES => {
				tried += 1;
				tokio::time::sleep(pause(tried)).await;
			}
			answered => return answered,
		}
	}
}

fn pause(tried: u32) -> Duration {
	Duration::from_millis(500) * 4_u32.pow(tried.saturating_sub(1).min(3))
}

/// Where the layout at `layout` keeps what has `digest`.
fn blob_path(layout: &Path, digest: &Digest) -> PathBuf {
	layout.join("blobs").join("sha256").join(digest.hex())
}

/// Opens a regular file the build command left, without following a link
/// or waiting on a pipe: it may have put anything there.
async fn open(path: &Path) -> std::io::Result<(tokio::fs::File, u64)> {
	let flags = rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK;
	let file = tokio::fs::OpenOptions::new()
		.read(true)
		.custom_flags(flags.bits().cast_signed())
		.open(path)
		.await?;
	let metadata = file.metadata().await?;

	if !metadata.is_file() {
		return Err(std::io::ErrorKind::InvalidInput.into());
	}

	Ok((file, metadata.len()))
}

async fn manifest_text(layout: &Path, digest: &Digest) -> Result<String, ImageError> {
	let refused = |why: &str| {
		ImageError::Refused(format!(
			"the build command didn't leave its image where it was told to: {why}"
		))
	};
	// A digest from the build command's own output: checked for its shape
	// before it names a file.
	let digest =
		Digest::parse(digest.as_str()).map_err(|_| refused("its digest isn't a SHA-256"))?;
	let (file, size) = open(&blob_path(layout, &digest))
		.await
		.map_err(|_| refused(&format!("the layout has no manifest {digest}")))?;

	if size > MAX_IMAGE_MANIFEST_BYTES as u64 {
		return Err(refused("its manifest is too long"));
	}

	let mut text = String::new();
	file.take(MAX_IMAGE_MANIFEST_BYTES as u64)
		.read_to_string(&mut text)
		.await
		.map_err(|_| refused("its manifest can't be read"))?;

	if Digest::of(text.as_bytes()) != digest {
		return Err(refused("its manifest isn't what its digest says"));
	}

	Ok(text)
}

/// Every piece the manifest `text` names, once each.
fn pieces(text: &str) -> Result<Vec<ImageBlob>, ImageError> {
	let manifest: Manifest = serde_json::from_str(text).map_err(|_| {
		ImageError::Refused(
			"the build command made an index of several images; build for one platform, with no \
			 attestations beside the image"
				.to_owned(),
		)
	})?;
	let mut blobs: Vec<ImageBlob> = Vec::new();

	for blob in std::iter::once(manifest.config).chain(manifest.layers) {
		if Digest::parse(blob.digest.as_str()).is_err() {
			return Err(ImageError::Refused(
				"the image names a layer by something other than its SHA-256".to_owned(),
			));
		}

		if !blobs.iter().any(|known| known.digest == blob.digest) {
			blobs.push(blob);
		}
	}

	if blobs.len() > MAX_IMAGE_BLOBS {
		return Err(ImageError::Refused(format!(
			"the image has {} layers, and may have at most {MAX_IMAGE_BLOBS}",
			blobs.len()
		)));
	}

	Ok(blobs)
}

/// Sends one layer to `ticket`'s address, and to a new one each time that
/// fails.
async fn send(
	control: &Control,
	http: &reqwest::Client,
	attempt: Attempt,
	layout: &Path,
	blob: ImageBlob,
	mut ticket: UploadTicket,
) -> Result<(), ImageError> {
	let mut tried = 0;

	loop {
		let failed = match put(http, layout, &blob, &ticket).await {
			Ok(()) => return Ok(()),
			Err(error @ ImageError::Refused(_)) => return Err(error),
			Err(error) => error,
		};
		tried += 1;

		if tried >= TRIES {
			return Err(failed);
		}

		tokio::time::sleep(pause(tried)).await;
		let again =
			asked(|| control.begin_image_upload(attempt.job, attempt.number, vec![blob.clone()]))
				.await?;

		match again.into_iter().next() {
			Some(ImageUpload::Upload { ticket: new }) => ticket = new,
			// Another build of the project's stored it meanwhile.
			Some(ImageUpload::Stored) => return Ok(()),
			None => return Err(failed),
		}
	}
}

async fn put(
	http: &reqwest::Client,
	layout: &Path,
	blob: &ImageBlob,
	ticket: &UploadTicket,
) -> Result<(), ImageError> {
	let url = url::Url::parse(&ticket.url)
		.ok()
		.filter(private_transport)
		.ok_or_else(|| {
			ImageError::Refused("the store's address for a layer isn't `https`".to_owned())
		})?;
	let (file, size) = open(&blob_path(layout, &blob.digest)).await.map_err(|_| {
		ImageError::Refused(format!(
			"the build command didn't leave the layer {} in its image",
			blob.digest
		))
	})?;

	if size != blob.size {
		return Err(ImageError::Refused(format!(
			"the layer {} has {size} bytes, and the image says {}",
			blob.digest, blob.size
		)));
	}

	let mut request = http.put(url).timeout(UPLOAD_TIMEOUT);

	for (name, value) in &ticket.headers {
		request = request.header(name, value);
	}

	// Neither error is printed: it could name the address, which is the
	// credential.
	let answer = request
		.body(reqwest::Body::from(file))
		.send()
		.await
		.map_err(|_| {
			ImageError::Unavailable(format!("the store didn't take the layer {}", blob.digest))
		})?;

	if answer.status().is_success() {
		Ok(())
	} else {
		Err(ImageError::Unavailable(format!(
			"the store answered {} for the layer {}",
			answer.status().as_u16(),
			blob.digest
		)))
	}
}
