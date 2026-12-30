//! <!-- {=gtkSummary|trim|linePrefix:"//! ":true} -->
//!
//! Initialize GTK on the application thread, construct `GtkBackend`, and hand it to
//! `NativeSurface`. `open_window` hosts a committed root and `run_application` drives the
//! loop; GTK objects stay on their creating thread.
//!
//! <!-- {/gtkSummary} -->
//!
//! GTK objects stay on their creating thread. The backend is consequently
//! neither `Send` nor `Sync`; its stateless Pango measurer can cross threads.
//! Every node has a zero-minimum outer frame, so native control minimum sizes
//! never override the application's Yoga geometry.

#[cfg(all(target_os = "linux", not(target_env = "ohos")))]
mod accessibility;
#[cfg(all(target_os = "linux", not(target_env = "ohos")))]
mod backend;
#[cfg(all(target_os = "linux", not(target_env = "ohos")))]
mod color;
#[cfg(all(target_os = "linux", not(target_env = "ohos")))]
mod field;
#[cfg(all(target_os = "linux", not(target_env = "ohos")))]
mod fonts;
#[cfg(all(target_os = "linux", not(target_env = "ohos")))]
mod frame;
#[cfg(all(target_os = "linux", not(target_env = "ohos")))]
mod keys;
#[cfg(all(target_os = "linux", not(target_env = "ohos")))]
mod measure;

#[cfg(all(target_os = "linux", not(target_env = "ohos")))]
mod overlay;
#[cfg(all(target_os = "linux", not(target_env = "ohos")))]
mod pointer;
#[cfg(all(target_os = "linux", not(target_env = "ohos")))]
mod radio;
#[cfg(all(target_os = "linux", not(target_env = "ohos")))]
mod select;
#[cfg(all(target_os = "linux", not(target_env = "ohos")))]
mod text;
#[cfg(all(target_os = "linux", not(target_env = "ohos")))]
mod theme;
#[cfg(all(target_os = "linux", not(target_env = "ohos")))]
mod vector;
pub mod verification;

#[cfg(all(target_os = "linux", not(target_env = "ohos")))]
pub use backend::EventListener;
#[cfg(all(target_os = "linux", not(target_env = "ohos")))]
pub use backend::GtkBackend;
#[cfg(all(target_os = "linux", not(target_env = "ohos")))]
pub use backend::KeyListener;
#[cfg(all(target_os = "linux", not(target_env = "ohos")))]
pub use gtk;
#[cfg(all(target_os = "linux", not(target_env = "ohos")))]
pub use measure::GtkTextMeasurer;

/// The size the person chose for text: "Large Text" and the text scaling
/// factor in GNOME's settings, which other desktops set as a font resolution.
///
/// The backend draws text in pixels, which GTK leaves alone, so an application
/// gives this to `set_text_scale` before the first render, and again when
/// `gtk-xft-dpi` changes.
#[cfg(all(target_os = "linux", not(target_env = "ohos")))]
#[must_use]
pub fn text_scale(settings: &gtk::Settings) -> leptoskit_native::TextScale {
	/// `gtk-xft-dpi` at the standard text size: 96 dots an inch, in 1024ths.
	const STANDARD: f32 = 96.0 * 1024.0;
	let resolution = settings.gtk_xft_dpi();

	// GTK reports -1 when the desktop doesn't say.
	if resolution <= 0 {
		return leptoskit_native::TextScale::default();
	}

	leptoskit_native::TextScale::new(resolution as f32 / STANDARD)
}

/// Runs GTK's event loop while a desktop window is visible.
///
/// Applications embedding GTK in an existing event loop may drive the `GLib`
/// main context themselves instead. Initialize GTK before calling this
/// function.
#[cfg(all(target_os = "linux", not(target_env = "ohos")))]
pub fn run_application() {
	use gtk::prelude::*;
	let context = gtk::glib::MainContext::default();

	while gtk::Window::list_toplevels()
		.iter()
		.any(WidgetExt::is_visible)
	{
		context.iteration(true);
	}
}

/// Says that an application stopped and why, in a dialog of its own, and
/// returns once the person closes it.
///
/// An application calls this after its window closed over an error, which
/// otherwise only reaches the terminal. Without a display there is nobody to
/// tell, and it returns at once.
#[cfg(all(target_os = "linux", not(target_env = "ohos")))]
pub fn show_stopped(application: &str, reason: &str) {
	use gtk::prelude::*;

	if !gtk::is_initialized() {
		return;
	}

	let dialog = gtk::MessageDialog::new(
		None::<&gtk::Window>,
		gtk::DialogFlags::empty(),
		gtk::MessageType::Error,
		gtk::ButtonsType::Close,
		application,
	);
	dialog.set_title(Some(application));
	dialog.set_secondary_text(Some(reason));
	dialog.connect_response(|dialog, _| dialog.destroy());
	dialog.present();
	let context = gtk::glib::MainContext::default();

	while dialog.is_visible() {
		context.iteration(true);
	}
}
