//! The app's declared `[theme]` design tokens, installed by the host before
//! its first guest render.
//!
//! Native builds write `theme.json` beside `fonts.json` and `codepush.json`.
//! The Swift and Kotlin hosts hand its bytes to [`lk_theme_install`], which
//! populates [`leptoskit_native::Theme`] process-wide so `var(--name)` and
//! named theme color utilities resolve identically across the UI and guest
//! threads.

use leptoskit_bridge::Error;
use leptoskit_log::target;
use leptoskit_native::Theme;

/// Installs the app's `[theme]` tokens process-wide from `len` bytes of the
/// build's `theme.json`.
///
/// Returns 0, or a negative [`Error`] (`InvalidArgument`) when the pointer is
/// null with a non-zero length or the manifest does not parse.
///
/// # Safety
/// `manifest` points at `len` readable bytes for this call only; it may be
/// null when `len == 0`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_theme_install(manifest: *const u8, len: usize) -> i32 {
	leptoskit_log::install();
	// SAFETY: The caller lends `manifest[..len]` for this call.
	let manifest = unsafe { bytes(manifest, len) };

	match install(manifest) {
		Ok(()) => 0,
		Err(reason) => {
			log::error!(target: target::BRIDGE, "the app's theme was not installed: {reason}");
			-(Error::InvalidArgument as i32)
		}
	}
}

fn install(manifest: Option<&[u8]>) -> Result<(), String> {
	let manifest = manifest.ok_or("the theme manifest is missing")?;
	if manifest.is_empty() {
		return Ok(());
	}
	Theme::install_global_json(manifest)
}

/// # Safety
/// A nonnull `data` points at `len` readable bytes for the returned lifetime.
unsafe fn bytes<'a>(data: *const u8, len: usize) -> Option<&'a [u8]> {
	if len == 0 {
		return Some(&[]);
	}

	// SAFETY: See above.
	(!data.is_null()).then(|| unsafe { std::slice::from_raw_parts(data, len) })
}

#[cfg(test)]
mod tests {
	use leptoskit_native::Color;
	use leptoskit_native::Theme;
	use leptoskit_native::ThemeLength;

	use super::lk_theme_install;

	#[test]
	fn installs_theme_manifest_across_threads_and_rejects_bad_input() {
		let json = br##"{"colors":{"mc-page":"#E8EEF4","mc-glow":"rgba(13, 148, 136, 0.35)"},"lengths":{"mc-radius":"16px"},"allow_classes":["mc-*"],"allow_unknown_classes":false}"##;
		// SAFETY: `json` is a valid byte slice for the duration of the call.
		let status = unsafe { lk_theme_install(json.as_ptr(), json.len()) };
		assert_eq!(status, 0);

		let observed = std::thread::spawn(|| {
			(
				Theme::color("mc-page"),
				Theme::color("--mc-glow"),
				Theme::length("mc-radius"),
				Theme::is_allowed_class("mc-badge"),
			)
		})
		.join()
		.unwrap();
		assert_eq!(observed.0, Some(Color::rgba(0xe8, 0xee, 0xf4, 255)));
		assert_eq!(observed.1, Some(Color::rgba(13, 148, 136, 89)));
		assert_eq!(observed.2, Some(ThemeLength::Px(16.0)));
		assert!(observed.3);

		// Null with non-zero length and malformed JSON both fail cleanly.
		// SAFETY: testing null pointer validation.
		assert!(unsafe { lk_theme_install(std::ptr::null(), 4) } < 0);
		let bad = b"not-json";
		// SAFETY: `bad` is a valid byte slice for the call.
		assert!(unsafe { lk_theme_install(bad.as_ptr(), bad.len()) } < 0);

		Theme::clear_global();
	}
}
