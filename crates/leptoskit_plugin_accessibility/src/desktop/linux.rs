//! Settings over the session bus, and announcements through GTK.
//!
//! GTK is found in the running process rather than linked, because a terminal
//! app uses this plugin too and must start without GTK installed.

// Reason: GTK is called through the functions found in the process.
#![allow(unsafe_code)]

use std::collections::HashMap;
use std::ffi::CStr;
use std::ffi::CString;
use std::ffi::c_char;
use std::ffi::c_int;
use std::ffi::c_uint;
use std::ffi::c_void;
use std::sync::OnceLock;
use std::time::Duration;

use dbus::arg::PropMap;
use dbus::arg::prop_cast;
use dbus::blocking::Connection;
use dbus::blocking::stdintf::org_freedesktop_dbus::Properties;
use leptoskit_bridge::Error;

use crate::Announcement;
use crate::Settings;
use crate::Urgency;

/// Long enough for the portal to start, and short enough that an app without
/// one learns so before anybody notices.
const TIMEOUT: Duration = Duration::from_secs(1);

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const PORTAL_SETTINGS: &str = "org.freedesktop.portal.Settings";

/// The settings every desktop shares.
const APPEARANCE: &str = "org.freedesktop.appearance";
/// GNOME's own settings, which older portals pass on without the shared ones.
const GNOME: &str = "org.gnome.desktop.interface";
const GNOME_ACCESSIBILITY: &str = "org.gnome.desktop.a11y.interface";

/// The portal's settings, by namespace and key.
type Portal = HashMap<String, PropMap>;

pub(super) fn snapshot() -> Settings {
	let Ok(bus) = Connection::new_session() else {
		return Settings::default();
	};
	let screen_reader = bus
		.with_proxy("org.a11y.Bus", "/org/a11y/bus", TIMEOUT)
		.get::<bool>("org.a11y.Status", "ScreenReaderEnabled")
		.ok();
	let portal = bus
		.with_proxy(PORTAL, PORTAL_PATH, TIMEOUT)
		.method_call(
			PORTAL_SETTINGS,
			"ReadAll",
			(vec![APPEARANCE, GNOME, GNOME_ACCESSIBILITY],),
		)
		.map(|(settings,): (Portal,)| settings)
		.unwrap_or_default();

	Settings {
		screen_reader,
		..from_portal(&portal)
	}
}

/// What the portal knows. The shared settings say "no preference" where the
/// desktop has a setting of its own as well, so either one is enough to ask
/// for less motion or more contrast.
fn from_portal(portal: &Portal) -> Settings {
	let asks = |key| portal_value::<u32>(portal, APPEARANCE, key).map(|value| *value == 1);

	let either = |left: Option<bool>, right: Option<bool>| match (left, right) {
		(Some(left), Some(right)) => Some(left || right),
		(one, other) => one.or(other),
	};

	Settings {
		screen_reader: None,
		reduce_motion: either(
			asks("reduced-motion"),
			portal_value::<bool>(portal, GNOME, "enable-animations").map(|enabled| !enabled),
		),
		bold_text: None,
		increase_contrast: either(
			asks("contrast"),
			portal_value::<bool>(portal, GNOME_ACCESSIBILITY, "high-contrast").copied(),
		),
		reduce_transparency: None,
		text_scale: portal_value::<f64>(portal, GNOME, "text-scaling-factor")
			.map(|scale| *scale as f32)
			.filter(|scale| scale.is_finite() && *scale > 0.0),
	}
}

fn portal_value<'a, T: 'static>(portal: &'a Portal, namespace: &str, key: &str) -> Option<&'a T> {
	prop_cast(portal.get(namespace)?, key)
}

/// A `GtkWindow`, and the widget and accessible it also is.
type Window = *mut c_void;

/// `GLib`'s `GList`.
#[repr(C)]
struct List {
	data: *mut c_void,
	next: *mut List,
	previous: *mut List,
}

/// The functions of the GTK this process runs, where it has the one that
/// announces, which came with 4.14.
#[derive(Clone, Copy)]
struct Gtk {
	is_initialized: unsafe extern "C" fn() -> c_int,
	list_toplevels: unsafe extern "C" fn() -> *mut List,
	is_active: unsafe extern "C" fn(Window) -> c_int,
	is_mapped: unsafe extern "C" fn(Window) -> c_int,
	announce: unsafe extern "C" fn(Window, *const c_char, c_int),
	free_list: unsafe extern "C" fn(*mut List),
	idle_add: unsafe extern "C" fn(
		Option<unsafe extern "C" fn(*mut c_void) -> c_int>,
		*mut c_void,
	) -> c_uint,
}

/// `GTK_ACCESSIBLE_ANNOUNCEMENT_PRIORITY_MEDIUM`.
const PRIORITY_MEDIUM: c_int = 1;
/// `GTK_ACCESSIBLE_ANNOUNCEMENT_PRIORITY_HIGH`.
const PRIORITY_HIGH: c_int = 2;

/// An announcement on its way to GTK's thread.
struct Spoken {
	gtk: Gtk,
	text: CString,
	priority: c_int,
}

pub(super) fn announce(announcement: &Announcement) -> Result<(), Error> {
	let gtk = gtk().ok_or(Error::Unavailable)?;

	// SAFETY: GTK answers this from any thread, also before it starts.
	if unsafe { (gtk.is_initialized)() } == 0 {
		return Err(Error::Unavailable);
	}

	let spoken = Box::new(Spoken {
		gtk,
		// Text may hold a NUL, which C reads as its end.
		text: CString::new(announcement.text.replace('\0', " "))
			.map_err(|_| Error::InvalidArgument)?,
		priority: match announcement.urgency {
			Urgency::Polite => PRIORITY_MEDIUM,
			Urgency::Assertive => PRIORITY_HIGH,
		},
	});

	// SAFETY: GLib takes idle work from any thread and runs it once on GTK's
	// own, where `speak` takes the box back.
	unsafe { (gtk.idle_add)(Some(speak), Box::into_raw(spoken).cast()) };

	Ok(())
}

/// Runs on GTK's thread. Speaks through the window in front, or any that is
/// shown: a screen reader follows the window rather than an element, which it
/// may never have visited.
unsafe extern "C" fn speak(spoken: *mut c_void) -> c_int {
	// SAFETY: `announce` passed this box on, and an idle callback that returns
	// zero never runs again.
	let spoken = unsafe { Box::from_raw(spoken.cast::<Spoken>()) };
	let gtk = &spoken.gtk;
	// SAFETY: This is GTK's thread. The list is this function's to free, and
	// its windows live while nothing else runs on the thread.
	unsafe {
		let windows = (gtk.list_toplevels)();
		let mut shown = None;
		let mut next = windows;

		while let Some(item) = next.as_ref() {
			if (gtk.is_mapped)(item.data) != 0 {
				shown = shown.or(Some(item.data));

				if (gtk.is_active)(item.data) != 0 {
					shown = Some(item.data);
					break;
				}
			}

			next = item.next;
		}

		if let Some(window) = shown {
			(gtk.announce)(window, spoken.text.as_ptr(), spoken.priority);
		}

		(gtk.free_list)(windows);
	}

	0
}

fn gtk() -> Option<Gtk> {
	static FOUND: OnceLock<Option<Gtk>> = OnceLock::new();

	*FOUND.get_or_init(|| {
		// SAFETY: Each name is GTK 4's or GLib's own with this signature, and
		// both stay loaded for as long as the process runs.
		unsafe {
			Some(Gtk {
				announce: std::mem::transmute::<
					*mut c_void,
					unsafe extern "C" fn(Window, *const c_char, c_int),
				>(symbol(c"gtk_accessible_announce")?),
				is_initialized: std::mem::transmute::<*mut c_void, unsafe extern "C" fn() -> c_int>(
					symbol(c"gtk_is_initialized")?,
				),
				list_toplevels: std::mem::transmute::<
					*mut c_void,
					unsafe extern "C" fn() -> *mut List,
				>(symbol(c"gtk_window_list_toplevels")?),
				is_active: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(Window) -> c_int>(
					symbol(c"gtk_window_is_active")?,
				),
				is_mapped: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(Window) -> c_int>(
					symbol(c"gtk_widget_get_mapped")?,
				),
				free_list: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*mut List)>(
					symbol(c"g_list_free")?,
				),
				idle_add: std::mem::transmute::<
					*mut c_void,
					unsafe extern "C" fn(
						Option<unsafe extern "C" fn(*mut c_void) -> c_int>,
						*mut c_void,
					) -> c_uint,
				>(symbol(c"g_idle_add")?),
			})
		}
	})
}

fn symbol(name: &CStr) -> Option<*mut c_void> {
	// SAFETY: The name is a C string, and looking one up changes nothing.
	let found = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
	(!found.is_null()).then_some(found)
}

#[cfg(test)]
mod tests {
	use dbus::arg::RefArg;
	use dbus::arg::Variant;

	use super::*;

	fn portal<const N: usize>(values: [(&str, &str, Box<dyn RefArg>); N]) -> Portal {
		let mut portal = Portal::new();

		for (namespace, key, value) in values {
			portal
				.entry(namespace.into())
				.or_default()
				.insert(key.into(), Variant(value));
		}

		portal
	}

	#[test]
	fn a_desktop_that_says_nothing_leaves_every_setting_unknown() {
		assert_eq!(from_portal(&Portal::new()), Settings::default());
		// A value of another type than the portal documents is no answer.
		let odd = portal([(APPEARANCE, "contrast", Box::new("more".to_owned()))]);
		assert_eq!(from_portal(&odd), Settings::default());
	}

	#[test]
	fn shared_settings_and_gnomes_own_both_count() {
		let shared = portal([
			(APPEARANCE, "reduced-motion", Box::new(1_u32)),
			(APPEARANCE, "contrast", Box::new(0_u32)),
		]);
		assert_eq!(from_portal(&shared).reduce_motion, Some(true));
		assert_eq!(from_portal(&shared).increase_contrast, Some(false));

		// An older portal has no shared setting for motion, or answers that
		// nobody chose one.
		let gnome = portal([
			(APPEARANCE, "reduced-motion", Box::new(0_u32)),
			(GNOME, "enable-animations", Box::new(false)),
			(GNOME, "text-scaling-factor", Box::new(1.25_f64)),
			(GNOME_ACCESSIBILITY, "high-contrast", Box::new(true)),
		]);
		let settings = from_portal(&gnome);
		assert_eq!(settings.reduce_motion, Some(true));
		assert_eq!(settings.increase_contrast, Some(true));
		assert_eq!(settings.text_scale, Some(1.25));
	}

	#[test]
	fn a_text_size_that_is_no_size_is_unknown() {
		let zero = portal([(GNOME, "text-scaling-factor", Box::new(0.0_f64))]);
		assert_eq!(from_portal(&zero).text_scale, None);
	}
}
