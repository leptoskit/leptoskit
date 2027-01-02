//! Device control: one JSON document that drives any attached target.
//!
//! A [`Document`] names a [`Target`] — an iOS simulator or device, an Android
//! device or emulator, a native app on the desktop, or a website — and lists
//! ordered [`Step`]s. Driver steps run through a W3C session (Appium for
//! native, a spawned browser driver for the web); device steps shell out to
//! `simctl`, `devicectl`, and `adb` directly, so screenshots and app
//! management work with no driver running at all. Execution stops on the
//! first failure and reports every step in an [`Outcome`].
//!
//! The same document reaches the executor from the `leptoskit device` CLI
//! commands, from JSON piped to the CLI, and from the `leptoskit mcp`
//! server's tools, so agents compose journeys once and run them anywhere.

mod adjust;
mod android;
pub mod apksim;
mod appium;
mod apple;
mod apps;
mod clipboard;
mod device;
mod devtools;
mod document;
mod drag;
mod gestures;
pub mod inventory;
mod keys;
mod locator;
mod mac;
mod mouse;
mod record;
mod refs;
pub mod remote;
mod save_panel;
mod scroll;
pub mod snapshot;
mod tools;
mod wda;
mod web;

use std::collections::BTreeMap;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

pub use device::device_hub_url;
pub use device::headless_emulator_args;
pub use document::target_from_json;
pub use drag::DragEnd;
pub use drag::DragPlace;
pub use drag::DragSpot;
pub use drag::Side;
pub use gestures::Injector;
pub use gestures::Suite;
pub use gestures::SuiteRequest;
pub use gestures::arena_fed;
pub use gestures::default_injector;
pub use gestures::suite;
pub use scroll::Direction;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;
pub use web::Browser;

use crate::native::Application;
use crate::native::Locator as NativeLocator;
use crate::native::NativeTester;
use crate::native::Options as NativeOptions;
use crate::native::Platform;

/// The document schema's major version.
pub const SCHEMA_VERSION: u8 = 1;

/// The default Appium endpoint when none is configured.
pub const DEFAULT_APPIUM_ENDPOINT: &str = "http://127.0.0.1:4723";

/// The environment variable overriding the Appium endpoint.
pub const APPIUM_ENDPOINT_VARIABLE: &str = "LEPTOSKIT_APPIUM_ENDPOINT";

/// How often one [`Step::PressKey`] presses its key at most.
pub const MAX_PRESSES: u32 = 200;

/// Maximum duration accepted by [`Step::Wait`].
pub const MAX_WAIT_MILLISECONDS: u64 = 60_000;

/// Length of a device recording when no duration is given.
pub const DEFAULT_RECORD_SECONDS: u64 = 10;

/// Android's screen recorder limits a single clip to three minutes.
pub const MAX_RECORD_SECONDS: u64 = 180;

/// Device control failure.
#[derive(Debug, thiserror::Error)]
pub enum Error {
	/// Invalid target or step selection.
	#[error("device control configuration: {0}")]
	Configuration(String),
	/// Local files could not be read or written.
	#[error(transparent)]
	Io(#[from] std::io::Error),
	/// Malformed JSON.
	#[error(transparent)]
	Json(#[from] serde_json::Error),
	/// The driver rejected the operation.
	#[error("driver {code}: {message}")]
	Driver { code: String, message: String },
	/// Driver returned a structurally invalid response.
	#[error("driver response: {0}")]
	Response(String),
	/// A visible state failed to appear within its deadline.
	#[error("timed out: {0}")]
	Timeout(String),
	/// More than one control matched; no action was taken.
	#[error(
		"{selector} matched {count} visible elements; take a snapshot and use the ref of the one \
		 you mean"
	)]
	Ambiguous { selector: String, count: usize },
	/// An observable assertion failed.
	#[error("assertion: {0}")]
	Assertion(String),
	/// A platform tool (`simctl`, `adb`, …) failed.
	#[error("{name} {detail}")]
	Tool { name: String, detail: String },
	/// A driver session failed with retained evidence.
	#[error("session failed; evidence in {directory}: {message}")]
	Evidence { directory: PathBuf, message: String },
}

impl From<crate::webdriver::Error> for Error {
	fn from(error: crate::webdriver::Error) -> Self {
		match error {
			crate::webdriver::Error::Evidence { directory, source } => Self::Evidence {
				directory,
				message: source.to_string(),
			},
			crate::webdriver::Error::Configuration(message) => Self::Configuration(message),
			crate::webdriver::Error::Transport(source) if source.is_timeout() => Self::Timeout(
				"the app didn't answer the driver, so it is busy or hangs; try again in a moment"
					.to_owned(),
			),
			crate::webdriver::Error::Transport(source) => Self::Driver {
				code: "transport".to_owned(),
				message: source.to_string(),
			},
			crate::webdriver::Error::Io(source) => Self::Io(source),
			crate::webdriver::Error::Json(source) => Self::Json(source),
			crate::webdriver::Error::Driver { code, message } => Self::Driver { code, message },
			crate::webdriver::Error::Response(message) => Self::Response(message),
			crate::webdriver::Error::Timeout(message) => Self::Timeout(message),
			crate::webdriver::Error::Ambiguous { selector, count } => {
				Self::Ambiguous { selector, count }
			}
			crate::webdriver::Error::Assertion(message) => Self::Assertion(message),
			crate::webdriver::Error::Capture(source) => Self::Response(source.to_string()),
			crate::webdriver::Error::Combined { primary, secondary } => Self::Driver {
				code: "combined".to_owned(),
				message: format!("{primary}; additionally: {secondary}"),
			},
		}
	}
}

/// What a document drives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum TargetKind {
	/// An Apple simulator, selected by UDID.
	IosSimulator,
	/// A physically connected iPhone or iPad, selected by UDID.
	IosDevice,
	/// An Android device or emulator, selected by adb serial.
	Android,
	/// A native app on this Mac, through an Appium Mac2 driver.
	Macos,
	/// A native app on this Windows desktop, through an Appium driver.
	Windows,
	/// A native app on this Linux desktop, through an Appium driver.
	Linux,
	/// A website in a real browser.
	Web,
}

impl TargetKind {
	/// Whether the kind names a device `simctl` or `adb` can reach directly.
	fn is_mobile(self) -> bool {
		matches!(self, Self::IosSimulator | Self::IosDevice | Self::Android)
	}

	/// Whether the kind is a computer, which shows several apps at once.
	fn is_desktop(self) -> bool {
		matches!(self, Self::Macos | Self::Windows | Self::Linux)
	}

	/// Snake-case wire name for this target kind.
	#[must_use]
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::IosSimulator => "ios_simulator",
			Self::IosDevice => "ios_device",
			Self::Android => "android",
			Self::Macos => "macos",
			Self::Windows => "windows",
			Self::Linux => "linux",
			Self::Web => "web",
		}
	}
}

/// System color appearance mode for [`Step::SetAppearance`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum Appearance {
	/// Light mode.
	Light,
	/// Dark mode.
	Dark,
}

/// Which way up a phone or tablet is held, for [`Step::Rotate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum Orientation {
	/// Upright.
	Portrait,
	/// On its side.
	Landscape,
}

/// Session setup for one target.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Target {
	/// What to drive.
	pub kind: TargetKind,
	/// The simulator UDID, device UDID, or adb serial. Required for the
	/// mobile kinds; the desktop and web kinds have none.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub device: Option<String>,
	/// Configured remote machine name; omit to run against local devices.
	/// Must match a remote registered in `$XDG_CONFIG_HOME/leptoskit/devices.toml`
	/// (never a URL).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub remote: Option<String>,
	/// The native app to launch or attach to: a path, an installed identity,
	/// or the whole desktop on Windows and Linux. Required once any driver
	/// step runs; device-only documents can omit it.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub application: Option<Application>,
	/// The page a web target opens.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub url: Option<String>,
	/// The browser a web target uses; Chrome when unset.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub browser: Option<Browser>,
	/// A W3C endpoint to use instead of the default: the Appium server for
	/// native kinds, or a remote browser driver for the web, which is then
	/// not spawned locally.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub endpoint: Option<String>,
	/// Extra namespaced driver capabilities.
	#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
	pub capabilities: BTreeMap<String, Value>,
	/// Start browsers, Android emulators and iOS simulators without opening a
	/// window. Set to false to show the window on the host that starts them.
	#[serde(default = "default_true")]
	pub headless: bool,
	/// Deadline for session creation, including driver and app start.
	#[serde(default = "default_startup")]
	pub startup_seconds: u64,
	/// Deadline for a single driver command.
	#[serde(default = "default_command")]
	pub command_seconds: u64,
	/// Deadline for observable UI conditions.
	#[serde(default = "default_wait")]
	pub wait_seconds: u64,
	/// Parent directory for this run's artifacts.
	#[serde(default = "default_artifacts")]
	pub artifacts: PathBuf,
}

const fn default_true() -> bool {
	true
}
const fn default_startup() -> u64 {
	300
}
const fn default_command() -> u64 {
	30
}
const fn default_wait() -> u64 {
	15
}
fn default_artifacts() -> PathBuf {
	PathBuf::from("target/leptoskit-control")
}

/// A point in the driver's logical viewport units, or screenshot pixels for
/// device-level input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Point {
	/// Horizontal offset from the left edge.
	pub x: i64,
	/// Vertical offset from the top edge.
	pub y: i64,
}

/// A semantic selector, resolved afresh before every action.
///
/// Documents write one as `{"by": "text", "value": "Save"}`, or for short as a
/// string: `"@e3"` is a snapshot ref, and any other string is visible text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "by", content = "value", rename_all = "snake_case")]
pub enum Locator {
	/// Accessibility identifier, `AutomationId`, Android content description,
	/// or on the web `aria-label`/`data-testid`.
	AccessibilityId(String),
	/// Visible text or accessible name.
	Text(String),
	/// Native resource or HTML element id.
	Id(String),
	/// A CSS selector; web targets only.
	Css(String),
	/// An explicit `XPath` into the native tree or the DOM.
	Xpath(String),
	/// A short ref from the last `snapshot` step (e.g. `"e3"`, `"@e3"`, or
	/// pinned `"e3@<hash>"` / `"@e3@<hash>"`). Supported by the steps that act
	/// on an element: `tap`, `enter_text`, `hold`, and `scroll`.
	Ref(String),
}

impl Locator {
	/// The native locator this resolves to; CSS has no native equivalent.
	fn native(&self) -> Result<NativeLocator, Error> {
		let locator = match self {
			Self::AccessibilityId(value) => NativeLocator::AccessibilityId(value.clone()),
			Self::Text(value) => NativeLocator::Text(value.clone()),
			Self::Id(value) => NativeLocator::Id(value.clone()),
			Self::Xpath(value) => NativeLocator::Xpath(value.clone()),
			Self::Css(_) => {
				return Err(Error::Configuration(
					"css selectors need a web target".to_owned(),
				));
			}
			Self::Ref(_) => {
				return Err(refs::expectation_error());
			}
		};

		Ok(locator)
	}
}

/// One ordered operation. Driver steps need a session; device steps run
/// through the platform tools directly.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum Step {
	/// Click a visible enabled control.
	Tap {
		/// What to click.
		locator: Locator,
	},
	/// Replace the text of a visible enabled input. A newline (`\n`) presses
	/// Enter. Also turns an iPhone's picker wheel to a value, such as `15`,
	/// moves a slider, to `70%`, and picks from a Mac's pop-up menu, by the name
	/// of the choice.
	EnterText {
		/// The input to write into, or the wheel, slider, or pop-up menu to set.
		locator: Locator,
		/// The full replacement text, or the value.
		text: String,
	},
	/// Type into whatever currently has focus, after the text it holds.
	TypeText {
		/// The text to send as keystrokes.
		text: String,
	},
	/// Press one key, or a combination of keys.
	PressKey {
		/// A named key (`enter`, `tab`, `escape`, `backspace`, `delete`,
		/// `space`, `up`, `down`, `left`, `right`, `pageup`, `pagedown`,
		/// `home`, `end`), one character, or a combination like `cmd+a`. On
		/// phones also their buttons: `home`, and on Android `back`,
		/// `recents`, `volume_up`, and `volume_down`.
		key: String,
		/// How often to press it, once when unset: `shift+right` 6 times
		/// selects a word of six letters.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		times: Option<u32>,
	},
	/// Press an element and keep holding it: a long press. On a Mac, a right
	/// click, unless it says how long to hold.
	Hold {
		/// What to hold.
		locator: Locator,
		/// How long to hold it; 600 milliseconds when unset.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		duration_ms: Option<u64>,
	},
	/// Tap an element twice in a row: a double click on a Mac or a web page,
	/// which opens a file or selects a word.
	DoubleTap {
		/// What to tap.
		locator: Locator,
	},
	/// Scroll the page to show more of it.
	Scroll {
		/// The part of the page to show: `down` shows what comes next.
		direction: Direction,
		/// The list or area to scroll, by its snapshot ref; the middle of the
		/// screen when unset.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		within: Option<Locator>,
		/// How far to scroll, in screens; 0.6 when unset.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		pages: Option<f64>,
	},
	/// Scroll until an element is on the screen.
	ScrollTo {
		/// The text or id to look for. Part of an element's text is enough.
		locator: Locator,
		/// Look only this way; when unset, down to the end and then up.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		direction: Option<Direction>,
	},
	/// Go back one page. In a Mac's app, what `cmd+[` does there.
	Back,
	/// Turn a phone or tablet upright or on its side.
	Rotate {
		/// How to hold it.
		orientation: Orientation,
	},
	/// Pick something up, such as an app's icon or a row of a list, and put it
	/// down elsewhere. The finger rests before it moves; `swipe` moves at once,
	/// which scrolls the page.
	Drag {
		/// What to pick up.
		#[serde(alias = "from")]
		start: DragEnd,
		/// Where to put it down.
		#[serde(alias = "to")]
		end: DragEnd,
		/// How long the finger rests before it moves; when unset, 800
		/// milliseconds, or 450 in an iPhone's apps, where more opens a menu.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		hold_ms: Option<u64>,
		/// How long the move takes; 600 milliseconds when unset.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		duration_ms: Option<u64>,
	},
	/// Drag from one point to another, as a flick moves a page.
	Swipe {
		/// Where the gesture starts.
		#[serde(alias = "from")]
		start: Point,
		/// Where the gesture ends.
		#[serde(alias = "to")]
		end: Point,
		/// How long the move takes; a short default when unset.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		duration_ms: Option<u64>,
	},
	/// Wait for exactly one visible control.
	ExpectVisible {
		/// What must appear.
		locator: Locator,
	},
	/// Wait for every matching control to disappear.
	ExpectAbsent {
		/// What must go away.
		locator: Locator,
	},
	/// Wait for an exact visible text value.
	ExpectText {
		/// The control to read.
		locator: Locator,
		/// The text it must show.
		text: String,
	},
	/// Wait for and read the visible alert's text.
	AlertText,
	/// Accept the visible alert.
	AcceptAlert,
	/// Dismiss the visible alert.
	DismissAlert,
	/// Save the session's pixels — the app on native, the viewport on the
	/// web — and record the artifact path.
	Screenshot {
		/// Names the saved file.
		#[serde(default = "default_label")]
		label: String,
	},
	/// Read the accessibility tree (native) or page source (web).
	Source,
	/// Read a compact screen tree with short refs (`@e1`, `@e2`, …) that later
	/// `tap` and `enter_text` steps can target. Uses `adb` directly on Android
	/// unless a driver session is already open or `driver` is true.
	Snapshot {
		/// When true, print only actionable nodes.
		#[serde(default, skip_serializing_if = "is_false")]
		interactive: bool,
		/// Optional maximum kept tree depth.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		depth: Option<u32>,
		/// Hash from a previous snapshot; returns `unchanged hash=<hex>` with
		/// no artifact when the screen has not changed.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		unchanged_since: Option<String>,
		/// On Android, force reading through an Appium driver session instead
		/// of `adb uiautomator dump`.
		#[serde(default, skip_serializing_if = "is_false")]
		driver: bool,
	},
	/// Sleep for `milliseconds` (at most 60,000).
	Wait {
		/// How long to sleep, in milliseconds (0..=60000).
		milliseconds: u64,
	},
	/// Open a URL or deep link on an Android device, an iOS simulator, or a
	/// Mac. There, the target's application opens it, or else the default one.
	OpenUrl {
		/// The URL to open.
		url: String,
	},
	/// Set light or dark appearance on an Android device or iOS simulator.
	SetAppearance {
		/// Target color mode (`light` or `dark`).
		mode: Appearance,
	},
	/// List the apps on an Android device, iOS simulator, or Mac, with the ids
	/// that open them.
	ListApps,
	/// Clear an installed Android app's stored data (`pm clear`).
	ClearAppData {
		/// The Android package name.
		identifier: String,
	},
	/// Execute a driver extension: `mobile:` commands on Appium, JavaScript
	/// on the web.
	NativeCommand {
		/// The extension name or script.
		script: String,
		/// Its argument, passed through as JSON.
		arguments: Value,
	},
	/// Dispatch raw W3C pointer/key action sources.
	PerformActions {
		/// The action sources, verbatim.
		sources: Value,
	},

	/// Boot the target simulator and wait for it to finish.
	Boot,
	/// Shut the target simulator or emulator down.
	Shutdown,
	/// Start Android in the background. Following steps use the new serial.
	StartEmulator {
		/// Omit to choose the local Android runtime automatically.
		#[serde(default, skip_serializing_if = "String::is_empty")]
		avd: String,
		/// Overrides `LEPTOSKIT_ANDROID_RUNTIME`.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		android_runtime: Option<apksim::Runtime>,
		/// Even console port from 5554 to 5682. Omit for the first free port.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		port: Option<u16>,
	},
	/// Launch an installed app by identity: bundle id on Apple, package on
	/// Android.
	StartApp {
		/// The bundle identifier or package name.
		identifier: String,
		/// Arguments passed to the launch (one element per literal argument,
		/// e.g. `["--es", "greeting", "hello"]` on Android).
		#[serde(default, skip_serializing_if = "Vec::is_empty")]
		arguments: Vec<String>,
		/// Environment variables set for the launched app, on simulators.
		#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
		environment: BTreeMap<String, String>,
	},
	/// Terminate an installed app by identity.
	StopApp {
		/// The bundle identifier or package name.
		identifier: String,
	},
	/// Save the device's whole screen with `simctl` or `screencap`, no
	/// driver needed.
	DeviceScreenshot {
		/// Names the saved file.
		#[serde(default = "default_label")]
		label: String,
	},
	/// Record the whole screen of a local Android device (MP4) or iOS simulator (MOV).
	DeviceRecord {
		/// Recording duration in seconds, from 1 to 180.
		#[serde(default = "default_record_seconds")]
		#[cfg_attr(feature = "schema", schemars(range(min = 1, max = MAX_RECORD_SECONDS)))]
		seconds: u64,
	},
	/// Tap absolute screenshot pixels with the platform input tool; Android
	/// only.
	DeviceTap {
		/// Horizontal offset from the left edge.
		x: i64,
		/// Vertical offset from the top edge.
		y: i64,
	},
	/// Drag between absolute screenshot pixels with the platform input
	/// tool; Android only.
	DeviceSwipe {
		/// Where the gesture starts.
		#[serde(alias = "from")]
		start: Point,
		/// Where the gesture ends.
		#[serde(alias = "to")]
		end: Point,
		/// How long the move takes; a short default when unset.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		duration_ms: Option<u64>,
	},
	/// Press one Android key event code, by name (`BACK`) or number (`4`).
	DeviceKey {
		/// The `input keyevent` code.
		key: String,
	},
	/// Read recent system logs: `logcat` on Android, the unified log on
	/// simulators.
	Logs {
		/// The most recent lines to keep; 500 when unset.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		tail: Option<u64>,
		/// How far back simulator logs reach, in minutes; 5 when unset.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		minutes: Option<u64>,
	},

	/// Tap a viewport point. The press does not move, so an arena reads a tap.
	TapPoint {
		/// Horizontal offset from the left edge.
		x: i64,
		/// Vertical offset from the top edge.
		y: i64,
	},
	/// Tap a viewport point twice in a row, as to zoom in on a map.
	DoubleTapPoint {
		/// Horizontal offset from the left edge.
		x: i64,
		/// Vertical offset from the top edge.
		y: i64,
	},
	/// Hold a viewport point. 600 milliseconds when unset, past a 500
	/// millisecond long press; on a Mac, a right click when unset.
	LongPress {
		/// Horizontal offset from the left edge.
		x: i64,
		/// Vertical offset from the top edge.
		y: i64,
		/// How long the pointer stays down.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		duration_ms: Option<u64>,
	},
	/// Drag between two viewport points.
	Pan {
		/// Where the gesture starts.
		#[serde(alias = "from")]
		start: Point,
		/// Where the gesture ends.
		#[serde(alias = "to")]
		end: Point,
		/// How long the move takes; 300 milliseconds when unset.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		duration_ms: Option<u64>,
	},
	/// Move two pointers from `start_span` apart to `end_span` apart.
	Pinch {
		/// Horizontal focal point.
		x: i64,
		/// Vertical focal point.
		y: i64,
		/// Distance between the pointers when they go down.
		start_span: i64,
		/// Distance between the pointers when they lift.
		end_span: i64,
		/// How long the move takes; 300 milliseconds when unset.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		duration_ms: Option<u64>,
	},
	/// Install a package, or check that a desktop path exists.
	InstallApp {
		/// The `.apk`, `.ipa`, `.app`, or desktop path.
		path: String,
	},
	/// Launch an installed app, or a desktop binary.
	OpenApp {
		/// Bundle id, package name, or path.
		identifier: String,
	},
	/// Tap with `adb` or `xdotool`, without a UI session.
	InjectTap {
		/// Horizontal offset from the left edge.
		x: i64,
		/// Vertical offset from the top edge.
		y: i64,
	},
	/// Long-press with `adb` or `xdotool`, without a UI session.
	InjectLongPress {
		/// Horizontal offset from the left edge.
		x: i64,
		/// Vertical offset from the top edge.
		y: i64,
		/// How long the pointer stays down; 600 milliseconds when unset.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		duration_ms: Option<u64>,
	},
	/// Pan with `adb` or `xdotool`, without a UI session.
	InjectPan {
		/// Where the gesture starts.
		#[serde(alias = "from")]
		start: Point,
		/// Where the gesture ends.
		#[serde(alias = "to")]
		end: Point,
		/// How long the move takes; 300 milliseconds when unset.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		duration_ms: Option<u64>,
	},
	/// Pinch with `adb`, without a UI session. `xdotool` cannot do this.
	InjectPinch {
		/// Horizontal focal point.
		x: i64,
		/// Vertical focal point.
		y: i64,
		/// Distance between the pointers when they go down.
		start_span: i64,
		/// Distance between the pointers when they lift.
		end_span: i64,
		/// How long the move takes; 300 milliseconds when unset.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		duration_ms: Option<u64>,
	},
}

impl Step {
	/// Whether the step may set the screen in motion.
	const fn acts(&self) -> bool {
		!matches!(
			self,
			Self::Wait { .. }
				| Self::Snapshot { .. }
				| Self::Source
				| Self::Screenshot { .. }
				| Self::DeviceScreenshot { .. }
				| Self::DeviceRecord { .. }
				| Self::Logs { .. }
				| Self::ListApps
				| Self::ExpectVisible { .. }
				| Self::ExpectAbsent { .. }
				| Self::ExpectText { .. }
				| Self::AlertText
		)
	}

	/// Refuses what no device could do, before the first step runs.
	fn check(&self, target: &Target) -> Result<(), Error> {
		match self {
			Self::DeviceRecord { seconds } => record::validate(target, *seconds),
			Self::PressKey {
				times: Some(times), ..
			} if !(1..=MAX_PRESSES).contains(times) => Err(Error::Configuration(format!(
				"a key is pressed once up to {MAX_PRESSES} times in one step"
			))),
			Self::Wait { milliseconds } if *milliseconds > MAX_WAIT_MILLISECONDS => {
				Err(Error::Configuration(format!(
					"wait cannot exceed {MAX_WAIT_MILLISECONDS} milliseconds"
				)))
			}
			Self::ExpectVisible {
				locator: Locator::Ref(_),
			}
			| Self::ExpectAbsent {
				locator: Locator::Ref(_),
			}
			| Self::ExpectText {
				locator: Locator::Ref(_),
				..
			} => Err(refs::expectation_error()),
			_ => Ok(()),
		}
	}

	/// The step that does the same on an Android device through `adb`, for a
	/// step that otherwise goes through a driver.
	fn without_driver(&self) -> Option<Self> {
		Some(match self {
			Self::TapPoint { x, y } => Self::DeviceTap { x: *x, y: *y },
			Self::LongPress { x, y, duration_ms } => Self::InjectLongPress {
				x: *x,
				y: *y,
				duration_ms: *duration_ms,
			},
			Self::Swipe {
				start,
				end,
				duration_ms,
			} => Self::DeviceSwipe {
				start: *start,
				end: *end,
				duration_ms: *duration_ms,
			},
			Self::Pan {
				start,
				end,
				duration_ms,
			} => Self::InjectPan {
				start: *start,
				end: *end,
				duration_ms: *duration_ms,
			},
			Self::Pinch {
				x,
				y,
				start_span,
				end_span,
				duration_ms,
			} => Self::InjectPinch {
				x: *x,
				y: *y,
				start_span: *start_span,
				end_span: *end_span,
				duration_ms: *duration_ms,
			},
			Self::Screenshot { label } => Self::DeviceScreenshot {
				label: label.clone(),
			},
			_ => return None,
		})
	}

	/// The step's JSON action name.
	pub fn action_name(&self) -> &'static str {
		match self {
			Self::Tap { .. } => "tap",
			Self::EnterText { .. } => "enter_text",
			Self::TypeText { .. } => "type_text",
			Self::PressKey { .. } => "press_key",
			Self::Hold { .. } => "hold",
			Self::DoubleTap { .. } => "double_tap",
			Self::Scroll { .. } => "scroll",
			Self::ScrollTo { .. } => "scroll_to",
			Self::Back => "back",
			Self::Rotate { .. } => "rotate",
			Self::Drag { .. } => "drag",
			Self::Swipe { .. } => "swipe",
			Self::ExpectVisible { .. } => "expect_visible",
			Self::ExpectAbsent { .. } => "expect_absent",
			Self::ExpectText { .. } => "expect_text",
			Self::AlertText => "alert_text",
			Self::AcceptAlert => "accept_alert",
			Self::DismissAlert => "dismiss_alert",
			Self::Screenshot { .. } => "screenshot",
			Self::Source => "source",
			Self::Snapshot { .. } => "snapshot",
			Self::Wait { .. } => "wait",
			Self::OpenUrl { .. } => "open_url",
			Self::SetAppearance { .. } => "set_appearance",
			Self::ListApps => "list_apps",
			Self::ClearAppData { .. } => "clear_app_data",
			Self::NativeCommand { .. } => "native_command",
			Self::PerformActions { .. } => "perform_actions",
			Self::Boot => "boot",
			Self::Shutdown => "shutdown",
			Self::StartEmulator { .. } => "start_emulator",
			Self::StartApp { .. } => "start_app",
			Self::StopApp { .. } => "stop_app",
			Self::DeviceScreenshot { .. } => "device_screenshot",
			Self::DeviceRecord { .. } => "device_record",
			Self::DeviceTap { .. } => "device_tap",
			Self::DeviceSwipe { .. } => "device_swipe",
			Self::DeviceKey { .. } => "device_key",
			Self::Logs { .. } => "logs",
			Self::TapPoint { .. } => "tap_point",
			Self::DoubleTapPoint { .. } => "double_tap_point",
			Self::LongPress { .. } => "long_press",
			Self::Pan { .. } => "pan",
			Self::Pinch { .. } => "pinch",
			Self::InstallApp { .. } => "install_app",
			Self::OpenApp { .. } => "open_app",
			Self::InjectTap { .. } => "inject_tap",
			Self::InjectLongPress { .. } => "inject_long_press",
			Self::InjectPan { .. } => "inject_pan",
			Self::InjectPinch { .. } => "inject_pinch",
		}
	}
}

/// An ordered control journey.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Document {
	/// The document schema's major version; [`SCHEMA_VERSION`] today.
	#[serde(default = "default_schema_version")]
	pub schema_version: u8,
	/// What the steps run against.
	pub target: Target,
	/// The steps, in order, stopping on the first failure. Empty documents
	/// are connectivity checks.
	pub steps: Vec<Step>,
}

fn default_label() -> String {
	"screenshot".to_owned()
}

fn default_record_seconds() -> u64 {
	DEFAULT_RECORD_SECONDS
}

fn default_schema_version() -> u8 {
	SCHEMA_VERSION
}

#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_false(value: &bool) -> bool {
	!*value
}

impl Document {
	/// Rejects targets no step could run against.
	pub fn validate(&self) -> Result<(), Error> {
		let target = &self.target;
		for deadline in [
			target.startup_seconds,
			target.command_seconds,
			target.wait_seconds,
		] {
			if !(1..=3600).contains(&deadline) {
				return Err(Error::Configuration(
					"deadlines must be between 1 and 3600 seconds".to_owned(),
				));
			}
		}

		if let Some(remote_name) = target.remote.as_deref() {
			remote::validate_name(remote_name)?;

			if target.kind == TargetKind::Web {
				return Err(Error::Configuration(
					"web targets do not use a device remote; pass target.endpoint for a remote \
					 browser driver"
						.to_owned(),
				));
			}

			if target.kind == TargetKind::Windows {
				return Err(Error::Configuration(
					"remote Windows machines are not supported".to_owned(),
				));
			}
		}

		if target.kind == TargetKind::Web {
			if target.url.is_none() {
				return Err(Error::Configuration("web targets require a url".to_owned()));
			}

			if target.device.is_some() || target.application.is_some() {
				return Err(Error::Configuration(
					"web targets take no device or application".to_owned(),
				));
			}
		} else {
			if target.url.is_some() || target.browser.is_some() {
				return Err(Error::Configuration(
					"url and browser belong to web targets".to_owned(),
				));
			}

			// An Android boot supplies the serial to subsequent steps.
			let needs_device = self
				.steps
				.iter()
				.find(|step| !matches!(step, Step::Wait { .. }))
				.is_some_and(|step| {
					target.kind != TargetKind::Android
						|| !matches!(step, Step::StartEmulator { .. })
				});

			if target.kind.is_mobile() && needs_device {
				let empty = target
					.device
					.as_deref()
					.is_none_or(|device| device.trim().is_empty());

				if empty {
					return Err(Error::Configuration(format!(
						"{:?} targets require a device id",
						target.kind
					)));
				}
			}
		}

		self.steps.iter().try_for_each(|step| step.check(target))
	}
}

/// One driver session a document's steps run through: Appium-backed
/// [`NativeTester`] or a spawned-driver [`web::WebSession`].
pub trait ControlDriver {
	/// Waits for one visible enabled control and clicks it.
	fn tap(&self, locator: &Locator) -> Result<(), Error>;
	/// Replaces the text of one visible enabled input.
	fn enter_text(&self, locator: &Locator, text: &str) -> Result<(), Error>;
	/// Types into whatever has focus.
	fn type_text(&self, text: &str) -> Result<(), Error>;
	/// Replaces the text of the input that has focus.
	fn replace_focused_text(&self, text: &str) -> Result<(), Error>;
	/// Presses and holds one visible control.
	fn hold(&self, locator: &Locator, duration_ms: u64) -> Result<(), Error>;
	/// The driver's id for one visible control.
	fn element(&self, locator: &Locator) -> Result<String, Error>;
	/// Picks up what is at `start` and puts it down at `end`.
	fn drag(
		&self,
		start: &DragSpot,
		end: &DragSpot,
		hold_ms: u64,
		duration_ms: u64,
	) -> Result<(), Error>;
	/// Turns the device.
	fn rotate(&self, orientation: Orientation) -> Result<(), Error>;
	/// Waits for exactly one visible control.
	fn expect_visible(&self, locator: &Locator) -> Result<(), Error>;
	/// Waits until no control matches.
	fn expect_absent(&self, locator: &Locator) -> Result<(), Error>;
	/// Waits for an exact visible text.
	fn expect_text(&self, locator: &Locator, text: &str) -> Result<(), Error>;
	/// Reads the visible alert's text.
	fn alert_text(&self) -> Result<String, Error>;
	/// Accepts the visible alert.
	fn accept_alert(&self) -> Result<(), Error>;
	/// Dismisses the visible alert.
	fn dismiss_alert(&self) -> Result<(), Error>;
	/// The session's actual pixels, PNG-encoded.
	fn screenshot_png(&self) -> Result<Vec<u8>, Error>;
	/// The accessibility tree or page source.
	fn source(&self) -> Result<String, Error>;
	/// The corner of the screen from which a Mac's driver counts where to click.
	fn screen_corner(&self) -> Result<(i64, i64), Error> {
		Ok((0, 0))
	}
	/// Dispatches raw W3C actions.
	fn perform_actions(&self, sources: &Value) -> Result<(), Error>;
	/// Executes a driver extension or script.
	fn execute(&self, script: &str, arguments: &Value) -> Result<Value, Error>;
	/// Does the same, and asks the driver's server to leave it out of its log.
	fn execute_unlogged(&self, script: &str, arguments: &Value) -> Result<Value, Error> {
		self.execute(script, arguments)
	}
	/// The controls of one native class that the app has now.
	fn controls(&self, _class: &str) -> Result<Vec<adjust::Control>, Error> {
		Err(Error::Configuration(
			"only a phone's pickers and sliders are set this way".to_owned(),
		))
	}
	/// Gives such a control its value, by the driver's id for it.
	fn set_control(&self, _id: &str, _value: &str) -> Result<(), Error> {
		Ok(())
	}
	/// What such a control shows.
	fn control_value(&self, _id: &str) -> Result<String, Error> {
		Ok(String::new())
	}
	/// Closes the session. `failure` names the step error that ended the run,
	/// so native sessions can retain their evidence.
	fn close(self: Box<Self>, failure: Option<&Error>) -> Result<(), Error>;

	/// Drags between two points in one pointer gesture.
	fn swipe(&self, start: Point, end: Point, duration_ms: Option<u64>) -> Result<(), Error> {
		let duration = duration_ms.unwrap_or(250);
		self.perform_actions(&gestures::swipe_actions("touch", start, end, duration))
	}

	/// Taps one viewport point.
	fn tap_at(&self, x: i64, y: i64) -> Result<(), Error> {
		self.perform_actions(&gestures::tap_actions(x, y)?)
	}

	/// Taps one viewport point twice in a row. Pages listen to a mouse for it.
	fn double_tap_at(&self, x: i64, y: i64) -> Result<(), Error> {
		self.perform_actions(&gestures::double_tap_actions("mouse", Point { x, y })?)
	}

	/// Holds one viewport point.
	fn long_press_at(&self, x: i64, y: i64, duration_ms: u64) -> Result<(), Error> {
		self.perform_actions(&gestures::long_press_actions(x, y, duration_ms)?)
	}

	/// Drags between two viewport points.
	fn pan(&self, start: Point, end: Point, duration_ms: u64) -> Result<(), Error> {
		self.perform_actions(&gestures::pan_actions(start, end, duration_ms)?)
	}

	/// Moves two pointers around a focal point.
	fn pinch(
		&self,
		x: i64,
		y: i64,
		start_span: i64,
		end_span: i64,
		duration_ms: u64,
	) -> Result<(), Error> {
		self.perform_actions(&gestures::pinch_actions(
			x,
			y,
			start_span,
			end_span,
			duration_ms,
		)?)
	}
}

/// The result of one step, as the outcome reports it.
#[derive(Debug, Default)]
struct StepValue {
	value: Option<Value>,
	artifact: Option<PathBuf>,
}

impl StepValue {
	fn text(text: impl Into<String>) -> Self {
		Self {
			value: Some(Value::String(text.into())),
			artifact: None,
		}
	}
}

/// One step's recorded outcome.
#[derive(Debug, Serialize)]
pub struct StepOutcome {
	/// The step's position in the document.
	pub index: usize,
	/// The JSON action name.
	pub action: &'static str,
	/// `ok` or `error`.
	pub status: &'static str,
	/// What the step read: alert text, source, command results, logs.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub value: Option<Value>,
	/// The file the step wrote, when it wrote one.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub artifact: Option<PathBuf>,
	/// Why the step failed.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub error: Option<String>,
}

impl StepOutcome {
	/// What the step read, as a person would like it: without the process ids
	/// and intents that the tools which open an app print.
	#[must_use]
	pub fn text(&self) -> Option<String> {
		if matches!(self.action, "start_app" | "open_app") {
			return None;
		}

		match self.value.as_ref()? {
			Value::Null => None,
			Value::String(text) => Some(text.trim_end().to_owned()),
			value => Some(value.to_string()),
		}
	}
}

/// A document run's complete report.
#[derive(Debug, Serialize)]
pub struct Outcome {
	/// The outcome schema's major version.
	pub schema_version: u8,
	/// Whether every step ran.
	pub passed: bool,
	/// The target the steps ran against.
	pub target: Target,
	/// One entry per step that ran, in order.
	pub steps: Vec<StepOutcome>,
	/// This run's artifact directory, when anything was written.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub artifacts: Option<PathBuf>,
	/// Why the run ended early.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub error: Option<String>,
}

/// How much source and log text a step value carries; files keep everything.
const VALUE_TEXT_LIMIT: usize = 200_000;

/// The control document's public JSON Schema (draft 2020-12) with its asset
/// id, for editors, the MCP tool contract, and the published schema file.
#[cfg(feature = "schema")]
pub fn document_schema(id: &str) -> schemars::Schema {
	let mut schema = schemars::generate::SchemaSettings::draft2020_12()
		.for_deserialize()
		.into_generator()
		.into_root_schema_for::<Document>();
	schema.insert("$id".into(), Value::String(id.into()));
	schema.insert(
		"title".into(),
		Value::String("leptoskit control document".into()),
	);
	schema
}

/// Runs the document locally, stopping on the first failure, and returns the
/// report.
///
/// Like [`NativeTester`], this blocking executor must run outside an async
/// runtime or in its blocking pool.
pub fn run(document: &Document) -> Outcome {
	run_with_remotes(document, &[])
}

/// Runs the document with the configured `remotes` available for targets that
/// name `target.remote`, stopping on the first failure.
pub fn run_with_remotes(document: &Document, remotes: &[remote::Remote]) -> Outcome {
	let mut outcome = Outcome {
		schema_version: SCHEMA_VERSION,
		passed: false,
		target: document.target.clone(),
		steps: Vec::new(),
		artifacts: None,
		error: None,
	};

	let mut context = match document
		.validate()
		.and_then(|()| ExecutionContext::new(&document.target, remotes))
	{
		Ok(context) => context,
		Err(error) => {
			outcome.error = Some(format!("{error:#}"));
			return outcome;
		}
	};
	let mut failure = None;

	for (index, step) in document.steps.iter().enumerate() {
		let result = context.step(step, index);
		if step.acts() {
			context.acted();
		}
		let action = step.action_name();

		match result {
			Ok(step_value) => {
				outcome.steps.push(StepOutcome {
					index,
					action,
					status: "ok",
					value: step_value.value,
					artifact: step_value.artifact,
					error: None,
				});
			}
			Err(error) => {
				outcome.steps.push(StepOutcome {
					index,
					action,
					status: "error",
					value: None,
					artifact: None,
					error: Some(format!("{error:#}")),
				});
				failure = Some(error);
				break;
			}
		}
	}

	let artifacts = context.artifacts.clone();
	outcome.target.device.clone_from(&context.target.device);
	outcome
		.target
		.application
		.clone_from(&context.target.application);

	if let Err(error) = context.close(failure.as_ref()) {
		eprintln!("closing the session also failed: {error:#}");
	}

	outcome.artifacts = Some(artifacts);
	outcome.passed = failure.is_none();
	outcome.error = failure.map(|error| format!("{error:#}"));
	outcome
}

/// Runs one document against a resolved endpoint, holding the lazily created
/// driver session, any SSH Appium port forward, and this run's artifacts.
struct ExecutionContext {
	target: Target,
	/// Whether the document names no app, so that the steps are for the one that
	/// was used last.
	follows_app: bool,
	remote: Option<remote::Remote>,
	artifacts: PathBuf,
	driver: Option<Box<dyn ControlDriver>>,
	tunnel: Option<remote::SshTunnel>,
	/// The last snapshot's refs, once this run took one or read one.
	refs: Option<snapshot::RefTable>,
	/// What a step did to the screen since it was last seen at rest.
	motion: Option<refs::Motion>,
	/// The screen as it was last read.
	seen: Option<refs::Seen>,
	/// Whether an element was clicked since the last snapshot.
	clicked: bool,
	/// Where on it web pages were.
	pages: Vec<snapshot::Bounds>,
	/// Textfields whose raw text attribute was empty in the latest screen read.
	empty_inputs: Vec<snapshot::Bounds>,
	/// Cached Android transport metadata (apksim instance and display size).
	android_cache: device::AndroidCache,
}

impl ExecutionContext {
	fn new(target: &Target, remotes: &[remote::Remote]) -> Result<Self, Error> {
		let resolved_remote = match target.remote.as_deref() {
			None => None,
			Some(name) => {
				let found = remotes
					.iter()
					.find(|candidate| candidate.name == name)
					.cloned()
					.ok_or_else(|| {
						Error::Configuration(format!(
							"unknown remote {name:?}; add it with `leptoskit device remote add`"
						))
					})?;
				Some(found)
			}
		};

		let parent = &target.artifacts;
		std::fs::create_dir_all(parent)?;
		let stamp = SystemTime::now()
			.duration_since(UNIX_EPOCH)
			.map_err(|error| Error::Configuration(error.to_string()))?
			.as_nanos();
		// Concurrent runs in one process can read the same coarse timestamp;
		// the counter keeps every run's directory its own.
		static RUN_NUMBER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
		let run = RUN_NUMBER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
		let artifacts = parent.join(format!("{stamp}-{}-{run}", std::process::id()));
		std::fs::create_dir(&artifacts)?;

		Ok(Self {
			target: target.clone(),
			follows_app: target.application.is_none(),
			remote: resolved_remote,
			artifacts,
			driver: None,
			tunnel: None,
			refs: None,
			motion: None,
			seen: None,
			clicked: false,
			pages: Vec::new(),
			empty_inputs: Vec::new(),
			android_cache: device::AndroidCache::default(),
		})
	}

	/// The deadline platform tools run under; log collection can outlast a
	/// single UI command, so it never runs shorter than a minute.
	fn tool_timeout(&self) -> Duration {
		Duration::from_secs(self.target.command_seconds.max(60))
	}

	/// One linear arm per step kind. The length is the dispatch table
	/// itself, not complexity to factor.
	#[allow(clippy::too_many_lines)]
	fn step(&mut self, step: &Step, index: usize) -> Result<StepValue, Error> {
		if self.target.kind == TargetKind::Android
			&& self.driver.is_none()
			&& let Some(same) = step.without_driver()
		{
			return self.step(&same, index);
		}

		match step {
			Step::Tap { locator } => self.tap(locator),
			Step::DoubleTap { locator } => self.double_tap(locator),
			Step::EnterText { locator, text } => self.enter_text(locator, text),
			Step::Hold {
				locator,
				duration_ms,
			} => self.hold(locator, *duration_ms),
			Step::TypeText { text } => self.type_text(text).map(|()| StepValue::default()),
			Step::PressKey { key, times } => (0..times.unwrap_or(1))
				.try_for_each(|_| self.press_key(key))
				.map(|()| StepValue::default()),
			Step::Scroll {
				direction,
				within,
				pages,
			} => self.scroll(*direction, within.as_ref(), *pages),
			Step::ScrollTo { locator, direction } => self.scroll_to(locator, *direction),
			Step::Back => self.back(),
			Step::Rotate { orientation } => {
				self.rotate(*orientation).map(|()| StepValue::default())
			}
			Step::Drag {
				start,
				end,
				hold_ms,
				duration_ms,
			} => self.pick_and_drop(start, end, *hold_ms, *duration_ms),
			Step::Swipe {
				start,
				end,
				duration_ms,
			} => self
				.driver()?
				.swipe(*start, *end, *duration_ms)
				.map(|()| StepValue::default()),
			Step::ExpectVisible {
				locator: Locator::Ref(_),
			}
			| Step::ExpectAbsent {
				locator: Locator::Ref(_),
			}
			| Step::ExpectText {
				locator: Locator::Ref(_),
				..
			} => Err(refs::expectation_error()),
			Step::ExpectVisible {
				locator: locator @ (Locator::Text(_) | Locator::Id(_) | Locator::AccessibilityId(_)),
			} if self.expects_from_tree(locator) => {
				self.expect(locator, true).map(|()| StepValue::default())
			}
			Step::ExpectAbsent {
				locator: locator @ (Locator::Text(_) | Locator::Id(_) | Locator::AccessibilityId(_)),
			} if self.expects_from_tree(locator) => {
				self.expect(locator, false).map(|()| StepValue::default())
			}
			Step::ExpectText {
				locator: locator @ (Locator::Text(_) | Locator::Id(_) | Locator::AccessibilityId(_)),
				text,
			} if self.expects_from_tree(locator) => self
				.expect_shown(locator, text)
				.map(|()| StepValue::default()),
			Step::ExpectVisible { locator } => self
				.driver()?
				.expect_visible(locator)
				.map(|()| StepValue::default()),
			Step::ExpectAbsent { locator } => self
				.driver()?
				.expect_absent(locator)
				.map(|()| StepValue::default()),
			Step::ExpectText { locator, text } => self
				.driver()?
				.expect_text(locator, text)
				.map(|()| StepValue::default()),
			Step::AlertText => self.driver()?.alert_text().map(|text| StepValue {
				value: Some(Value::String(text)),
				artifact: None,
			}),
			Step::AcceptAlert => self.driver()?.accept_alert().map(|()| StepValue::default()),
			Step::DismissAlert => self
				.driver()?
				.dismiss_alert()
				.map(|()| StepValue::default()),
			Step::Screenshot { label } => self.screenshot(index, label),
			Step::Source => self.capture_source(index),
			Step::Snapshot {
				interactive,
				depth,
				unchanged_since,
				driver,
			} => self.capture_snapshot(
				index,
				&snapshot::SnapshotOptions {
					interactive: *interactive,
					depth: *depth,
					unchanged_since: unchanged_since.clone(),
				},
				*driver,
			),
			Step::Wait { milliseconds } => {
				if *milliseconds > MAX_WAIT_MILLISECONDS {
					return Err(Error::Configuration(format!(
						"wait cannot exceed {MAX_WAIT_MILLISECONDS} milliseconds"
					)));
				}

				std::thread::sleep(Duration::from_millis(*milliseconds));
				Ok(StepValue::default())
			}
			Step::OpenUrl { url } => {
				self.name_application()?;
				device::open_url(&self.target, self.remote.as_ref(), url, self.tool_timeout()).map(
					|value| StepValue {
						value: (!value.trim().is_empty()).then_some(Value::String(value)),
						artifact: None,
					},
				)
			}
			Step::SetAppearance { mode } => device::set_appearance_with_cache(
				&self.target,
				self.remote.as_ref(),
				*mode,
				self.tool_timeout(),
				&mut self.android_cache,
			)
			.map(|()| StepValue::default()),
			Step::ListApps => self.list_apps(),
			Step::ClearAppData { identifier } => {
				let id = self.app_identifier(identifier)?;
				device::clear_app_data_with_cache(
					&self.target,
					self.remote.as_ref(),
					&id,
					self.tool_timeout(),
					&mut self.android_cache,
				)
				.map(|value| StepValue {
					value: (!value.trim().is_empty()).then_some(Value::String(value)),
					artifact: None,
				})
			}
			Step::NativeCommand { script, arguments } => self
				.driver()?
				.execute(script, arguments)
				.map(|value| StepValue {
					value: Some(value),
					artifact: None,
				}),
			Step::PerformActions { sources } => self
				.driver()?
				.perform_actions(sources)
				.map(|()| StepValue::default()),
			Step::Boot => device::boot(&self.target, self.remote.as_ref(), self.tool_timeout())
				.map(|()| StepValue::default()),
			Step::Shutdown => device::shutdown_with_cache(
				&self.target,
				self.remote.as_ref(),
				self.tool_timeout(),
				&mut self.android_cache,
			)
			.map(|()| StepValue::default()),
			Step::StartEmulator {
				avd,
				port,
				android_runtime,
			} => device::start_emulator(
				&self.target,
				self.remote.as_ref(),
				avd,
				*port,
				*android_runtime,
				Duration::from_secs(self.target.startup_seconds),
			)
			.map(|serial| {
				self.android_cache.clear();
				self.target.device = Some(serial.clone());
				StepValue::text(serial)
			}),
			Step::StartApp {
				identifier,
				arguments,
				environment,
			} => {
				let id = self.app_identifier(identifier)?;
				device::start_app_with_cache(
					&self.target,
					self.remote.as_ref(),
					&id,
					arguments,
					environment,
					self.tool_timeout(),
					&mut self.android_cache,
				)
				.map(|value| StepValue {
					value: Some(Value::String(value)),
					artifact: None,
				})
			}
			Step::StopApp { identifier } => {
				let id = self.app_identifier(identifier)?;
				device::stop_app_with_cache(
					&self.target,
					self.remote.as_ref(),
					&id,
					self.tool_timeout(),
					&mut self.android_cache,
				)
				.map(|()| StepValue::default())
			}
			Step::DeviceScreenshot { label } => {
				let bytes = device::screenshot_with_cache(
					&self.target,
					self.remote.as_ref(),
					self.tool_timeout(),
					&mut self.android_cache,
				)?;
				let path = self.save_png(index, label, &bytes)?;
				Ok(StepValue {
					value: None,
					artifact: Some(path),
				})
			}
			Step::DeviceRecord { seconds } => Ok(StepValue {
				value: None,
				artifact: Some(record::capture(
					&self.target,
					&self.artifacts,
					index,
					*seconds,
				)?),
			}),
			Step::DeviceTap { x, y } => device::tap_point_with_cache(
				&self.target,
				self.remote.as_ref(),
				*x,
				*y,
				self.tool_timeout(),
				&mut self.android_cache,
			)
			.map(|()| StepValue::default()),
			Step::DeviceSwipe {
				start,
				end,
				duration_ms,
			} => device::swipe_with_cache(
				&self.target,
				self.remote.as_ref(),
				*start,
				*end,
				*duration_ms,
				self.tool_timeout(),
				&mut self.android_cache,
			)
			.map(|()| StepValue::default()),
			Step::DeviceKey { key } => device::key_with_cache(
				&self.target,
				self.remote.as_ref(),
				key,
				self.tool_timeout(),
				&mut self.android_cache,
			)
			.map(|()| StepValue::default()),
			Step::Logs { tail, minutes } => {
				let text = device::logs(
					&self.target,
					self.remote.as_ref(),
					*tail,
					*minutes,
					self.tool_timeout(),
				)?;
				let path = self.artifacts.join(format!("{index:02}-logs.txt"));
				std::fs::write(&path, &text)?;
				Ok(StepValue {
					value: Some(Value::String(truncate_chars(&text, VALUE_TEXT_LIMIT))),
					artifact: Some(path),
				})
			}
			Step::TapPoint { x, y } => self.driver()?.tap_at(*x, *y).map(|()| StepValue::default()),
			Step::DoubleTapPoint { x, y } => {
				self.double_tap_at(*x, *y).map(|()| StepValue::default())
			}
			Step::LongPress {
				x,
				y,
				duration_ms: None,
			} if self.target.kind == TargetKind::Macos => {
				mouse::right_click(self.driver()?, *x, *y).map(|()| StepValue::default())
			}
			Step::LongPress { x, y, duration_ms } => self
				.driver()?
				.long_press_at(*x, *y, duration_ms.unwrap_or(gestures::HOLD_MS))
				.map(|()| StepValue::default()),
			Step::Pan {
				start,
				end,
				duration_ms,
			} => self
				.driver()?
				.pan(*start, *end, duration_ms.unwrap_or(gestures::MOVE_MS))
				.map(|()| StepValue::default()),
			Step::Pinch {
				x,
				y,
				start_span,
				end_span,
				duration_ms,
			} => self
				.driver()?
				.pinch(
					*x,
					*y,
					*start_span,
					*end_span,
					duration_ms.unwrap_or(gestures::MOVE_MS),
				)
				.map(|()| StepValue::default()),
			Step::InstallApp { path } => device::install_app_with_cache(
				&self.target,
				self.remote.as_ref(),
				path,
				self.tool_timeout(),
				&mut self.android_cache,
			)
			.map(|value| StepValue {
				value: Some(Value::String(value)),
				artifact: None,
			}),
			Step::OpenApp { identifier } => self.open_app(identifier),
			Step::InjectTap { x, y } => device::inject_tap_with_cache(
				&self.target,
				self.remote.as_ref(),
				*x,
				*y,
				self.tool_timeout(),
				&mut self.android_cache,
			)
			.map(|()| StepValue::default()),
			Step::InjectLongPress { x, y, duration_ms } => device::inject_long_press_with_cache(
				&self.target,
				self.remote.as_ref(),
				*x,
				*y,
				duration_ms.unwrap_or(gestures::HOLD_MS),
				self.tool_timeout(),
				&mut self.android_cache,
			)
			.map(|()| StepValue::default()),
			Step::InjectPan {
				start,
				end,
				duration_ms,
			} => device::inject_pan_with_cache(
				&self.target,
				self.remote.as_ref(),
				*start,
				*end,
				duration_ms.unwrap_or(gestures::MOVE_MS),
				self.tool_timeout(),
				&mut self.android_cache,
			)
			.map(|()| StepValue::default()),
			Step::InjectPinch {
				x,
				y,
				start_span,
				end_span,
				duration_ms,
			} => device::inject_pinch_with_cache(
				&self.target,
				self.remote.as_ref(),
				*x,
				*y,
				*start_span,
				*end_span,
				duration_ms.unwrap_or(gestures::MOVE_MS),
				self.tool_timeout(),
				&mut self.android_cache,
			)
			.map(|()| StepValue::default()),
		}
	}

	/// Saves the driver's source while keeping the returned text bounded.
	fn capture_source(&mut self, index: usize) -> Result<StepValue, Error> {
		let source = if self.target.kind == TargetKind::Android && self.driver.is_none() {
			device::android_screen_with_cache(
				&self.target,
				self.remote.as_ref(),
				self.tool_timeout(),
				&mut self.android_cache,
			)?
		} else {
			self.driver()?.source()?
		};
		let path = self.artifacts.join(format!("{index:02}-source"));
		std::fs::write(&path, &source)?;
		Ok(StepValue {
			value: Some(Value::String(truncate_chars(&source, VALUE_TEXT_LIMIT))),
			artifact: Some(path),
		})
	}

	/// Types after what the focused input holds.
	fn type_text(&mut self, text: &str) -> Result<(), Error> {
		if self.target.kind == TargetKind::Android && self.driver.is_none() {
			return device::input_text_with_cache(
				&self.target,
				self.remote.as_ref(),
				text,
				self.tool_timeout(),
				&mut self.android_cache,
			);
		}

		if self.target.kind == TargetKind::Macos && !text.is_ascii() {
			let is_here = self.remote.is_none();

			return clipboard::type_text(self.driver()?, text, is_here);
		}

		self.driver()?.type_text(text)
	}

	fn press_key(&mut self, raw: &str) -> Result<(), Error> {
		let kind = self.target.kind;
		let button = keys::hardware_button(kind, raw);

		if let (TargetKind::Android, Some(button)) = (kind, button) {
			return device::key_with_cache(
				&self.target,
				self.remote.as_ref(),
				button,
				self.tool_timeout(),
				&mut self.android_cache,
			);
		}

		if let Some(button) = button {
			self.driver()?.execute(
				"mobile: pressButton",
				&serde_json::json!({ "name": button }),
			)?;
			return Ok(());
		}

		let press = if kind == TargetKind::Macos {
			keys::KeyPress::parse(&keys::on_a_mac(raw))?
		} else {
			keys::KeyPress::parse(raw)?
		};

		match kind {
			TargetKind::Android => device::press_with_cache(
				&self.target,
				self.remote.as_ref(),
				&press.android()?,
				self.tool_timeout(),
				&mut self.android_cache,
			),
			TargetKind::IosSimulator | TargetKind::IosDevice if press.has_modifiers() => {
				Err(Error::Configuration(
					"an iPhone's keyboard has no key combinations; `home` goes to the home screen, and \
					 `open_app` opens an app by its name"
						.to_owned(),
				))
			}
			_ => {
				self.driver()?.perform_actions(&press.actions())?;

				if kind == TargetKind::Macos {
					std::thread::sleep(press.takes_on_a_mac());
				}

				Ok(())
			}
		}
	}

	fn rotate(&mut self, orientation: Orientation) -> Result<(), Error> {
		if self.target.kind == TargetKind::Android && self.driver.is_none() {
			return device::rotate_with_cache(
				&self.target,
				self.remote.as_ref(),
				orientation,
				self.tool_timeout(),
				&mut self.android_cache,
			);
		}

		if !self.target.kind.is_mobile() {
			return Err(Error::Configuration(format!(
				"rotate turns phones and tablets, not {}",
				self.target.kind.as_str()
			)));
		}

		let turned = self.driver()?.rotate(orientation);

		// The phone turned, but not the app on it. Left like that, the next
		// app would open sideways.
		if turned
			.as_ref()
			.is_err_and(|error| error.to_string().contains("Unable To Rotate"))
		{
			let back = match orientation {
				Orientation::Portrait => Orientation::Landscape,
				Orientation::Landscape => Orientation::Portrait,
			};
			drop(self.driver()?.rotate(back));

			return Err(Error::Configuration(
				"the app on the screen doesn't turn with the phone: it supports only the way it \
				 is shown now. Other apps, such as Safari, do"
					.to_owned(),
			));
		}

		turned
	}

	/// Saves what the session shows: the browser's page, the phone's screen, or
	/// of a Mac's screen only the app. That one also says where it is.
	fn screenshot(&mut self, index: usize, label: &str) -> Result<StepValue, Error> {
		if self.target.kind != TargetKind::Macos {
			let picture = self.driver()?.screenshot_png()?;

			return Ok(StepValue {
				value: None,
				artifact: Some(self.save_png(index, label, &picture)?),
			});
		}

		let picture = mac::picture(self.driver()?)?;

		if let Some((by, sharp)) = &picture.sharp {
			self.save_png(index, &format!("{label}-{by}x"), sharp)?;
		}

		Ok(StepValue {
			value: Some(Value::String(picture.place)),
			artifact: Some(self.save_png(index, label, &picture.png)?),
		})
	}

	/// Validates the PNG and writes it under a sanitized label.
	fn save_png(&self, index: usize, label: &str, bytes: &[u8]) -> Result<PathBuf, Error> {
		let write = |path: &Path| {
			crate::capture::Screenshot::from_png(bytes.to_vec())
				.and_then(|screenshot| screenshot.save(path))
				.map_err(|error| Error::Response(error.to_string()))
		};
		let sanitized: String = label
			.chars()
			.map(|character| {
				if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') {
					character
				} else {
					'-'
				}
			})
			.collect();
		let path = self.artifacts.join(format!("{index:02}-{sanitized}.png"));
		write(&path)?;
		Ok(path)
	}

	fn driver(&mut self) -> Result<&mut dyn ControlDriver, Error> {
		if self.driver.is_none() {
			self.recall_application();
			self.name_application()?;

			let (driver, tunnel) =
				connect_driver(&self.target, self.remote.as_ref()).map_err(|error| {
					match (self.target.kind, error) {
						(TargetKind::Android, error @ Error::Configuration(_)) => error,
						(TargetKind::Android, error) => Error::Configuration(format!(
							"this step goes through an Appium driver on Android, as xpath locators \
							 do, and none could start; a ref, a text, or an id needs no driver \
							 ({error})"
						)),
						(_, error) => error,
					}
				})?;
			self.tunnel = tunnel;
			self.driver = Some(driver);
			self.remember_application()?;
		}

		Ok(self.driver.as_deref_mut().expect("just connected"))
	}

	fn close(self, failure: Option<&Error>) -> Result<(), Error> {
		// Close the driver session while the SSH tunnel (if any) is still open,
		// then drop the tunnel guard so the port forward shuts down cleanly.
		let tunnel = self.tunnel;

		let result = match self.driver {
			None => Ok(()),
			Some(driver) => driver.close(failure),
		};

		drop(tunnel);
		result
	}
}

/// Connects the driver a target needs, opening an SSH port forward for Appium
/// on SSH remotes when `target.endpoint` is unset.
fn connect_driver(
	target: &Target,
	remote: Option<&remote::Remote>,
) -> Result<(Box<dyn ControlDriver>, Option<remote::SshTunnel>), Error> {
	if target.kind == TargetKind::Web {
		return Ok((Box::new(web::WebSession::connect(target)?), None));
	}

	let application = match (&target.application, target.kind) {
		(None, TargetKind::IosSimulator | TargetKind::IosDevice) => Application::Foreground,
		// Only an iPhone's driver takes whatever app is open.
		(None | Some(Application::Foreground), TargetKind::Android) => {
			return Err(Error::Configuration(
				"this step goes through an Appium driver on Android, which needs target.application: \
				 a path or an installed identity. Reading the screen, tapping, typing, scrolling, \
				 and dragging need neither, in dialogs too"
					.to_owned(),
			));
		}
		(None, kind) => {
			return Err(Error::Configuration(format!(
				"say which app on {}: `--app`, or `application` in a document, with its name, id, \
				 or path{}. The commands after it are for the same app, also when they don't name it",
				kind.as_str(),
				if kind == TargetKind::Macos {
					""
				} else {
					", or `desktop` for the whole screen"
				}
			)));
		}
		(Some(application), _) => application.clone(),
	};

	let platform = match target.kind {
		TargetKind::IosSimulator | TargetKind::IosDevice => Platform::Ios,
		TargetKind::Android => Platform::Android,
		TargetKind::Macos => Platform::Macos,
		TargetKind::Windows => Platform::Windows,
		TargetKind::Linux => Platform::Linux,
		TargetKind::Web => unreachable!("web handled above"),
	};

	let (endpoint, tunnel) = if let Some(endpoint) = target.endpoint.clone() {
		(endpoint, None)
	} else if let Some(remote) = remote {
		let tunnel = remote::open_appium_tunnel(remote)?;
		let endpoint = tunnel.endpoint().to_owned();
		(endpoint, Some(tunnel))
	} else {
		let endpoint = std::env::var(APPIUM_ENDPOINT_VARIABLE)
			.ok()
			.unwrap_or_else(|| DEFAULT_APPIUM_ENDPOINT.to_owned());
		(endpoint, None)
	};

	let mut options = NativeOptions::new(endpoint.clone(), platform, application);
	options.device.clone_from(&target.device);
	options.capabilities = capabilities(target);

	options.startup_seconds = target.startup_seconds;
	options.command_seconds = target.command_seconds;
	options.wait_seconds = target.wait_seconds;
	options.artifacts.clone_from(&target.artifacts);
	let forwarded = remote.filter(|_| tunnel.is_some());
	let is_locked = appium::is_on_locked_mac(target, &endpoint);

	if is_locked {
		options.startup_seconds = options.startup_seconds.min(appium::LOCKED_STARTUP_SECONDS);
	}

	let tester = NativeTester::connect_to_running(options, appium::STARTING)
		.map_err(|error| appium::explain(error, &endpoint, target, forwarded, is_locked))?;
	Ok((Box::new(tester), tunnel))
}

/// The target's own capabilities, and what makes a session for a command or
/// two quick to open and to use.
fn capabilities(target: &Target) -> BTreeMap<String, Value> {
	let mut capabilities = BTreeMap::new();

	if matches!(
		target.kind,
		TargetKind::IosSimulator | TargetKind::IosDevice
	) {
		// Reading the device's log takes a second to start, and `logs` doesn't
		// need it.
		capabilities.insert("appium:skipLogCapture".to_owned(), Value::Bool(true));
		// The screen is looked at until it rests, so the driver needn't wait for
		// animations too.
		capabilities.insert(
			"appium:settings[animationCoolOffTimeout]".to_owned(),
			Value::from(0),
		);
	}

	if target.kind == TargetKind::Macos {
		// Every command is a session of its own. Without this each one starts the
		// app anew and quits it afterwards, and with it whatever wasn't saved.
		capabilities.insert("appium:noReset".to_owned(), Value::Bool(true));
	}

	capabilities.extend(target.capabilities.clone());
	capabilities
}

impl ControlDriver for NativeTester {
	fn tap(&self, locator: &Locator) -> Result<(), Error> {
		NativeTester::tap(self, &locator.native()?).map_err(Error::from)
	}

	fn enter_text(&self, locator: &Locator, text: &str) -> Result<(), Error> {
		NativeTester::enter_text(self, &locator.native()?, text).map_err(Error::from)
	}

	fn type_text(&self, text: &str) -> Result<(), Error> {
		NativeTester::input_type(self, text).map_err(Error::from)
	}

	fn replace_focused_text(&self, text: &str) -> Result<(), Error> {
		NativeTester::replace_focused_text(self, text).map_err(Error::from)
	}

	fn hold(&self, locator: &Locator, duration_ms: u64) -> Result<(), Error> {
		let element = NativeTester::find(self, &locator.native()?).map_err(Error::from)?;

		if is_mac(self) {
			let (x, y) = element_bounds(self, &element)?.center();
			return mouse::hold(self, Point { x, y }, duration_ms);
		}

		ControlDriver::perform_actions(
			self,
			&gestures::hold_element_actions(native_pointer_type(self), &element, duration_ms)?,
		)
	}

	fn element(&self, locator: &Locator) -> Result<String, Error> {
		NativeTester::find(self, &locator.native()?).map_err(Error::from)
	}

	fn drag(
		&self,
		start: &DragSpot,
		end: &DragSpot,
		hold_ms: u64,
		duration_ms: u64,
	) -> Result<(), Error> {
		let bounds = |spot: &DragSpot| match &spot.place {
			DragPlace::Bounds(bounds) => Ok(*bounds),
			DragPlace::Element(id) => element_bounds(self, id),
		};
		let (start, end) = drag::points(bounds(start)?, bounds(end)?, end.side);

		if is_mac(self) {
			return mouse::drag(self, start, end, hold_ms, duration_ms);
		}

		ControlDriver::perform_actions(
			self,
			&gestures::drag_actions(native_pointer_type(self), start, end, hold_ms, duration_ms)?,
		)
	}

	fn controls(&self, class: &str) -> Result<Vec<adjust::Control>, Error> {
		NativeTester::controls(self, class)?
			.into_iter()
			.map(|id| {
				Ok(adjust::Control {
					bounds: element_bounds(self, &id)?,
					value: self.control_value(&id)?,
					id,
				})
			})
			.collect()
	}

	fn set_control(&self, id: &str, value: &str) -> Result<(), Error> {
		NativeTester::set_value(self, id, value).map_err(Error::from)
	}

	fn control_value(&self, id: &str) -> Result<String, Error> {
		NativeTester::value(self, id).map_err(Error::from)
	}

	fn rotate(&self, orientation: Orientation) -> Result<(), Error> {
		NativeTester::rotate(self, orientation == Orientation::Landscape).map_err(Error::from)
	}

	fn expect_visible(&self, locator: &Locator) -> Result<(), Error> {
		NativeTester::expect_visible(self, &locator.native()?).map_err(Error::from)
	}

	fn expect_absent(&self, locator: &Locator) -> Result<(), Error> {
		NativeTester::expect_absent(self, &locator.native()?).map_err(Error::from)
	}

	fn expect_text(&self, locator: &Locator, text: &str) -> Result<(), Error> {
		NativeTester::expect_text(self, &locator.native()?, text).map_err(Error::from)
	}

	fn alert_text(&self) -> Result<String, Error> {
		NativeTester::alert_text(self).map_err(Error::from)
	}

	fn accept_alert(&self) -> Result<(), Error> {
		NativeTester::accept_alert(self).map_err(Error::from)
	}

	fn dismiss_alert(&self) -> Result<(), Error> {
		NativeTester::dismiss_alert(self).map_err(Error::from)
	}

	fn screenshot_png(&self) -> Result<Vec<u8>, Error> {
		Ok(NativeTester::screenshot(self)
			.map_err(Error::from)?
			.png()
			.to_vec())
	}

	fn source(&self) -> Result<String, Error> {
		NativeTester::source(self).map_err(Error::from)
	}

	fn screen_corner(&self) -> Result<(i64, i64), Error> {
		NativeTester::screen_corner(self).map_err(Error::from)
	}

	fn perform_actions(&self, sources: &Value) -> Result<(), Error> {
		NativeTester::perform_actions(self, sources).map_err(Error::from)
	}

	fn swipe(&self, start: Point, end: Point, duration_ms: Option<u64>) -> Result<(), Error> {
		let duration = duration_ms.unwrap_or(250);

		if is_mac(self) {
			return mouse::drag(self, start, end, 0, duration);
		}

		ControlDriver::perform_actions(
			self,
			&gestures::swipe_actions(native_pointer_type(self), start, end, duration),
		)
	}

	fn tap_at(&self, x: i64, y: i64) -> Result<(), Error> {
		if is_mac(self) {
			return mouse::click(self, x, y);
		}

		ControlDriver::perform_actions(
			self,
			&gestures::tap_actions_with(native_pointer_type(self), x, y)?,
		)
	}

	fn double_tap_at(&self, x: i64, y: i64) -> Result<(), Error> {
		if is_mac(self) {
			return mouse::double_click(self, x, y);
		}

		ControlDriver::perform_actions(
			self,
			&gestures::double_tap_actions(native_pointer_type(self), Point { x, y })?,
		)
	}

	fn long_press_at(&self, x: i64, y: i64, duration_ms: u64) -> Result<(), Error> {
		if is_mac(self) {
			return mouse::hold(self, Point { x, y }, duration_ms);
		}

		ControlDriver::perform_actions(
			self,
			&gestures::long_press_actions_with(native_pointer_type(self), x, y, duration_ms)?,
		)
	}

	fn pan(&self, start: Point, end: Point, duration_ms: u64) -> Result<(), Error> {
		if is_mac(self) {
			return mouse::drag(self, start, end, 0, duration_ms);
		}

		ControlDriver::perform_actions(
			self,
			&gestures::pan_actions_with(native_pointer_type(self), start, end, duration_ms)?,
		)
	}

	fn pinch(
		&self,
		x: i64,
		y: i64,
		start_span: i64,
		end_span: i64,
		duration_ms: u64,
	) -> Result<(), Error> {
		if is_mac(self) {
			return Err(Error::Configuration(
				"a mouse can't pinch; `cmd++` and `cmd+-` zoom in and out in most Mac apps"
					.to_owned(),
			));
		}

		ControlDriver::perform_actions(
			self,
			&gestures::pinch_actions_with(
				native_pointer_type(self),
				x,
				y,
				start_span,
				end_span,
				duration_ms,
			)?,
		)
	}

	fn execute(&self, script: &str, arguments: &Value) -> Result<Value, Error> {
		NativeTester::native_command(self, script, arguments).map_err(Error::from)
	}

	fn execute_unlogged(&self, script: &str, arguments: &Value) -> Result<Value, Error> {
		NativeTester::unlogged_command(self, script, arguments).map_err(Error::from)
	}

	fn close(self: Box<Self>, failure: Option<&Error>) -> Result<(), Error> {
		let tester = *self;

		let result = match failure {
			// The step error was already recorded; this run only asks the
			// session to retain its evidence and end. On a Mac that would be a
			// picture of everything a person has open.
			Some(_) if !is_mac(&tester) => {
				tester.finish::<()>(Err(crate::webdriver::Error::Assertion(
					"a control step failed; see the outcome".to_owned(),
				)))
			}
			_ => tester.finish::<()>(Ok(())),
		};

		match result {
			Ok(()) => Ok(()),
			// The Evidence wrapper around our placeholder is the expected
			// shape of a failure-path close; the real error was recorded.
			Err(crate::webdriver::Error::Evidence { .. }) if failure.is_some() => Ok(()),
			Err(error) => Err(Error::from(error)),
		}
	}
}

fn element_bounds(tester: &NativeTester, id: &str) -> Result<snapshot::Bounds, Error> {
	let [x, y, width, height] = tester.rect(id)?;

	Ok(snapshot::Bounds {
		x1: x,
		y1: y,
		x2: x + width,
		y2: y + height,
	})
}

fn is_mac(tester: &NativeTester) -> bool {
	tester.platform() == Platform::Macos
}

/// Mac2 is a mouse. Every other native driver takes touch.
fn native_pointer_type(tester: &NativeTester) -> &'static str {
	let kind = match tester.platform() {
		Platform::Macos => TargetKind::Macos,
		Platform::Ios => TargetKind::IosDevice,
		Platform::Android => TargetKind::Android,
		Platform::Windows => TargetKind::Windows,
		Platform::Linux => TargetKind::Linux,
	};

	gestures::session_pointer_type(kind)
}

impl ControlDriver for web::WebSession {
	fn tap(&self, locator: &Locator) -> Result<(), Error> {
		web::WebSession::tap(self, locator)
	}

	fn enter_text(&self, locator: &Locator, text: &str) -> Result<(), Error> {
		web::WebSession::enter_text(self, locator, text)
	}

	fn type_text(&self, text: &str) -> Result<(), Error> {
		web::WebSession::type_text(self, text)
	}

	fn replace_focused_text(&self, text: &str) -> Result<(), Error> {
		web::WebSession::replace_focused_text(self, text)
	}

	fn hold(&self, locator: &Locator, duration_ms: u64) -> Result<(), Error> {
		let element = web::WebSession::find(self, locator)?;
		web::WebSession::perform_actions(
			self,
			&gestures::hold_element_actions("mouse", &element, duration_ms)?,
		)
	}

	fn element(&self, locator: &Locator) -> Result<String, Error> {
		web::WebSession::find(self, locator)
	}

	fn drag(
		&self,
		start: &DragSpot,
		end: &DragSpot,
		hold_ms: u64,
		duration_ms: u64,
	) -> Result<(), Error> {
		web::WebSession::drag(self, start, end, hold_ms, duration_ms)
	}

	fn rotate(&self, _orientation: Orientation) -> Result<(), Error> {
		Err(Error::Configuration(
			"rotate turns phones and tablets, not browsers".to_owned(),
		))
	}

	fn expect_visible(&self, locator: &Locator) -> Result<(), Error> {
		web::WebSession::expect_visible(self, locator)
	}

	fn expect_absent(&self, locator: &Locator) -> Result<(), Error> {
		web::WebSession::expect_absent(self, locator)
	}

	fn expect_text(&self, locator: &Locator, text: &str) -> Result<(), Error> {
		web::WebSession::expect_text(self, locator, text)
	}

	fn alert_text(&self) -> Result<String, Error> {
		web::WebSession::alert_text(self)
	}

	fn accept_alert(&self) -> Result<(), Error> {
		web::WebSession::accept_alert(self)
	}

	fn dismiss_alert(&self) -> Result<(), Error> {
		web::WebSession::dismiss_alert(self)
	}

	fn screenshot_png(&self) -> Result<Vec<u8>, Error> {
		web::WebSession::screenshot_png(self)
	}

	fn source(&self) -> Result<String, Error> {
		web::WebSession::source(self)
	}

	fn perform_actions(&self, sources: &Value) -> Result<(), Error> {
		web::WebSession::perform_actions(self, sources)
	}

	fn execute(&self, script: &str, arguments: &Value) -> Result<Value, Error> {
		web::WebSession::execute(self, script, arguments)
	}

	fn close(self: Box<Self>, _failure: Option<&Error>) -> Result<(), Error> {
		let mut session = *self;
		session.close()?;
		Ok(())
	}
}

/// Cuts text on a character boundary so values stay valid strings.
fn truncate_chars(text: &str, limit: usize) -> String {
	if text.len() <= limit {
		return text.to_owned();
	}

	let mut end = limit;

	while !text.is_char_boundary(end) {
		end -= 1;
	}

	let mut cut = text[..end].to_owned();
	cut.push('…');
	cut
}

/// Runs one platform tool or fails with its output.
fn tool(command: &mut Command, timeout: Duration) -> Result<tools::ToolOutput, Error> {
	let output = tools::run(command, timeout)?;

	if !output.success() {
		return Err(Error::Tool {
			name: command.get_program().to_string_lossy().into_owned(),
			detail: output.failure(),
		});
	}

	Ok(output)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn web_targets_need_urls_and_native_targets_need_devices() {
		let mut document = Document {
			schema_version: SCHEMA_VERSION,
			target: Target {
				kind: TargetKind::Web,
				device: None,
				remote: None,
				application: None,
				url: None,
				browser: None,
				endpoint: None,
				capabilities: BTreeMap::new(),
				headless: true,
				startup_seconds: 300,
				command_seconds: 30,
				wait_seconds: 15,
				artifacts: PathBuf::from("target/leptoskit-control"),
			},
			steps: vec![],
		};
		assert!(
			document
				.validate()
				.unwrap_err()
				.to_string()
				.contains("require a url")
		);
		document.target.url = Some("https://example.com".to_owned());
		document.validate().unwrap();
		document.target.device = Some("x".to_owned());
		assert!(
			document
				.validate()
				.unwrap_err()
				.to_string()
				.contains("take no device")
		);
		document.target.device = None;
		document.target.kind = TargetKind::Android;

		document.target.url = None;
		// No step reaches the device, so boot-only documents need no serial.
		document.validate().unwrap();
		document.steps = vec![Step::DeviceScreenshot {
			label: "home".to_owned(),
		}];
		assert!(
			document
				.validate()
				.unwrap_err()
				.to_string()
				.contains("require a device id")
		);

		document.steps.push(Step::StartEmulator {
			avd: String::new(),
			android_runtime: None,
			port: None,
		});
		assert!(document.validate().is_err());

		document.steps.reverse();
		document.steps.insert(0, Step::Wait { milliseconds: 1 });
		document.validate().unwrap();

		document.target.kind = TargetKind::IosDevice;
		assert!(document.validate().is_err());

		document.target.kind = TargetKind::Android;
		document.target.device = Some("emulator-5554".to_owned());
		document.validate().unwrap();
	}

	#[test]
	fn validation_names_each_mistake() {
		let base = Document {
			schema_version: SCHEMA_VERSION,
			target: Target {
				kind: TargetKind::Web,
				device: None,
				remote: None,
				application: None,
				url: Some("https://example.com".to_owned()),
				browser: None,
				endpoint: None,
				capabilities: BTreeMap::new(),
				headless: true,
				startup_seconds: 300,
				command_seconds: 30,
				wait_seconds: 15,
				artifacts: PathBuf::from("target/leptoskit-control"),
			},
			steps: vec![],
		};
		let mut document = base.clone();
		document.target.kind = TargetKind::Android;
		document.target.url = None;
		document.target.device = Some("emulator-5554".to_owned());
		document.target.browser = Some(Browser::Chrome);
		assert!(
			document
				.validate()
				.unwrap_err()
				.to_string()
				.contains("belong to web targets")
		);
		document = base.clone();

		document.target.application = Some(Application::Desktop);
		assert!(
			document
				.validate()
				.unwrap_err()
				.to_string()
				.contains("take no device")
		);
		document = base.clone();
		document.target.wait_seconds = 0;
		assert!(
			document
				.validate()
				.unwrap_err()
				.to_string()
				.contains("between 1 and 3600")
		);
	}

	#[test]
	fn webdriver_errors_translate_losslessly() {
		let converted = Error::from(crate::webdriver::Error::Ambiguous {
			selector: "two".to_owned(),
			count: 2,
		});
		assert!(converted.to_string().contains("matched 2"));
		let converted = Error::from(crate::webdriver::Error::Driver {
			code: "no such alert".to_owned(),
			message: "nothing is up".to_owned(),
		});
		assert!(converted.to_string().contains("no such alert"));
		let converted = Error::from(crate::webdriver::Error::Evidence {
			directory: PathBuf::from("/tmp/here"),
			source: Box::new(crate::webdriver::Error::Timeout("wait".to_owned())),
		});
		assert!(converted.to_string().contains("/tmp/here"));
		let converted = Error::from(crate::webdriver::Error::Combined {
			primary: Box::new(crate::webdriver::Error::Timeout("first".to_owned())),
			secondary: Box::new(crate::webdriver::Error::Timeout("second".to_owned())),
		});
		assert!(converted.to_string().contains("additionally"));
	}

	#[test]
	fn native_locators_cover_every_strategy() {
		let all = [
			Locator::AccessibilityId("a".to_owned()),
			Locator::Text("b".to_owned()),
			Locator::Id("c".to_owned()),
			Locator::Xpath("//d".to_owned()),
		];

		for locator in all {
			assert!(locator.native().is_ok(), "{locator:?}");
		}
	}

	#[test]
	fn truncation_lands_on_character_boundaries() {
		// é is two bytes; cut inside it and the walker steps back to the edge.
		let text = "é".repeat(3);
		let cut = truncate_chars(&text, 3);
		assert_eq!(cut.chars().count(), 2, "one é survives, then the ellipsis");
		assert!(cut.ends_with('…'));
	}

	#[test]
	fn documents_parse_with_defaults_and_reject_unknown_fields() {
		let document: Document = serde_json::from_str(
			r##"{
				"schema_version": 1,
				"target": {
					"kind": "web",
					"url": "https://example.com",
					"browser": "firefox",
					"headless": false
				},
				"steps": [
					{"action": "tap", "locator": {"by": "text", "value": "Sign in"}},
					{"action": "enter_text", "locator": {"by": "css", "value": "#email"}, "text": "a@b.c"},
					{"action": "swipe", "start": {"x": 10, "y": 20}, "end": {"x": 10, "y": 200}},
					{"action": "device_screenshot", "label": "home"}
				]
			}"##,
		)
		.unwrap();
		assert_eq!(document.target.wait_seconds, 15);
		assert_eq!(document.target.browser, Some(Browser::Firefox));
		assert!(!document.target.headless);
		assert_eq!(document.steps.len(), 4);
		assert!(matches!(
			document.steps[2],
			Step::Swipe {
				duration_ms: None,
				..
			}
		));
		let unknown = serde_json::from_str::<Document>(
			r#"{"schema_version": 1, "target": {"kind": "web", "url": "x"}, "steps": [], "wat": 1}"#,
		);
		assert!(unknown.is_err());
	}

	#[test]
	fn css_locators_are_web_only() {
		assert!(Locator::Css("#a".to_owned()).native().is_err());
		assert!(Locator::Text("Go".to_owned()).native().is_ok());
	}

	#[test]
	fn web_locators_map_to_standard_strategies() {
		assert_eq!(
			Locator::Text("Sign in".to_owned()).web().unwrap(),
			crate::webdriver::Selector::new("xpath", "//*[text()='Sign in']")
		);
		assert_eq!(
			Locator::Id("email".to_owned()).web().unwrap(),
			crate::webdriver::Selector::new("xpath", "//*[@id='email']")
		);
		assert_eq!(
			Locator::Css("#email".to_owned()).web().unwrap(),
			crate::webdriver::Selector::new("css selector", "#email")
		);
		assert_eq!(
			Locator::AccessibilityId("send".to_owned()).web().unwrap(),
			crate::webdriver::Selector::new(
				"xpath",
				"//*[@aria-label='send' or @data-testid='send']"
			)
		);
		assert_eq!(
			Locator::Xpath("//a".to_owned()).web().unwrap(),
			crate::webdriver::Selector::new("xpath", "//a")
		);
		assert!(Locator::Ref("e1".to_owned()).web().is_err());
	}

	#[test]
	fn steps_may_leave_out_a_label_and_name_ends_like_the_command() {
		let steps: Vec<Step> = serde_json::from_str(
			r#"[
				{"action": "screenshot"},
				{"action": "swipe", "from": [437, 340], "to": [437, 60]}
			]"#,
		)
		.unwrap();

		assert!(matches!(&steps[0], Step::Screenshot { label } if label == "screenshot"));
		assert!(matches!(
			steps[1],
			Step::Swipe {
				start: Point { x: 437, y: 340 },
				end: Point { x: 437, y: 60 },
				duration_ms: None,
			}
		));
	}

	#[test]
	fn snapshot_ref_locator_and_four_device_steps_parse_and_validate() {
		let document: Document = serde_json::from_str(
			r#"{
				"schema_version": 1,
				"target": {
					"kind": "android",
					"device": "SM02E4060324957",
					"remote": "studio"
				},
				"steps": [
					{"action": "snapshot", "interactive": true, "depth": 3, "unchanged_since": "0123456789ab", "driver": false},
					{"action": "tap", "locator": {"by": "ref", "value": "e3"}},
					{"action": "enter_text", "locator": {"by": "ref", "value": "@e2"}, "text": "hello"},
					{"action": "wait", "milliseconds": 250},
					{"action": "open_url", "url": "https://example.com/?a=1&b=two"},
					{"action": "set_appearance", "mode": "dark"},
					{"action": "clear_app_data", "identifier": "dev.example.app"}
				]
			}"#,
		)
		.unwrap();
		document.validate().unwrap();
		assert_eq!(document.steps.len(), 7);
		assert_eq!(document.steps[0].action_name(), "snapshot");
		assert_eq!(document.steps[3].action_name(), "wait");
		assert_eq!(document.steps[4].action_name(), "open_url");
		assert_eq!(document.steps[5].action_name(), "set_appearance");
		assert_eq!(document.steps[6].action_name(), "clear_app_data");

		// Wait above 60_000 ms is rejected.
		let mut too_long = document.clone();
		too_long.steps = vec![Step::Wait {
			milliseconds: 60_001,
		}];
		assert!(
			too_long
				.validate()
				.unwrap_err()
				.to_string()
				.contains("60000")
		);

		// Expectations with ref locators are rejected with a helpful message.
		for step in [
			Step::ExpectVisible {
				locator: Locator::Ref("e1".to_owned()),
			},
			Step::ExpectAbsent {
				locator: Locator::Ref("e1".to_owned()),
			},
			Step::ExpectText {
				locator: Locator::Ref("e1".to_owned()),
				text: "Hi".to_owned(),
			},
		] {
			let mut bad = document.clone();
			bad.steps = vec![step];
			let err = bad.validate().unwrap_err().to_string();
			assert!(err.contains("`text` or `id`"), "{err}");
		}

		// Snapshot on unsupported kinds fails cleanly pointing at `source`.
		for kind in [TargetKind::Web, TargetKind::Windows, TargetKind::Linux] {
			let mut unsupported = Document {
				schema_version: SCHEMA_VERSION,
				target: Target {
					kind,
					device: None,
					remote: None,
					application: None,
					url: (kind == TargetKind::Web).then(|| "https://example.com".to_owned()),
					browser: None,
					endpoint: None,
					capabilities: BTreeMap::new(),
					headless: true,
					startup_seconds: 5,
					command_seconds: 5,
					wait_seconds: 5,
					artifacts: std::env::temp_dir().join("leptoskit-control-snapshot-unsupported"),
				},
				steps: vec![Step::Snapshot {
					interactive: false,
					depth: None,
					unchanged_since: None,
					driver: false,
				}],
			};
			let outcome = run(&unsupported);
			assert!(!outcome.passed);
			let err = outcome.error.as_deref().unwrap_or("");
			assert!(err.contains("source"), "{kind:?}: {err}");

			if let Some(dir) = outcome.artifacts {
				let _ = std::fs::remove_dir_all(dir);
			}

			unsupported.steps = vec![Step::Wait { milliseconds: 1 }];
			let waited = run(&unsupported);
			assert!(waited.passed, "{:?}", waited.error);

			if let Some(dir) = waited.artifacts {
				let _ = std::fs::remove_dir_all(dir);
			}
		}
	}

	#[test]
	fn text_truncates_on_character_boundaries() {
		let text = "é".repeat(6);
		let cut = truncate_chars(&text, 4);
		assert!(cut.chars().count() <= 5);
		assert!(cut.ends_with('…'));
		assert_eq!(truncate_chars("short", 100), "short");
	}

	#[test]
	fn remote_targets_reject_urls_unknown_names_and_adb_driver_without_endpoint() {
		let mut doc = Document {
			schema_version: SCHEMA_VERSION,
			target: Target {
				kind: TargetKind::Android,
				device: Some("SM02E4060324957".to_owned()),
				remote: Some("ssh://macbookpro".to_owned()),
				application: Some(Application::Identifier("dev.example.app".to_owned())),
				url: None,
				browser: None,
				endpoint: None,
				capabilities: BTreeMap::new(),
				headless: true,
				startup_seconds: 5,
				command_seconds: 5,
				wait_seconds: 5,
				artifacts: std::env::temp_dir().join("leptoskit-control-remote-tests"),
			},
			steps: vec![Step::AcceptAlert],
		};
		// URLs are rejected in target.remote.
		assert!(doc.validate().is_err());

		// Valid remote name passes validation, but fails run when not registered.
		doc.target.remote = Some("studio".to_owned());
		doc.validate().unwrap();
		let unknown = run_with_remotes(&doc, &[]);
		assert!(!unknown.passed);
		assert!(
			unknown
				.error
				.as_deref()
				.unwrap_or("")
				.contains("unknown remote"),
			"{:?}",
			unknown.error
		);

		// Driver step against an adb:// remote without explicit endpoint fails clearly.
		let adb_remote = remote::Remote::new("studio", "adb://192.168.1.5", None, vec![]).unwrap();
		let outcome = run_with_remotes(&doc, &[adb_remote]);
		assert!(!outcome.passed);
		assert!(
			outcome
				.error
				.as_deref()
				.unwrap_or("")
				.contains("explicit target.endpoint"),
			"{:?}",
			outcome.error
		);

		if let Some(dir) = outcome.artifacts {
			let _ = std::fs::remove_dir_all(dir);
		}
	}
}
