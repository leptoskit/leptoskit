//! Validate the embedded `CodePush` configuration in signed Android archives.

use std::io::Read as _;

use anyhow::Context as _;
use anyhow::Result;
use anyhow::ensure;
use rawzip::CompressionMethod;
use serde::Deserialize;

#[derive(Clone, Copy)]
pub(super) enum AndroidArtifact {
	Aab,
	Apk,
}

impl AndroidArtifact {
	// Iterate the directory so a second entry cannot shadow the one the host reads.
	pub(super) fn verify_runtime(self, bytes: &[u8]) -> Result<()> {
		let (expected, kind) = match self {
			Self::Aab => ("base/assets/codepush.json", "AAB"),
			Self::Apk => ("assets/codepush.json", "APK"),
		};

		#[derive(Deserialize)]
		struct Runtime {
			enabled: bool,
		}

		let archive = rawzip::ZipArchive::from_slice(bytes)?;
		let mut entries = archive.entries();
		let mut runtime = None;
		let mut count = 0;

		while let Some(entry) = entries.next_entry()? {
			count += 1;
			let local = archive.get_entry(entry.wayfinder())?;
			let header = local.local_header();

			let path = std::str::from_utf8(entry.file_path().as_bytes())?;
			ensure!(
				header.file_path().as_bytes() == path.as_bytes()
					&& !entry.mode().is_symlink()
					&& !path.contains(['\\', '\0', ':'])
					&& !path
						.strip_suffix('/')
						.unwrap_or(path)
						.split('/')
						.any(|s| matches!(s, "" | "." | "..")),
				"unsafe or inconsistent {kind} path"
			);

			if !path
				.trim_end_matches('/')
				.rsplit('/')
				.next()
				.is_some_and(|s| s.eq_ignore_ascii_case("codepush.json"))
			{
				continue;
			}
			ensure!(
				path == expected && runtime.is_none(),
				"duplicate or misplaced codepush.json"
			);
			ensure!(
				!entry.flags().is_encrypted()
					&& header.flags() == entry.flags()
					&& header.compression_method() == entry.compression_method(),
				"invalid CodePush entry headers"
			);

			let reader: Box<dyn std::io::Read> = match entry.compression_method() {
				CompressionMethod::STORE => Box::new(local.data()),
				CompressionMethod::DEFLATE => {
					Box::new(flate2::bufread::DeflateDecoder::new(local.data()))
				}
				_ => anyhow::bail!("unsupported CodePush entry compression"),
			};

			// Bound the actual decompressed bytes even if the header understates the size.
			const LIMIT: u64 = 1024 * 1024;
			let mut json = Vec::new();
			let size = local
				.verifying_reader(reader)
				.take(LIMIT + 1)
				.read_to_end(&mut json)?;
			ensure!(size as u64 <= LIMIT, "oversized CodePush settings");
			// A derived struct also accepts a JSON sequence. Require an object
			// and let serde reject a missing, duplicate or non-boolean field.
			ensure!(
				json.trim_ascii_start().starts_with(b"{"),
				"expected a CodePush object"
			);
			runtime = Some(serde_json::from_slice::<Runtime>(&json)?);
		}

		ensure!(
			count == archive.entries_hint(),
			"incomplete {kind} directory"
		);
		ensure!(
			!runtime.context("missing CodePush settings")?.enabled,
			"the signed {kind} must disable CodePush"
		);
		Ok(())
	}
}
