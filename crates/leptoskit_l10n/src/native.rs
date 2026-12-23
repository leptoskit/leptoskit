//! The locales a device's user prefers.

use crate::Locale;

/// The locales the device's user prefers, best first, from the `localization`
/// runtime plugin.
///
/// The device is only asked in a native app: with the `native` feature, in its
/// wasm guest. The app needs `"localization"` in `native.plugins`, and the
/// plugin's crate in each host's `Cargo.toml`. Everywhere else, and in a host
/// that does not register the plugin, the list is empty, so shared code can
/// pass it to [`L10n::set_preferred_locales`](crate::L10n::set_preferred_locales)
/// on every platform and let the template locale stand in.
///
/// Ask again when the app comes back to the front to follow a language the
/// user has changed since.
#[cfg_attr(
	not(all(feature = "native", target_arch = "wasm32")),
	allow(clippy::unused_async)
)]
pub async fn native_locales() -> Vec<Locale> {
	#[cfg(all(feature = "native", target_arch = "wasm32"))]
	{
		let Ok(plugin) = leptoskit_plugin_localization::guest::Localization::new() else {
			return Vec::new();
		};
		let Ok(snapshot) = plugin.snapshot().await else {
			return Vec::new();
		};
		snapshot
			.locales
			.iter()
			.filter_map(|locale| Locale::new(&locale.tag).ok())
			.collect()
	}
	#[cfg(not(all(feature = "native", target_arch = "wasm32")))]
	{
		Vec::new()
	}
}

#[cfg(all(test, not(all(feature = "native", target_arch = "wasm32"))))]
mod tests {
	use std::pin::pin;
	use std::task::Context;
	use std::task::Poll;
	use std::task::Waker;

	#[test]
	fn there_is_no_device_here() {
		let asked = pin!(super::native_locales());
		let answer = asked.poll(&mut Context::from_waker(Waker::noop()));
		assert_eq!(answer, Poll::Ready(Vec::new()));
	}
}
