//! The `leptoskit device` section: what is attached (locally and on configured
//! remotes), and everything an agent can do to it.
//!
//! Every action command builds one control document, runs it, prints the
//! outcome as JSON, and exits non-zero when a step failed — so the same
//! command works for a human glancing at output and a machine parsing it.
//! `device run` is the escape hatch that takes a whole document, from a file
//! or standard input.

pub mod config;
pub mod remote;
pub mod scan;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Read;
use std::path::PathBuf;

use anyhow::Context;
use anyhow::Result;
use anyhow::bail;
use clap::Args;
use clap::Subcommand;
use clap::ValueEnum;
use leptoskit_testing::control::Appearance;
use leptoskit_testing::control::Browser;
use leptoskit_testing::control::DEFAULT_RECORD_SECONDS;
use leptoskit_testing::control::Direction;
use leptoskit_testing::control::Document;
use leptoskit_testing::control::DragEnd;
use leptoskit_testing::control::Injector;
use leptoskit_testing::control::Locator;
use leptoskit_testing::control::MAX_PRESSES;
use leptoskit_testing::control::MAX_RECORD_SECONDS;
use leptoskit_testing::control::Orientation;
use leptoskit_testing::control::Point;
use leptoskit_testing::control::SCHEMA_VERSION;
use leptoskit_testing::control::Step;
use leptoskit_testing::control::StepOutcome;
use leptoskit_testing::control::SuiteRequest;
use leptoskit_testing::control::Target;
use leptoskit_testing::control::TargetKind;
use leptoskit_testing::control::default_injector;
use leptoskit_testing::control::inventory;
use leptoskit_testing::control::remote::validate_name;
use leptoskit_testing::control::suite;
use leptoskit_testing::native::Application;
pub use remote::RemoteCommand;

/// The device commands, the ones used most first: an agent often reads only
/// the start of the help.
#[derive(Debug, Subcommand)]
pub enum DeviceCommand {
	/// Lists everything attached right now, locally and on configured remotes:
	/// simulators, phones, emulators, AVDs, desktops, and local browsers with
	/// installed drivers.
	List {
		/// Print the machine-readable inventory instead of a table.
		#[arg(long)]
		json: bool,
		/// List local devices only and skip configured remotes.
		#[arg(long, conflicts_with = "remotes")]
		local: bool,
		/// Limit remote discovery to these configured remote names (in addition
		/// to local devices). Repeatable.
		#[arg(long = "remote", value_name = "NAME")]
		remotes: Vec<String>,
	},
	/// Prints what is on the screen, with a ref (`@e1`, `@e2`, …) for every
	/// element that takes input. The other commands take those refs, as in
	/// `tap @e3`.
	Snapshot {
		#[command(flatten)]
		target: TargetArgs,
		/// Print only actionable elements.
		#[arg(long)]
		interactive: bool,
		/// Maximum kept tree depth.
		#[arg(long)]
		depth: Option<u32>,
		/// Return `unchanged hash=<hex>` without writing an artifact when the
		/// screen hash matches.
		#[arg(long)]
		unchanged_since: Option<String>,
		/// On Android, read through an Appium driver session instead of `adb`.
		#[arg(long)]
		driver: bool,
		/// Accepted because the other commands take it: a snapshot always shows
		/// the screen.
		#[arg(long, hide = true)]
		show: bool,
		/// Print the full JSON outcome instead of the snapshot text.
		#[arg(long)]
		json: bool,
	},
	/// Opens an installed app, or launches a desktop binary.
	#[command(visible_alias = "launch", alias = "open-app", alias = "open_app")]
	Open {
		#[command(flatten)]
		target: TargetArgs,
		#[command(flatten)]
		app: AppArgs,
		#[command(flatten)]
		then: ThenArgs,
	},
	/// Taps an element, or a point with `--at`.
	Tap {
		#[command(flatten)]
		target: TargetArgs,
		#[command(flatten)]
		locator: LocatorArgs,
		/// Tap this point, in the coordinates `snapshot` prints.
		#[arg(long, value_name = "X,Y", value_parser = point, allow_hyphen_values = true)]
		at: Option<Point>,
		#[command(flatten)]
		then: ThenArgs,
	},
	/// Taps an element twice in a row: a double click on a Mac or a web page,
	/// which opens a file or selects a word.
	#[command(visible_alias = "double-click", alias = "double_tap")]
	DoubleTap {
		#[command(flatten)]
		target: TargetArgs,
		#[command(flatten)]
		locator: LocatorArgs,
		/// Tap this point, in the coordinates `snapshot` prints.
		#[arg(long, value_name = "X,Y", value_parser = point, allow_hyphen_values = true)]
		at: Option<Point>,
		#[command(flatten)]
		then: ThenArgs,
	},
	/// Replaces the text of an input, or sets a slider (`70%`) or an iPhone's
	/// picker wheel (`15`).
	#[command(alias = "enter_text")]
	EnterText {
		#[command(flatten)]
		target: TargetArgs,
		#[command(flatten)]
		locator: LocatorArgs,
		#[command(flatten)]
		text: TextArgs,
		#[command(flatten)]
		then: ThenArgs,
	},
	/// Types after the text of whatever has focus.
	#[command(alias = "type_text", alias = "type")]
	TypeText {
		#[command(flatten)]
		target: TargetArgs,
		#[command(flatten)]
		text: TextArgs,
		#[command(flatten)]
		then: ThenArgs,
	},
	/// Presses a key: `enter`, `tab`, `escape`, `backspace`, an arrow such as
	/// `down`, a character, or a combination such as `cmd+a`.
	///
	/// On phones also their buttons: `home`, and on Android `back`, `recents`,
	/// `volume_up`, and `volume_down`.
	#[command(alias = "press_key", alias = "press")]
	PressKey {
		/// The key.
		key: String,
		/// Press it this often: `press-key shift+right --times 6`.
		#[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..=i64::from(MAX_PRESSES)))]
		times: Option<u32>,
		#[command(flatten)]
		target: TargetArgs,
		#[command(flatten)]
		then: ThenArgs,
	},
	/// Presses an element and keeps holding it: a long press, or on a Mac a
	/// right click.
	#[command(visible_alias = "long-press")]
	Hold {
		#[command(flatten)]
		target: TargetArgs,
		#[command(flatten)]
		locator: LocatorArgs,
		/// Hold this point, in the coordinates `snapshot` prints.
		#[arg(long, value_name = "X,Y", value_parser = point, allow_hyphen_values = true)]
		at: Option<Point>,
		/// How long to hold, in milliseconds; 600 when unset. On a Mac, the left
		/// button is held for that long, instead of a right click.
		#[arg(long, value_name = "MILLISECONDS")]
		duration: Option<u64>,
		#[command(flatten)]
		then: ThenArgs,
	},
	/// Scrolls the page to show more of it.
	Scroll {
		/// The part of the page to show: `down` shows what comes next.
		#[arg(value_enum, default_value = "down")]
		direction: DirectionArg,
		#[command(flatten)]
		target: TargetArgs,
		/// The list or area to scroll, as its ref from the last snapshot;
		/// otherwise the middle of the screen.
		#[arg(long, value_name = "REF")]
		within: Option<String>,
		/// How far to scroll, in screens.
		#[arg(long, default_value_t = 0.6)]
		pages: f64,
		#[command(flatten)]
		then: ThenArgs,
	},
	/// Scrolls until an element is on the screen. Part of its text is enough.
	#[command(alias = "scroll_to")]
	ScrollTo {
		#[command(flatten)]
		target: TargetArgs,
		#[command(flatten)]
		locator: LocatorArgs,
		/// Look only this way, instead of down to the end and then up.
		#[arg(long, value_enum)]
		direction: Option<DirectionArg>,
		#[command(flatten)]
		then: ThenArgs,
	},
	/// Picks something up and puts it down elsewhere: an app's icon, or a row
	/// of a list.
	#[command(aliases = ["drag-and-drop", "drag_and_drop"])]
	Drag {
		#[command(flatten)]
		target: TargetArgs,
		/// What to pick up and where to put it down, each a ref such as `@e3`,
		/// visible text, or a point such as `200,640`. A row that is dropped on
		/// another one can end up inside of it: to move it in its list, use
		/// `--before` or `--after`.
		#[arg(
			value_names = ["FROM", "TO"],
			num_args = 1..=2,
			value_parser = drag_end,
			required_unless_present = "from",
			conflicts_with = "from"
		)]
		ends: Vec<DragEnd>,
		/// What to pick up, instead of as an argument.
		#[arg(long, value_name = "FROM", value_parser = drag_end, allow_hyphen_values = true)]
		from: Option<DragEnd>,
		/// Where to put it down, instead of as an argument.
		#[arg(long, value_name = "TO", value_parser = drag_end, allow_hyphen_values = true)]
		to: Option<DragEnd>,
		/// Put it down between this row and the one above.
		#[arg(long, value_name = "ROW", value_parser = drag_row)]
		before: Option<Locator>,
		/// Put it down between this row and the one below.
		#[arg(long, value_name = "ROW", value_parser = drag_row)]
		after: Option<Locator>,
		/// How long the finger rests before it moves, in milliseconds.
		#[arg(long, value_name = "MILLISECONDS")]
		hold: Option<u64>,
		/// How long the move takes, in milliseconds.
		#[arg(long, value_name = "MILLISECONDS")]
		duration: Option<u64>,
		#[command(flatten)]
		then: ThenArgs,
	},
	/// Moves a finger from one point to another at once, as to turn a page.
	Swipe {
		#[command(flatten)]
		target: TargetArgs,
		/// Where the finger goes down and where it is lifted, in the
		/// coordinates `snapshot` prints.
		#[arg(
			value_names = ["X,Y", "X,Y"],
			num_args = 2,
			value_parser = point,
			required_unless_present_all = ["from", "to"],
			conflicts_with_all = ["from", "to"]
		)]
		points: Vec<Point>,
		/// Where the finger goes down, instead of as an argument.
		#[arg(long, value_name = "X,Y", value_parser = point, requires = "to", allow_hyphen_values = true)]
		from: Option<Point>,
		/// Where the finger is lifted, instead of as an argument.
		#[arg(long, value_name = "X,Y", value_parser = point, requires = "from", allow_hyphen_values = true)]
		to: Option<Point>,
		/// How long the drag takes, in milliseconds.
		#[arg(long, value_name = "MILLISECONDS")]
		duration: Option<u64>,
		#[command(flatten)]
		then: ThenArgs,
	},
	/// Goes back one page.
	Back {
		#[command(flatten)]
		target: TargetArgs,
		#[command(flatten)]
		then: ThenArgs,
	},
	/// Turns a phone or tablet upright or on its side.
	Rotate {
		/// How to hold it.
		#[arg(value_enum)]
		orientation: OrientationArg,
		#[command(flatten)]
		target: TargetArgs,
		#[command(flatten)]
		then: ThenArgs,
	},
	/// Runs several steps in one go, from a JSON file or standard input.
	#[command(after_help = RUN_HELP)]
	Run {
		/// The file's path, or `-` for standard input.
		#[arg(default_value = "-")]
		file: String,
		/// The same path as an option.
		#[arg(long, conflicts_with = "file", hide = true)]
		from: Option<String>,
		/// What the steps run on, instead of the file's own `target`.
		#[command(flatten)]
		target: TargetArgs,
	},
	/// Saves a screenshot: the device's whole screen, or the app's window
	/// when `--app` or `--url` names a session.
	Screenshot {
		#[command(flatten)]
		target: TargetArgs,
		/// Names the saved file.
		#[arg(long, default_value = "screenshot")]
		label: String,
		/// Save the picture here too, and print only this path.
		#[arg(value_name = "PATH", conflicts_with = "out")]
		path: Option<PathBuf>,
		/// The same as PATH.
		#[arg(long, short, alias = "output", value_name = "PATH")]
		out: Option<PathBuf>,
	},
	/// Records the screen of a local Android device or iOS simulator.
	Record {
		#[command(flatten)]
		target: TargetArgs,
		/// Save the recording here (.mp4 for Android, .mov for iOS).
		#[arg(value_name = "PATH")]
		path: PathBuf,
		/// Length of the recording in seconds, from 1 to 180.
		#[arg(
			long,
			default_value_t = DEFAULT_RECORD_SECONDS,
			value_parser = clap::value_parser!(u64).range(1..=MAX_RECORD_SECONDS)
		)]
		seconds: u64,
	},
	/// Lists the apps on an Android device, iOS simulator, or Mac, with their ids.
	Apps {
		#[command(flatten)]
		target: TargetArgs,
	},
	/// Opens a URL or deep link on an Android device, an iOS simulator, or a Mac.
	#[command(alias = "open_url")]
	OpenUrl {
		/// What to drive; inferred from `--device` when omitted.
		#[arg(long, value_enum)]
		kind: Option<DeviceKindArg>,
		/// The simulator UDID, device UDID, or adb serial.
		#[arg(long)]
		device: Option<String>,
		/// Configured remote machine name; omit to infer from `--device` or target locally.
		#[arg(long, conflicts_with = "local")]
		remote: Option<String>,
		/// Target this machine only and skip remote discovery.
		#[arg(long, conflicts_with = "remote")]
		local: bool,
		/// The app that opens it on a Mac, such as `Safari`, instead of the
		/// default browser.
		#[arg(long)]
		app: Option<String>,
		/// The URL to open.
		#[arg(value_name = "URL", required_unless_present = "url")]
		address: Option<String>,
		/// The same as an option.
		#[arg(long, conflicts_with = "address", hide = true)]
		url: Option<String>,
		#[command(flatten)]
		then: ThenArgs,
	},
	/// Launches an installed app by bundle id or package.
	#[command(alias = "start_app")]
	StartApp {
		#[command(flatten)]
		target: TargetArgs,
		#[command(flatten)]
		app: AppArgs,
		#[command(flatten)]
		then: ThenArgs,
	},
	/// Terminates an installed app.
	#[command(alias = "stop_app")]
	StopApp {
		#[command(flatten)]
		target: TargetArgs,
		#[command(flatten)]
		app: AppArgs,
	},
	/// Waits for exactly one visible control.
	#[command(alias = "expect_visible")]
	ExpectVisible {
		#[command(flatten)]
		target: TargetArgs,
		#[command(flatten)]
		locator: LocatorArgs,
	},
	/// Waits for a control's exact visible text.
	#[command(alias = "expect_text")]
	ExpectText {
		#[command(flatten)]
		target: TargetArgs,
		#[command(flatten)]
		locator: LocatorArgs,
		#[command(flatten)]
		text: TextArgs,
	},
	/// Sets light or dark appearance on an Android device or iOS simulator.
	Appearance {
		#[command(flatten)]
		target: TargetArgs,
		/// The colours to show.
		#[arg(value_enum, value_name = "MODE", required_unless_present = "mode")]
		colors: Option<AppearanceArg>,
		/// The same as an option.
		#[arg(long, value_enum, conflicts_with = "colors", hide = true)]
		mode: Option<AppearanceArg>,
	},
	/// Installs an app package, or checks that a desktop path exists.
	Install {
		#[command(flatten)]
		target: TargetArgs,
		/// The `.apk`, `.ipa`, `.app`, or desktop path.
		#[arg(value_name = "PATH", required_unless_present = "path")]
		package: Option<String>,
		/// The same as an option.
		#[arg(long, conflicts_with = "package", hide = true)]
		path: Option<String>,
	},
	/// Clears an installed Android app's stored data (`pm clear`).
	ClearAppData {
		#[command(flatten)]
		target: TargetArgs,
		#[command(flatten)]
		app: AppArgs,
	},
	/// Reads recent system logs.
	Logs {
		#[command(flatten)]
		target: TargetArgs,
		/// The most recent lines to keep; 500 when unset.
		#[arg(long)]
		tail: Option<u64>,
	},
	/// Reads the accessibility tree or page source.
	Source {
		#[command(flatten)]
		target: TargetArgs,
	},
	/// Boots Android, a named AVD, or an iOS simulator.
	Boot {
		/// Omit for local Android, or name a simulator UDID or AVD from `device list`.
		id: Option<String>,
		/// Select apksim or the Android Emulator for a local Android launch.
		#[arg(long, value_name = "apksim|emulator")]
		android_runtime: Option<leptoskit_testing::control::apksim::Runtime>,
		/// Show the window on the host that starts the simulator or emulator.
		#[arg(long)]
		headful: bool,
		/// Configured remote machine name; inferred from the device id when omitted.
		#[arg(long, conflicts_with = "local")]
		remote: Option<String>,
		/// Target this machine only and skip remote discovery.
		#[arg(long, conflicts_with = "remote")]
		local: bool,
	},
	/// Shuts a simulator down, or stops the emulator behind a serial.
	Shutdown {
		/// The simulator UDID or `emulator-PORT` serial.
		id: String,
		/// Configured remote machine name; inferred from the device id when omitted.
		#[arg(long, conflicts_with = "local")]
		remote: Option<String>,
		/// Target this machine only and skip remote discovery.
		#[arg(long, conflicts_with = "remote")]
		local: bool,
	},
	/// Manages configured remote machines (`ssh://` or `adb://`).
	Remote {
		#[command(subcommand)]
		command: RemoteCommand,
	},
	/// Installs, opens, and runs tap, long press, pan, and pinch where the
	/// target can inject them.
	Sanity {
		#[command(flatten)]
		target: TargetArgs,
		/// A package to install before the app is opened.
		#[arg(long)]
		path: Option<String>,
		/// Drive gestures through a UI session. Phones and Linux can pinch.
		#[arg(long, conflicts_with = "pointer")]
		driver: bool,
		/// Drive Linux with `xdotool`. Pinch is omitted.
		#[arg(long, conflicts_with = "driver")]
		pointer: bool,
	},
}

/// The loop that whoever drives a device repeats, above the list of commands.
pub const HELP: &str = "\
Controls any app on simulators, emulators, phones, and desktops, and websites.

Read the screen, act on what it lists, and read it again:

  lk device list
  lk device open \"Settings\" --device <ID> --show
  lk device snapshot --device <ID>
  lk device tap @e3 --device <ID> --show
  lk device enter-text \"Email\" \"ada@example.com\" --device <ID> --show

`@e3` is a ref from the last snapshot; visible text works too. `--show` prints
the screen after the action. A website takes `--url` in place of `--device`.

`lk skill show device-control` has more.";

/// The help below `device run`.
const RUN_HELP: &str = "\
Example, with the target as options:

  lk device run --device <ID> --app com.example.app steps.json

where steps.json holds the steps, which stop at the first failure:

  [
    {\"action\": \"tap\", \"locator\": \"Sign in\"},
    {\"action\": \"enter_text\", \"locator\": \"@e4\", \"text\": \"ada@example.com\"},
    {\"action\": \"press_key\", \"key\": \"enter\"},
    {\"action\": \"expect_visible\", \"locator\": \"Welcome\"},
    {\"action\": \"snapshot\"}
  ]

A locator is \"@e4\" for a ref from the last snapshot, any other string for
visible text, or {\"by\": \"id\", \"value\": \"email\"} (also accessibility_id, css,
xpath). The other actions: double_tap, hold, type_text, scroll, scroll_to, back,
swipe, drag, rotate, tap_point, double_tap_point, long_press, pan, pinch, wait,
expect_absent, expect_text, screenshot, source, start_app, stop_app, open_app,
install_app, open_url, set_appearance, list_apps, clear_app_data, logs. A file
can name its own target, as in
{\"target\": {\"kind\": \"android\", \"device\": \"<ID>\"}, \"steps\": [...]}.
Every field: https://leptoskit.dev/schemas/control.schema.json";

/// Which element a command acts on: one of these, at most.
#[derive(Debug, Default, Args)]
#[group(multiple = false)]
pub struct LocatorArgs {
	/// The element: `@e3` for a ref from the last snapshot, or its visible
	/// text, such as `Save`.
	pub element: Option<String>,
	/// Accessibility identifier, `AutomationId`, content description, or on
	/// the web `aria-label`/`data-testid`.
	#[arg(long)]
	pub locator_accessibility_id: Option<String>,
	/// Visible text or accessible name.
	#[arg(long)]
	pub locator_text: Option<String>,
	/// Native resource or HTML element id.
	#[arg(long)]
	pub locator_id: Option<String>,
	/// A CSS selector; web targets only.
	#[arg(long)]
	pub locator_css: Option<String>,
	/// An explicit `XPath` into the native tree or the DOM.
	#[arg(long)]
	pub locator_xpath: Option<String>,
	/// A ref from the last snapshot, `@e3` or `e3`.
	#[arg(long)]
	pub locator_ref: Option<String>,
}

impl LocatorArgs {
	fn given(&self) -> Option<Locator> {
		type Strategy = fn(String) -> Locator;

		let strategies: [(&Option<String>, Strategy); 6] = [
			(&self.locator_accessibility_id, Locator::AccessibilityId),
			(&self.locator_text, Locator::Text),
			(&self.locator_id, Locator::Id),
			(&self.locator_css, Locator::Css),
			(&self.locator_xpath, Locator::Xpath),
			(&self.locator_ref, Locator::Ref),
		];
		self.element
			.as_deref()
			.map(Locator::from_short)
			.or_else(|| {
				strategies
					.into_iter()
					.find_map(|(value, strategy)| value.clone().map(strategy))
			})
	}

	fn locator(&self) -> Result<Locator> {
		self.given().context(
			"say which element: `@e3` for a ref from the last snapshot, or its visible text",
		)
	}

	/// The element, or the point given instead of one.
	fn or_point(&self, at: Option<Point>) -> Result<Place> {
		match (self.given(), at) {
			(Some(_), Some(_)) => bail!("pass an element or --at, not both"),
			(Some(locator), None) => Ok(Place::Element(locator)),
			(None, Some(point)) => Ok(Place::Point(point)),
			(None, None) => bail!(
				"say where: `@e3` for a ref from the last snapshot, a visible text, or a point \
				 with --at X,Y"
			),
		}
	}
}

/// Where a finger goes down.
enum Place {
	Element(Locator),
	Point(Point),
}

/// Reads `X,Y`.
fn point(text: &str) -> Result<Point, String> {
	text.split_once(',')
		.and_then(|(x, y)| {
			Some(Point {
				x: x.trim().parse().ok()?,
				y: y.trim().parse().ok()?,
			})
		})
		.ok_or_else(|| "a point is two whole numbers, such as 200,640".to_owned())
}

/// An end of a drag. Every text is one: what is no ref and no point is a name.
#[allow(clippy::unnecessary_wraps)] // clap wants a parser that can fail
fn drag_end(text: &str) -> Result<DragEnd, String> {
	Ok(DragEnd::from_short(text))
}

/// The row beside which a drag ends.
#[allow(clippy::unnecessary_wraps)] // clap wants a parser that can fail
fn drag_row(text: &str) -> Result<Locator, String> {
	Ok(Locator::from_short(text))
}

/// What an action prints afterwards.
#[derive(Debug, Default, Args)]
pub struct ThenArgs {
	/// Print the screen afterwards, as `snapshot` does, instead of the JSON
	/// outcome.
	// Not `--snapshot`: at the end of any command that prints the command's own
	// description.
	#[arg(long)]
	pub show: bool,
}

/// The target every action command shares.
#[derive(Debug, Args)]
pub struct TargetArgs {
	/// What to drive; inferred from `--device` or `--url` when omitted.
	#[arg(long, value_enum)]
	pub kind: Option<DeviceKindArg>,
	/// The simulator UDID, device UDID, or adb serial.
	#[arg(long)]
	pub device: Option<String>,
	/// Configured remote machine name; omit to infer from `--device` or target locally.
	#[arg(long, conflicts_with = "local")]
	pub remote: Option<String>,
	/// Target this machine only and skip remote discovery.
	#[arg(long, conflicts_with = "remote")]
	pub local: bool,
	/// The app a session launches or attaches to: its name, bundle id or
	/// package, a path containing a separator, or `desktop` for the whole
	/// Windows or Linux screen.
	#[arg(long)]
	pub app: Option<String>,
	/// The page a web target opens; implies `--kind web`.
	#[arg(long)]
	pub url: Option<String>,
	/// The browser a web target uses.
	#[arg(long, value_enum)]
	pub browser: Option<BrowserArg>,
	/// A W3C endpoint instead of the default: the Appium server, or a remote
	/// browser driver that is then not spawned locally.
	#[arg(long)]
	pub endpoint: Option<String>,
	/// Show the window when starting a browser, simulator or emulator.
	#[arg(long)]
	pub headful: bool,
	/// How long to wait for an element to appear: 15 seconds in a check, 5 in
	/// an action.
	#[arg(long, value_name = "SECONDS")]
	pub wait: Option<u64>,
}

/// Words given as an argument, or after `--text`.
#[derive(Args, Clone, Debug, Default)]
pub struct TextArgs {
	/// The text. A newline in it presses Enter when it is typed.
	#[arg(value_name = "TEXT")]
	pub words: Option<String>,
	/// The text as an option, for one that starts with a dash.
	#[arg(long, conflicts_with = "words", allow_hyphen_values = true)]
	pub text: Option<String>,
}

impl TextArgs {
	fn given(self) -> Result<String> {
		self.words
			.or(self.text)
			.context("say which text, as in `enter-text @e3 \"Ada\"` or `type-text \"Ada\"`")
	}
}

/// An app given as an argument, after `--identifier`, or by `--app`.
#[derive(Args, Clone, Debug, Default)]
pub struct AppArgs {
	/// The app's name, such as `Settings`, its bundle id or package, or a path.
	/// Defaults to `--app`.
	#[arg(value_name = "APP")]
	pub name: Option<String>,
	/// The same as an option.
	#[arg(long, conflicts_with = "name", hide = true)]
	pub identifier: Option<String>,
}

impl AppArgs {
	fn given(self, target: &TargetArgs) -> Result<String> {
		self.name
			.or(self.identifier)
			.or_else(|| target.app.clone())
			.context("say which app, such as `Settings` or `com.apple.Preferences`")
	}
}

/// The wait of a single action. Whoever sends one has usually just seen the
/// screen, so a name that isn't on it is wrong rather than late.
const ACTION_WAIT_SECONDS: u64 = 5;

/// The CLI mirror of [`TargetKind`], named for humans.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum DeviceKindArg {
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

impl From<DeviceKindArg> for TargetKind {
	fn from(kind: DeviceKindArg) -> Self {
		match kind {
			DeviceKindArg::IosSimulator => Self::IosSimulator,
			DeviceKindArg::IosDevice => Self::IosDevice,
			DeviceKindArg::Android => Self::Android,
			DeviceKindArg::Macos => Self::Macos,
			DeviceKindArg::Windows => Self::Windows,
			DeviceKindArg::Linux => Self::Linux,
			DeviceKindArg::Web => Self::Web,
		}
	}
}

/// The CLI mirror of [`Appearance`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum AppearanceArg {
	/// Light appearance.
	Light,
	/// Dark appearance.
	Dark,
}

impl From<AppearanceArg> for Appearance {
	fn from(mode: AppearanceArg) -> Self {
		match mode {
			AppearanceArg::Light => Self::Light,
			AppearanceArg::Dark => Self::Dark,
		}
	}
}

/// The CLI mirror of [`Direction`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum DirectionArg {
	/// Towards the start.
	Up,
	/// Towards the end.
	Down,
	/// Towards what is left of the screen.
	Left,
	/// Towards what is right of the screen.
	Right,
}

impl From<DirectionArg> for Direction {
	fn from(direction: DirectionArg) -> Self {
		match direction {
			DirectionArg::Up => Self::Up,
			DirectionArg::Down => Self::Down,
			DirectionArg::Left => Self::Left,
			DirectionArg::Right => Self::Right,
		}
	}
}

/// The CLI mirror of [`Orientation`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum OrientationArg {
	/// Upright.
	Portrait,
	/// On its side.
	Landscape,
}

impl From<OrientationArg> for Orientation {
	fn from(orientation: OrientationArg) -> Self {
		match orientation {
			OrientationArg::Portrait => Self::Portrait,
			OrientationArg::Landscape => Self::Landscape,
		}
	}
}

/// The CLI mirror of [`Browser`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum BrowserArg {
	/// Chrome through chromedriver.
	Chrome,
	/// Firefox through geckodriver.
	Firefox,
	/// Safari through the macOS safaridriver.
	Safari,
}

impl From<BrowserArg> for Browser {
	fn from(browser: BrowserArg) -> Self {
		match browser {
			BrowserArg::Chrome => Self::Chrome,
			BrowserArg::Firefox => Self::Firefox,
			BrowserArg::Safari => Self::Safari,
		}
	}
}

impl TargetArgs {
	/// Builds the document target, inferring the kind (and remote, when
	/// unambiguous) from the inventory when only a device id is given.
	pub fn resolve(&self) -> Result<Target> {
		if self.needs_inventory() {
			let id = self.device.as_deref();
			let listed = discover_for_lookup(id, self.local, self.remote.as_deref())?;
			self.resolve_with(&listed)
		} else {
			self.resolve_with(&inventory::Inventory::empty())
		}
	}

	/// Whether resolving needs the device listing: only a bare `--device`
	/// without `--kind` or `--url` does. Passing `--remote` and `--kind`
	/// explicitly skips remote discovery completely.
	pub fn needs_inventory(&self) -> bool {
		self.url.is_none() && self.kind.is_none() && self.device.is_some()
	}

	/// [`Self::resolve`] against a given inventory, for callers that already
	/// listed the devices.
	pub fn resolve_with(&self, inventory: &inventory::Inventory) -> Result<Target> {
		if self.local && self.remote.is_some() {
			bail!("--local cannot be combined with --remote");
		}

		if let Some(name) = self.remote.as_deref() {
			validate_name(name)?;
		}
		let (kind, remote) = if self.url.is_some() {
			if self.remote.is_some() {
				bail!(
					"web targets do not use --remote; pass --endpoint for a remote browser driver"
				);
			}

			(TargetKind::Web, None)
		} else if let Some(kind) = self.kind {
			(
				kind.into(),
				if self.local {
					None
				} else {
					self.remote.clone()
				},
			)
		} else if let Some(device) = &self.device {
			let entry = find_unique_device(device, self.local, self.remote.as_deref(), inventory)?;
			let kind = inventory.target_kind(entry).with_context(|| {
				format!(
					"cannot tell what {device:?} is; pass --kind or pick from `{} device list`",
					crate::cli::invoked_name()
				)
			})?;

			(kind, entry.remote.clone())
		} else {
			bail!(
				"pass --device, --url, or --kind; `{} device list` shows every target",
				crate::cli::invoked_name()
			);
		};

		Ok(Target {
			kind,
			device: self.device.clone(),
			remote,
			application: self.app.as_deref().map(Application::from_short),
			url: self.url.clone(),
			browser: self.browser.map(Into::into),
			endpoint: self.endpoint.clone(),
			capabilities: BTreeMap::default(),
			headless: !self.headful,
			startup_seconds: 300,
			command_seconds: 30,
			wait_seconds: self.wait.unwrap_or(15),
			artifacts: PathBuf::from("target/leptoskit-control"),
		})
	}
}

/// Lists local and/or configured remotes according to `--local` / `--remote`.
pub fn list_inventory(local_only: bool, remote_names: &[String]) -> Result<inventory::Inventory> {
	if local_only {
		return Ok(inventory::list());
	}

	let configured = config::load_remotes()?;
	let selected = if remote_names.is_empty() {
		configured
	} else {
		config::select_remotes(&configured, remote_names)?
	};

	Ok(inventory::list_with_remotes(true, &selected))
}

/// Lists what it takes to tell what the device `id` is.
fn discover_for_lookup(
	id: Option<&str>,
	local_only: bool,
	remote_filter: Option<&str>,
) -> Result<inventory::Inventory> {
	let here = || id.map_or_else(inventory::list, inventory::find);

	if local_only {
		return Ok(here());
	}

	let configured = config::load_remotes()?;

	if configured.is_empty() && remote_filter.is_none() {
		return Ok(here());
	}

	if let Some(name) = remote_filter {
		let selected = config::select_remotes(&configured, &[name.to_owned()])?;

		return Ok(inventory::list_with_remotes(false, &selected));
	}

	Ok(inventory::list_with_remotes(true, &configured))
}

/// Formats `inventory` as a human-readable table sized to the widest cell in
/// each column, adding a `REMOTE` column only when at least one remote device
/// is present and listing unreachable remotes with their reason after the table.
pub fn format_inventory_table(inventory: &inventory::Inventory) -> String {
	let mut out = String::new();
	let has_remote_device = inventory
		.devices
		.iter()
		.any(|device| device.remote.is_some());

	let rows: Vec<[String; 5]> = inventory
		.devices
		.iter()
		.map(|device| {
			[
				device.id.clone(),
				device.kind.to_string(),
				device.state.clone(),
				device.remote.as_deref().unwrap_or("local").to_owned(),
				device.name.clone(),
			]
		})
		.collect();

	let id_w = column_width("ID", rows.iter().map(|row| row[0].as_str()));
	let kind_w = column_width("KIND", rows.iter().map(|row| row[1].as_str()));
	let state_w = column_width("STATE", rows.iter().map(|row| row[2].as_str()));

	if has_remote_device {
		let remote_w = column_width("REMOTE", rows.iter().map(|row| row[3].as_str()));
		let _ = writeln!(
			out,
			"{:<id_w$}  {:<kind_w$}  {:<state_w$}  {:<remote_w$}  NAME",
			"ID", "KIND", "STATE", "REMOTE"
		);

		for row in &rows {
			let _ = writeln!(
				out,
				"{:<id_w$}  {:<kind_w$}  {:<state_w$}  {:<remote_w$}  {}",
				row[0], row[1], row[2], row[3], row[4]
			);
		}
	} else {
		let _ = writeln!(
			out,
			"{:<id_w$}  {:<kind_w$}  {:<state_w$}  NAME",
			"ID", "KIND", "STATE"
		);

		for row in &rows {
			let _ = writeln!(
				out,
				"{:<id_w$}  {:<kind_w$}  {:<state_w$}  {}",
				row[0], row[1], row[2], row[4]
			);
		}
	}

	if inventory
		.devices
		.iter()
		.any(|device| device.kind == inventory::DeviceKind::Host)
	{
		let _ = writeln!(
			out,
			"\nOn a `host`, which is a computer, name the app too: `--device host --app TextEdit`"
		);
	}

	let degraded: Vec<&inventory::RemoteStatus> = inventory
		.remotes
		.iter()
		.filter(|status| !status.is_complete())
		.collect();

	if !degraded.is_empty() {
		let _ = writeln!(out);

		for status in degraded {
			if status.reachable {
				let _ = writeln!(
					out,
					"remote {:?} ({}): incomplete — {}",
					status.name,
					status.url,
					status.incomplete.join("; ")
				);
			} else {
				let reason = status.error.as_deref().unwrap_or("unreachable");

				let _ = writeln!(
					out,
					"remote {:?} ({}): unreachable — {reason}",
					status.name, status.url
				);
			}
		}
	}

	out
}

fn column_width<'a>(header: &str, values: impl Iterator<Item = &'a str>) -> usize {
	values
		.map(|value| value.chars().count())
		.fold(header.chars().count(), usize::max)
}

/// Dispatches the device commands.
pub fn run(command: DeviceCommand) -> Result<()> {
	match command {
		DeviceCommand::List {
			json,
			local,
			remotes,
		} => {
			let inventory = list_inventory(local, &remotes)?;
			if json {
				println!("{}", serde_json::to_string_pretty(&inventory)?);
			} else {
				print!("{}", format_inventory_table(&inventory));
			}

			Ok(())
		}
		DeviceCommand::Remote { command } => remote::run(command),
		command @ DeviceCommand::Sanity { .. } => execute_sanity(command),
		command @ (DeviceCommand::Snapshot { json: false, .. } | DeviceCommand::Apps { .. }) => {
			print_screen(&document(command)?)
		}
		command => {
			let destination = match &command {
				DeviceCommand::Record { path, .. }
				| DeviceCommand::Screenshot {
					path: Some(path), ..
				}
				| DeviceCommand::Screenshot {
					out: Some(path), ..
				} => Some(path.clone()),
				_ => None,
			};

			let shows_screen = shows_screen(&command);
			let built = document(command)?;

			match destination {
				Some(path) => save_capture(&built, &path),
				None if shows_screen => print_screen(&built),
				None => execute(&built),
			}
		}
	}
}

/// Whether an action was asked to print the screen afterwards.
fn shows_screen(command: &DeviceCommand) -> bool {
	match command {
		DeviceCommand::Tap { then, .. }
		| DeviceCommand::DoubleTap { then, .. }
		| DeviceCommand::Hold { then, .. }
		| DeviceCommand::EnterText { then, .. }
		| DeviceCommand::TypeText { then, .. }
		| DeviceCommand::PressKey { then, .. }
		| DeviceCommand::Scroll { then, .. }
		| DeviceCommand::ScrollTo { then, .. }
		| DeviceCommand::Drag { then, .. }
		| DeviceCommand::Swipe { then, .. }
		| DeviceCommand::Back { then, .. }
		| DeviceCommand::Rotate { then, .. }
		| DeviceCommand::OpenUrl { then, .. }
		| DeviceCommand::StartApp { then, .. }
		| DeviceCommand::Open { then, .. } => then.show,
		_ => false,
	}
}

/// Keeps the control artifact and prints just the requested destination.
fn save_capture(built: &Document, out: &std::path::Path) -> Result<()> {
	let recording = if matches!(built.steps.first(), Some(Step::DeviceRecord { .. })) {
		built.validate()?;
		let extension = if built.target.kind == TargetKind::Android {
			"mp4"
		} else {
			"mov"
		};

		if !out
			.extension()
			.is_some_and(|ext| ext.eq_ignore_ascii_case(extension))
		{
			bail!("recording this device needs a .{extension} output path");
		}

		// Check the directory before recording. Publish only a complete copy,
		// even if the output disk fills up.
		Some(tempfile::NamedTempFile::new_in(
			out.parent().context("missing output directory")?,
		)?)
	} else {
		None
	};

	let outcome = leptoskit_testing::control::run_with_remotes(built, &config::load_remotes()?);

	let Some(artifact) = outcome
		.steps
		.first()
		.and_then(|step| step.artifact.as_ref())
		.filter(|_| outcome.passed)
	else {
		bail!("{}", outcome.error.as_deref().unwrap_or("no capture"));
	};

	if let Some(mut file) = recording {
		std::io::copy(&mut std::fs::File::open(artifact)?, &mut file)?;
		file.persist(out)
			.with_context(|| format!("writing {}", out.display()))?;
	} else {
		std::fs::copy(artifact, out).with_context(|| format!("writing {}", out.display()))?;
	}

	println!("{}", out.display());

	if let Some(place) = outcome.steps.first().and_then(StepOutcome::text) {
		eprintln!("The picture {place}.");
	}

	Ok(())
}

/// Runs a document that ends in a snapshot, and prints what its steps said:
/// what an action touched, and then the screen.
fn print_screen(document: &Document) -> Result<()> {
	let configured = config::load_remotes()?;
	let outcome = leptoskit_testing::control::run_with_remotes(document, &configured);

	for text in outcome.steps.iter().filter_map(StepOutcome::text) {
		println!("{text}");
	}

	if !outcome.passed {
		eprintln!("{}", outcome.error.as_deref().unwrap_or("the step failed"));
		std::process::exit(1);
	}

	Ok(())
}

/// Prints the sanity suite's coverage beside the step outcome, as one JSON
/// document.
fn execute_sanity(command: DeviceCommand) -> Result<()> {
	let DeviceCommand::Sanity {
		target,
		path,
		driver,
		pointer,
	} = command
	else {
		unreachable!("only the sanity command");
	};
	let listed = if target.needs_inventory() {
		discover_for_lookup(
			target.device.as_deref(),
			target.local,
			target.remote.as_deref(),
		)?
	} else {
		inventory::Inventory::empty()
	};

	let built = sanity_suite(&target, path.as_deref(), driver, pointer, &listed)?;

	let configured = config::load_remotes()?;
	let outcome = leptoskit_testing::control::run_with_remotes(&built.document, &configured);
	let mut report = serde_json::to_value(&outcome)?;
	report["gestures"] = serde_json::to_value(&built.gestures)?;
	report["omitted"] = serde_json::to_value(&built.omitted)?;
	report["arena"] = serde_json::Value::Bool(built.arena);
	report["notes"] = serde_json::to_value(&built.notes)?;
	println!("{}", serde_json::to_string_pretty(&report)?);

	if !outcome.passed {
		std::process::exit(1);
	}

	Ok(())
}

/// The document one action command stands for, built without running it, so
/// the command surface itself stays testable without devices attached.
pub fn document(command: DeviceCommand) -> Result<Document> {
	let inventory = if needs_inventory(&command) {
		discover_for_lookup(
			command_device(&command),
			command_local_only(&command),
			command_remote_filter(&command),
		)?
	} else {
		inventory::Inventory::empty()
	};

	document_with(command, &inventory)
}

/// The target options of the commands that share them.
fn target_args(command: &DeviceCommand) -> Option<&TargetArgs> {
	match command {
		DeviceCommand::Screenshot { target, .. }
		| DeviceCommand::Record { target, .. }
		| DeviceCommand::Tap { target, .. }
		| DeviceCommand::DoubleTap { target, .. }
		| DeviceCommand::Hold { target, .. }
		| DeviceCommand::EnterText { target, .. }
		| DeviceCommand::TypeText { target, .. }
		| DeviceCommand::PressKey { target, .. }
		| DeviceCommand::Scroll { target, .. }
		| DeviceCommand::ScrollTo { target, .. }
		| DeviceCommand::Drag { target, .. }
		| DeviceCommand::Swipe { target, .. }
		| DeviceCommand::Back { target, .. }
		| DeviceCommand::Rotate { target, .. }
		| DeviceCommand::ExpectVisible { target, .. }
		| DeviceCommand::ExpectText { target, .. }
		| DeviceCommand::Source { target }
		| DeviceCommand::Apps { target }
		| DeviceCommand::Snapshot { target, .. }
		| DeviceCommand::Appearance { target, .. }
		| DeviceCommand::ClearAppData { target, .. }
		| DeviceCommand::StartApp { target, .. }
		| DeviceCommand::StopApp { target, .. }
		| DeviceCommand::Logs { target, .. }
		| DeviceCommand::Install { target, .. }
		| DeviceCommand::Open { target, .. }
		| DeviceCommand::Run { target, .. }
		| DeviceCommand::Sanity { target, .. } => Some(target),
		DeviceCommand::List { .. }
		| DeviceCommand::Remote { .. }
		| DeviceCommand::Boot { .. }
		| DeviceCommand::Shutdown { .. }
		| DeviceCommand::OpenUrl { .. } => None,
	}
}

fn command_device(command: &DeviceCommand) -> Option<&str> {
	match command {
		DeviceCommand::Boot { id, .. } => id.as_deref(),
		DeviceCommand::Shutdown { id, .. } => Some(id),
		DeviceCommand::OpenUrl { device, .. } => device.as_deref(),
		other => target_args(other).and_then(|target| target.device.as_deref()),
	}
}

fn command_local_only(command: &DeviceCommand) -> bool {
	match command {
		DeviceCommand::Boot { local, .. }
		| DeviceCommand::Shutdown { local, .. }
		| DeviceCommand::OpenUrl { local, .. } => *local,
		other => target_args(other).is_some_and(|target| target.local),
	}
}

fn command_remote_filter(command: &DeviceCommand) -> Option<&str> {
	match command {
		DeviceCommand::Boot { remote, .. }
		| DeviceCommand::Shutdown { remote, .. }
		| DeviceCommand::OpenUrl { remote, .. } => remote.as_deref(),
		other => target_args(other).and_then(|target| target.remote.as_deref()),
	}
}

/// Whether building `command`'s document needs the device listing.
fn needs_inventory(command: &DeviceCommand) -> bool {
	match command {
		DeviceCommand::Boot { id, .. } => id.is_some(),
		DeviceCommand::Shutdown { .. } => true,
		DeviceCommand::OpenUrl {
			kind,
			device,
			remote,
			local,
			app,
			..
		} => open_url_target(*kind, device.clone(), remote.clone(), *local, app.clone())
			.needs_inventory(),
		other => target_args(other).is_some_and(TargetArgs::needs_inventory),
	}
}

/// [`document`] against a given inventory, so tests can shape the devices.
pub fn document_with(command: DeviceCommand, inventory: &inventory::Inventory) -> Result<Document> {
	match command {
		DeviceCommand::List { .. } | DeviceCommand::Remote { .. } => {
			unreachable!("list and remote commands take no document")
		}
		DeviceCommand::Boot {
			id,
			remote,
			local,
			headful,
			android_runtime,
		} => boot_document(
			id,
			local,
			remote.as_deref(),
			inventory,
			headful,
			android_runtime,
		),
		DeviceCommand::Shutdown { id, remote, local } => {
			shutdown_document(id, local, remote.as_deref(), inventory)
		}
		DeviceCommand::Run { file, from, target } => {
			let from = from.unwrap_or(file);
			complete_document(read_json(&from)?, &target, inventory)
				.with_context(|| format!("reading {from} as a control document"))
		}
		DeviceCommand::Record {
			target, seconds, ..
		} => one_step(&target, Step::DeviceRecord { seconds }, inventory),
		DeviceCommand::Screenshot { target, label, .. } => {
			let resolved = target.resolve_with(inventory)?;
			let step = if resolved.application.is_none()
				&& resolved.kind != TargetKind::Web
				&& matches!(
					resolved.kind,
					TargetKind::IosSimulator | TargetKind::Android
				) {
				Step::DeviceScreenshot { label }
			} else {
				Step::Screenshot { label }
			};
			Ok(Document {
				schema_version: SCHEMA_VERSION,
				target: resolved,
				steps: vec![step],
			})
		}
		command @ (DeviceCommand::Tap { .. }
		| DeviceCommand::DoubleTap { .. }
		| DeviceCommand::Hold { .. }
		| DeviceCommand::EnterText { .. }
		| DeviceCommand::TypeText { .. }
		| DeviceCommand::PressKey { .. }
		| DeviceCommand::Scroll { .. }
		| DeviceCommand::ScrollTo { .. }
		| DeviceCommand::Drag { .. }
		| DeviceCommand::Swipe { .. }
		| DeviceCommand::Back { .. }
		| DeviceCommand::Rotate { .. }) => input_document(command, inventory),
		DeviceCommand::ExpectVisible { target, locator } => one_step(
			&target,
			Step::ExpectVisible {
				locator: locator.locator()?,
			},
			inventory,
		),
		DeviceCommand::ExpectText {
			target,
			locator,
			text,
		} => one_step(
			&target,
			Step::ExpectText {
				locator: locator.locator()?,
				text: text.given()?,
			},
			inventory,
		),
		DeviceCommand::Source { target } => one_step(&target, Step::Source, inventory),
		DeviceCommand::Snapshot {
			target,
			interactive,
			depth,
			unchanged_since,
			driver,
			show: _,
			json: _,
		} => one_step(
			&target,
			Step::Snapshot {
				interactive,
				depth,
				unchanged_since,
				driver,
			},
			inventory,
		),
		command @ (DeviceCommand::OpenUrl { .. }
		| DeviceCommand::Apps { .. }
		| DeviceCommand::Appearance { .. }
		| DeviceCommand::ClearAppData { .. }
		| DeviceCommand::StartApp { .. }
		| DeviceCommand::StopApp { .. }
		| DeviceCommand::Logs { .. }
		| DeviceCommand::Install { .. }
		| DeviceCommand::Open { .. }) => system_document(command, inventory),
		DeviceCommand::Sanity {
			target,
			path,
			driver,
			pointer,
		} => Ok(sanity_suite(&target, path.as_deref(), driver, pointer, inventory)?.document),
	}
}

/// What a finger does without moving, on an element or at a point.
fn touch_document(command: DeviceCommand, inventory: &inventory::Inventory) -> Result<Document> {
	match command {
		DeviceCommand::Tap {
			target,
			locator,
			at,
			then,
		} => {
			let step = match locator.or_point(at)? {
				Place::Element(locator) => Step::Tap { locator },
				Place::Point(Point { x, y }) => Step::TapPoint { x, y },
			};
			action_document(&target, step, &then, inventory)
		}
		DeviceCommand::DoubleTap {
			target,
			locator,
			at,
			then,
		} => {
			let step = match locator.or_point(at)? {
				Place::Element(locator) => Step::DoubleTap { locator },
				Place::Point(Point { x, y }) => Step::DoubleTapPoint { x, y },
			};
			action_document(&target, step, &then, inventory)
		}
		DeviceCommand::Hold {
			target,
			locator,
			at,
			duration,
			then,
		} => {
			let step = match locator.or_point(at)? {
				Place::Element(locator) => Step::Hold {
					locator,
					duration_ms: duration,
				},
				Place::Point(Point { x, y }) => Step::LongPress {
					x,
					y,
					duration_ms: duration,
				},
			};
			action_document(&target, step, &then, inventory)
		}
		_ => unreachable!("only a tap or a hold gets here"),
	}
}

/// What a finger or a keyboard does.
fn input_document(command: DeviceCommand, inventory: &inventory::Inventory) -> Result<Document> {
	match command {
		command @ (DeviceCommand::Tap { .. }
		| DeviceCommand::DoubleTap { .. }
		| DeviceCommand::Hold { .. }) => touch_document(command, inventory),
		DeviceCommand::EnterText {
			target,
			locator,
			text,
			then,
		} => {
			let step = Step::EnterText {
				locator: locator.locator()?,
				text: text.given()?,
			};
			action_document(&target, step, &then, inventory)
		}
		DeviceCommand::TypeText { target, text, then } => {
			let text = text.given()?;
			action_document(&target, Step::TypeText { text }, &then, inventory)
		}
		DeviceCommand::PressKey {
			key,
			times,
			target,
			then,
		} => action_document(&target, Step::PressKey { key, times }, &then, inventory),
		DeviceCommand::Scroll {
			direction,
			target,
			within,
			pages,
			then,
		} => {
			let step = Step::Scroll {
				direction: direction.into(),
				within: within.as_deref().map(Locator::from_short),
				pages: Some(pages),
			};
			action_document(&target, step, &then, inventory)
		}
		DeviceCommand::ScrollTo {
			target,
			locator,
			direction,
			then,
		} => {
			let step = Step::ScrollTo {
				locator: locator.locator()?,
				direction: direction.map(Into::into),
			};
			action_document(&target, step, &then, inventory)
		}
		DeviceCommand::Drag {
			target,
			ends,
			from,
			to,
			before,
			after,
			hold,
			duration,
			then,
		} => {
			let mut ends = ends
				.into_iter()
				.chain(from)
				.chain(to)
				.chain(before.map(|before| DragEnd::Before { before }))
				.chain(after.map(|after| DragEnd::After { after }));
			let (Some(start), Some(end), None) = (ends.next(), ends.next(), ends.next()) else {
				bail!(
					"a drag goes from one place to another: `lk device drag \"@e3\" 200,640`, or \
					 `lk device drag \"@e3\" --after \"@e7\"` to move a row in its list"
				);
			};
			let step = Step::Drag {
				start,
				end,
				hold_ms: hold,
				duration_ms: duration,
			};
			action_document(&target, step, &then, inventory)
		}
		DeviceCommand::Swipe {
			target,
			points,
			from,
			to,
			duration,
			then,
		} => {
			let mut ends = points.into_iter().chain(from).chain(to);
			let (Some(start), Some(end)) = (ends.next(), ends.next()) else {
				bail!("a swipe goes from one point to another: `lk device swipe 200,600 200,200`");
			};
			let step = Step::Swipe {
				start,
				end,
				duration_ms: duration,
			};
			action_document(&target, step, &then, inventory)
		}
		DeviceCommand::Back { target, then } => {
			action_document(&target, Step::Back, &then, inventory)
		}
		DeviceCommand::Rotate {
			orientation,
			target,
			then,
		} => {
			let orientation = orientation.into();
			action_document(&target, Step::Rotate { orientation }, &then, inventory)
		}
		_ => unreachable!("only the commands above are input"),
	}
}

/// What is asked of the device rather than of the app on its screen.
fn system_document(command: DeviceCommand, inventory: &inventory::Inventory) -> Result<Document> {
	match command {
		DeviceCommand::OpenUrl {
			kind,
			device,
			remote,
			local,
			app,
			address,
			url,
			then,
		} => {
			let url = address.or(url).context("say which URL to open")?;
			let target = open_url_target(kind, device, remote, local, app);
			action_document(&target, Step::OpenUrl { url }, &then, inventory)
		}
		DeviceCommand::Apps { target } => one_step(&target, Step::ListApps, inventory),
		DeviceCommand::Appearance {
			target,
			colors,
			mode,
		} => one_step(
			&target,
			Step::SetAppearance {
				mode: colors.or(mode).context("say `light` or `dark`")?.into(),
			},
			inventory,
		),
		DeviceCommand::ClearAppData { target, app } => one_step(
			&target,
			Step::ClearAppData {
				identifier: app.given(&target)?,
			},
			inventory,
		),
		DeviceCommand::StartApp { target, app, then } => {
			let step = Step::StartApp {
				identifier: app.given(&target)?,
				arguments: Vec::new(),
				environment: BTreeMap::default(),
			};
			action_document(&target, step, &then, inventory)
		}
		DeviceCommand::StopApp { target, app } => one_step(
			&target,
			Step::StopApp {
				identifier: app.given(&target)?,
			},
			inventory,
		),
		DeviceCommand::Logs { target, tail } => logs_document(&target, tail, inventory),
		DeviceCommand::Install {
			target,
			package,
			path,
		} => {
			let path = package.or(path).context("say which package to install")?;
			install_document(&target, path, inventory)
		}
		DeviceCommand::Open { target, app, then } => {
			let identifier = app.given(&target)?;
			action_document(&target, Step::OpenApp { identifier }, &then, inventory)
		}
		_ => unreachable!("only the commands above are for the device"),
	}
}

/// The document of one step that isn't an action on the screen.
fn one_step(target: &TargetArgs, step: Step, inventory: &inventory::Inventory) -> Result<Document> {
	Ok(Document {
		schema_version: SCHEMA_VERSION,
		target: target.resolve_with(inventory)?,
		steps: vec![step],
	})
}

/// The document of one action, and of the snapshot it was asked to end with.
fn action_document(
	target: &TargetArgs,
	step: Step,
	then: &ThenArgs,
	inventory: &inventory::Inventory,
) -> Result<Document> {
	let mut steps = vec![step];

	if then.show {
		steps.push(Step::Snapshot {
			interactive: false,
			depth: None,
			unchanged_since: None,
			driver: false,
		});
	}

	let mut resolved = target.resolve_with(inventory)?;
	resolved.wait_seconds = target.wait.unwrap_or(ACTION_WAIT_SECONDS);
	Ok(Document {
		schema_version: SCHEMA_VERSION,
		target: resolved,
		steps,
	})
}

fn boot_document(
	id: Option<String>,
	local_only: bool,
	remote_filter: Option<&str>,
	inventory: &inventory::Inventory,
	headful: bool,
	android_runtime: Option<leptoskit_testing::control::apksim::Runtime>,
) -> Result<Document> {
	let Some(id) = id else {
		use leptoskit_testing::control::apksim;
		let need = if remote_filter.is_some() {
			Some(apksim::Requirement::Remote)
		} else {
			crate::testing::android_requirement()?
		};

		let runtime = if need.is_some() {
			Some(apksim::select(android_runtime, need)?)
		} else {
			android_runtime
		};
		return Ok(Document {
			schema_version: SCHEMA_VERSION,
			target: Target {
				headless: !headful,
				..device_only_target(TargetKind::Android, None, remote_filter.map(str::to_owned))
			},
			steps: vec![Step::StartEmulator {
				avd: String::new(),
				port: None,
				android_runtime: runtime,
			}],
		});
	};
	let (entry, kind) = resolve_bootable(&id, local_only, remote_filter, inventory)?;

	if matches!(
		entry.kind,
		inventory::DeviceKind::AndroidEmulator | inventory::DeviceKind::AndroidApksim
	) {
		bail!("{id:?} is an emulator that is already running; nothing to boot");
	}

	let resolved_remote = entry.remote.clone();
	let (step, device) = if kind == TargetKind::IosSimulator {
		(Step::Boot, Some(id))
	} else {
		// The step picks the emulator's own free port and serial.
		(
			Step::StartEmulator {
				avd: id,
				android_runtime,
				port: None,
			},
			None,
		)
	};

	Ok(Document {
		schema_version: SCHEMA_VERSION,
		target: Target {
			headless: !headful,
			..device_only_target(kind, device, resolved_remote)
		},
		steps: vec![step],
	})
}

fn shutdown_document(
	id: String,
	local_only: bool,
	remote_filter: Option<&str>,
	inventory: &inventory::Inventory,
) -> Result<Document> {
	let (entry, kind) = resolve_bootable(&id, local_only, remote_filter, inventory)?;
	Ok(Document {
		schema_version: SCHEMA_VERSION,
		target: device_only_target(kind, Some(id), entry.remote.clone()),
		steps: vec![Step::Shutdown],
	})
}

fn logs_document(
	target: &TargetArgs,
	tail: Option<u64>,
	inventory: &inventory::Inventory,
) -> Result<Document> {
	Ok(Document {
		schema_version: SCHEMA_VERSION,
		target: target.resolve_with(inventory)?,
		steps: vec![Step::Logs {
			tail,
			minutes: None,
		}],
	})
}

fn install_document(
	target: &TargetArgs,
	path: String,
	inventory: &inventory::Inventory,
) -> Result<Document> {
	Ok(Document {
		schema_version: SCHEMA_VERSION,
		target: target.resolve_with(inventory)?,
		steps: vec![Step::InstallApp { path }],
	})
}

fn sanity_suite(
	target: &TargetArgs,
	path: Option<&str>,
	driver: bool,
	pointer: bool,
	inventory: &inventory::Inventory,
) -> Result<leptoskit_testing::control::Suite> {
	let identifier = target
		.app
		.clone()
		.context("pass --app with the bundle id, package, or desktop path")?;
	let resolved = target.resolve_with(inventory)?;
	let injector = if driver {
		Injector::Driver
	} else if pointer {
		Injector::Xdotool
	} else {
		default_injector(resolved.kind)?
	};

	Ok(suite(SuiteRequest {
		target: resolved,
		identifier: &identifier,
		install: path,
		injector,
	})?)
}

/// Builds a [`TargetArgs`] for `device open-url` (which cannot flatten
/// `TargetArgs` because `TargetArgs` already claims `--url` for web targets),
/// so `open-url` shares the exact same inventory lookup and `--local`/`--remote`
/// rules as every other command.
fn open_url_target(
	kind: Option<DeviceKindArg>,
	device: Option<String>,
	remote: Option<String>,
	local: bool,
	app: Option<String>,
) -> TargetArgs {
	TargetArgs {
		kind,
		device,
		remote,
		local,
		app,
		url: None,
		browser: None,
		endpoint: None,
		headful: false,
		wait: None,
	}
}

/// A target with just enough defaults for one device-only step.
fn device_only_target(kind: TargetKind, device: Option<String>, remote: Option<String>) -> Target {
	Target {
		kind,
		device,
		remote,
		application: None,
		url: None,
		browser: None,
		endpoint: None,
		capabilities: BTreeMap::default(),
		headless: true,
		startup_seconds: 300,
		command_seconds: 30,
		wait_seconds: 15,
		artifacts: PathBuf::from("target/leptoskit-control"),
	}
}

fn select_unique_device<'a>(
	id: &str,
	local_only: bool,
	remote_filter: Option<&str>,
	inventory: &'a inventory::Inventory,
	not_found_message: &str,
) -> Result<&'a inventory::Device> {
	if local_only && remote_filter.is_some() {
		bail!("--local cannot be combined with --remote");
	}

	if let Some(name) = remote_filter {
		validate_name(name)?;
	}

	let matches: Vec<&inventory::Device> = inventory
		.devices
		.iter()
		.filter(|entry| {
			entry.id == id
				&& if local_only {
					entry.remote.is_none()
				} else if let Some(name) = remote_filter {
					entry.remote.as_deref() == Some(name)
				} else {
					true
				}
		})
		.collect();

	if matches.len() > 1 {
		let machines: Vec<&str> = matches
			.iter()
			.map(|entry| entry.remote.as_deref().unwrap_or("local"))
			.collect();
		bail!(
			"{id:?} exists on multiple machines ({}); pass --remote <name> or --local to pick one",
			machines.join(", ")
		);
	}

	let degraded: Vec<&inventory::RemoteStatus> = if local_only {
		Vec::new()
	} else {
		inventory
			.remotes
			.iter()
			.filter(|status| {
				!status.is_complete()
					&& remote_filter.is_none_or(|requested| status.name == requested)
			})
			.collect()
	};

	if !degraded.is_empty() {
		if let Some(name) = remote_filter {
			let status = degraded[0];

			if !status.reachable {
				let summary = format_degraded_remotes(&degraded);
				bail!("remote {name:?} did not answer: {summary}");
			}

			// Explicit `--remote <name>` matched the device on that remote even
			// though another listing tool on the same host failed.
			if matches.is_empty() {
				let summary = format_degraded_remotes(&degraded);
				bail!("remote {name:?} returned an incomplete listing: {summary}");
			}
		} else {
			let summary = format_degraded_remotes(&degraded);
			let all_unreachable = degraded.iter().all(|status| !status.reachable);
			let problem = if all_unreachable {
				"did not answer"
			} else {
				"did not return a complete listing"
			};

			if matches.len() == 1 {
				bail!(
					"cannot confirm {id:?} is unique because remote(s) {problem}: {summary}; \
					 pass --remote <name> or --local"
				);
			}

			bail!(
				"{id:?} was not found on reachable machines and remote(s) {problem}: {summary}; \
				 pass --remote <name> or --local"
			);
		}
	}

	match matches.as_slice() {
		[only] => Ok(*only),
		[] => bail!("{not_found_message}"),
		_ => unreachable!("handled above"),
	}
}

fn format_degraded_remotes(remotes: &[&inventory::RemoteStatus]) -> String {
	remotes
		.iter()
		.map(|status| {
			if status.reachable {
				format!(
					"{:?} (incomplete: {})",
					status.name,
					status.incomplete.join("; ")
				)
			} else {
				let reason = status.error.as_deref().unwrap_or("unreachable");
				format!("{:?} ({reason})", status.name)
			}
		})
		.collect::<Vec<_>>()
		.join("; ")
}

fn find_unique_device<'a>(
	id: &str,
	local_only: bool,
	remote_filter: Option<&str>,
	inventory: &'a inventory::Inventory,
) -> Result<&'a inventory::Device> {
	let not_found = format!(
		"cannot tell what {id:?} is; pass --kind or pick from `{} device list`",
		crate::cli::invoked_name()
	);
	select_unique_device(id, local_only, remote_filter, inventory, &not_found)
}

fn resolve_bootable<'a>(
	id: &str,
	local_only: bool,
	remote_filter: Option<&str>,
	inventory: &'a inventory::Inventory,
) -> Result<(&'a inventory::Device, TargetKind)> {
	let not_found = format!(
		"{id:?} is not in `{} device list`; AVDs and simulators appear there",
		crate::cli::invoked_name()
	);
	let entry = select_unique_device(id, local_only, remote_filter, inventory, &not_found)?;

	let kind = match entry.kind {
		inventory::DeviceKind::IosSimulator => TargetKind::IosSimulator,
		inventory::DeviceKind::AndroidAvd
		| inventory::DeviceKind::AndroidEmulator
		| inventory::DeviceKind::AndroidApksim => TargetKind::Android,
		_ => bail!("{id:?} is not bootable here"),
	};

	Ok((entry, kind))
}

/// What `device boot <id>` is booting: an iOS simulator, or an Android AVD.
pub fn infer_kind(id: &str, inventory: &inventory::Inventory) -> Result<TargetKind> {
	resolve_bootable(id, false, None, inventory).map(|(_, kind)| kind)
}

/// Reads JSON from a path, or standard input for `-`.
fn read_json(from: &str) -> Result<serde_json::Value> {
	let mut bytes = Vec::new();

	if from == "-" {
		std::io::stdin().lock().read_to_end(&mut bytes)
	} else {
		std::fs::File::open(from).and_then(|mut file| file.read_to_end(&mut bytes))
	}
	.with_context(|| format!("reading {from}"))?;

	serde_json::from_slice(&bytes).with_context(|| format!("{from} isn't JSON"))
}

/// Builds the document a file stands for: a whole one, or only its steps, with
/// the command's own target options laid over the file's.
pub fn complete_document(
	written: serde_json::Value,
	args: &TargetArgs,
	inventory: &inventory::Inventory,
) -> Result<Document> {
	let mut document = match written {
		serde_json::Value::Object(fields) => fields,
		steps => serde_json::Map::from_iter([("steps".to_owned(), steps)]),
	};

	let mut target = match document.remove("target") {
		Some(serde_json::Value::Object(fields)) => fields,
		Some(_) => bail!("`target` is an object, such as {{\"kind\": \"android\"}}"),
		None => serde_json::Map::new(),
	};

	let is_named = |name: &str| target.contains_key(name);

	let remote = if args.kind.is_some() || args.device.is_some() || args.url.is_some() {
		let resolved = args.resolve_with(inventory)?;
		target.insert("kind".to_owned(), serde_json::to_value(resolved.kind)?);
		resolved.remote
	} else {
		if !is_named("kind") && is_named("url") {
			target.insert("kind".to_owned(), "web".into());
		} else if !is_named("kind") {
			bail!(
				"say what to run on: pass --device, or give the file a `target` with a `kind`; `{} \
				 device list` shows every device",
				crate::cli::invoked_name()
			);
		}

		args.remote.clone()
	};

	// Overriding only the kind still refers to the device on its original host.
	if let Some(remote) = remote {
		target.insert("remote".to_owned(), remote.into());
	} else if args.local || args.device.is_some() || args.url.is_some() {
		target.remove("remote");
	}

	let application = args.app.as_deref().map(Application::from_short);
	let browser = args.browser.map(Browser::from);

	for (name, value) in [
		("device", serde_json::to_value(&args.device)?),
		("application", serde_json::to_value(application)?),
		("url", serde_json::to_value(&args.url)?),
		("browser", serde_json::to_value(browser)?),
		("endpoint", serde_json::to_value(&args.endpoint)?),
		("wait_seconds", serde_json::to_value(args.wait)?),
		(
			"headless",
			serde_json::to_value(args.headful.then_some(false))?,
		),
	] {
		if !value.is_null() {
			target.insert(name.to_owned(), value);
		}
	}

	document.insert("target".to_owned(), target.into());
	project_runtime(Document::from_json(document.into())?)
}

/// Apply the project's Android requirements to boots in CLI and MCP journeys.
pub(crate) fn project_runtime(mut document: Document) -> Result<Document> {
	use leptoskit_testing::control::apksim;

	for step in &mut document.steps {
		if let Step::StartEmulator {
			avd,
			android_runtime,
			..
		} = step && avd.is_empty()
			&& document.target.remote.is_none()
			&& let Some(need) = crate::testing::android_requirement()?
		{
			*android_runtime = Some(apksim::select(*android_runtime, Some(need))?);
		}
	}

	Ok(document)
}

/// Parses one whole document, naming its source in errors.
pub fn parse_document(bytes: &[u8], source: &str) -> Result<Document> {
	serde_json::from_slice(bytes)
		.map_err(anyhow::Error::from)
		.and_then(|value| Ok(Document::from_json(value)?))
		.with_context(|| format!("parsing {source} as a control document"))
}

/// Runs one document, prints its outcome, and fails the command on a failed
/// step.
pub fn execute(document: &Document) -> Result<()> {
	let configured = config::load_remotes()?;
	let outcome = leptoskit_testing::control::run_with_remotes(document, &configured);
	println!("{}", serde_json::to_string_pretty(&outcome)?);

	if !outcome.passed {
		std::process::exit(1);
	}

	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn exactly_one_locator_flag_builds_its_locator() {
		let locator = |args: LocatorArgs| args.locator().unwrap();
		assert!(LocatorArgs::default().locator().is_err());
		assert_eq!(
			locator(LocatorArgs {
				locator_accessibility_id: Some("save".to_owned()),
				..Default::default()
			}),
			Locator::AccessibilityId("save".to_owned())
		);
		assert_eq!(
			locator(LocatorArgs {
				locator_css: Some("#go".to_owned()),
				..Default::default()
			}),
			Locator::Css("#go".to_owned())
		);
		assert_eq!(
			locator(LocatorArgs {
				locator_ref: Some("e3".to_owned()),
				..Default::default()
			}),
			Locator::Ref("e3".to_owned())
		);
	}

	fn target_args(kind: Option<DeviceKindArg>, url: Option<&str>) -> TargetArgs {
		TargetArgs {
			kind,
			device: Some("emulator-5554".to_owned()),
			remote: None,
			local: false,
			app: None,
			url: url.map(str::to_owned),
			browser: None,
			endpoint: None,
			headful: false,
			wait: None,
		}
	}

	#[test]
	fn only_a_bare_device_id_lists_devices() {
		// A URL or a kind says what the target is; listing would ask every
		// simulator and Android tool for nothing.
		assert!(!target_args(None, Some("https://example.com")).needs_inventory());
		assert!(!target_args(Some(DeviceKindArg::IosDevice), None).needs_inventory());
		let mut explicit_remote = target_args(Some(DeviceKindArg::Android), None);
		explicit_remote.remote = Some("studio".to_owned());
		assert!(!explicit_remote.needs_inventory());

		let mut bare = target_args(None, None);
		bare.device = Some("278DD3BE".to_owned());
		assert!(bare.needs_inventory());
		assert!(needs_inventory(&DeviceCommand::Boot {
			id: Some("278DD3BE".to_owned()),
			android_runtime: None,
			headful: false,
			remote: None,
			local: false,
		}));
		assert!(!needs_inventory(&DeviceCommand::List {
			json: true,
			local: false,
			remotes: Vec::new(),
		}));
		assert!(!needs_inventory(&DeviceCommand::Screenshot {
			target: target_args(None, Some("https://example.com")),
			label: "page".to_owned(),
			path: None,
			out: None,
		}));

		assert_eq!(inventory::Inventory::empty().devices, Vec::new());
	}

	#[test]
	fn urls_win_and_kinds_apply_without_inventory_lookup() {
		let url = target_args(None, Some("https://example.com"))
			.resolve()
			.unwrap();
		assert_eq!(url.kind, TargetKind::Web);
		assert_eq!(url.url.as_deref(), Some("https://example.com"));
		let kind = target_args(Some(DeviceKindArg::IosDevice), None)
			.resolve()
			.unwrap();
		assert_eq!(kind.kind, TargetKind::IosDevice);
	}

	#[test]
	fn device_inference_resolves_unique_remote_and_rejects_ambiguous_ids() {
		let inv = inventory::Inventory {
			schema_version: 1,
			devices: vec![
				inventory::Device {
					id: "SM02E4060324957".to_owned(),
					name: "Seeker".to_owned(),
					kind: inventory::DeviceKind::AndroidDevice,
					state: "device".to_owned(),
					remote: Some("studio".to_owned()),
				},
				inventory::Device {
					id: "emulator-5554".to_owned(),
					name: "local-emu".to_owned(),
					kind: inventory::DeviceKind::AndroidEmulator,
					state: "device".to_owned(),
					remote: None,
				},
				inventory::Device {
					id: "emulator-5554".to_owned(),
					name: "remote-emu".to_owned(),
					kind: inventory::DeviceKind::AndroidEmulator,
					state: "device".to_owned(),
					remote: Some("studio".to_owned()),
				},
			],
			remotes: vec![inventory::RemoteStatus {
				name: "studio".to_owned(),
				url: "ssh://macbookpro".to_owned(),
				reachable: true,
				os: Some("macos".to_owned()),
				error: None,
				incomplete: Vec::new(),
			}],
		};

		// Unique device on a remote resolves both kind and remote.
		let mut unique = target_args(None, None);
		unique.device = Some("SM02E4060324957".to_owned());
		let resolved = unique.resolve_with(&inv).unwrap();
		assert_eq!(resolved.kind, TargetKind::Android);
		assert_eq!(resolved.remote.as_deref(), Some("studio"));

		// Ambiguous device across local and studio fails listing both machines.
		let ambiguous = target_args(None, None).resolve_with(&inv).unwrap_err();
		let msg = ambiguous.to_string();
		assert!(msg.contains("local") && msg.contains("studio"), "{msg}");
		assert!(msg.contains("--remote"), "{msg}");

		// Disambiguating with --remote succeeds.
		let mut picked = target_args(None, None);
		picked.remote = Some("studio".to_owned());
		let resolved = picked.resolve_with(&inv).unwrap();
		assert_eq!(resolved.kind, TargetKind::Android);
		assert_eq!(resolved.remote.as_deref(), Some("studio"));
	}

	#[test]
	fn inventory_table_adds_remote_column_only_when_needed_and_lists_unreachable() {
		let local_only = inventory::Inventory {
			schema_version: 1,
			devices: vec![inventory::Device {
				id: "host".to_owned(),
				name: "workstation".to_owned(),
				kind: inventory::DeviceKind::Host,
				state: "available".to_owned(),
				remote: None,
			}],
			remotes: Vec::new(),
		};
		let table = format_inventory_table(&local_only);
		assert!(!table.contains("REMOTE"), "{table}");

		let with_remote = inventory::Inventory {
			schema_version: 1,
			devices: vec![
				inventory::Device {
					id: "host".to_owned(),
					name: "workstation".to_owned(),
					kind: inventory::DeviceKind::Host,
					state: "available".to_owned(),
					remote: None,
				},
				inventory::Device {
					id: "SM02E4060324957".to_owned(),
					name: "Seeker".to_owned(),
					kind: inventory::DeviceKind::AndroidDevice,
					state: "device".to_owned(),
					remote: Some("studio".to_owned()),
				},
			],
			remotes: vec![inventory::RemoteStatus {
				name: "mini01".to_owned(),
				url: "ssh://mini01".to_owned(),
				reachable: false,
				os: None,
				error: Some("authentication failed".to_owned()),
				incomplete: Vec::new(),
			}],
		};
		let table = format_inventory_table(&with_remote);
		assert!(table.contains("REMOTE"), "{table}");
		assert!(table.contains("studio"), "{table}");
		assert!(table.contains("mini01"), "{table}");
		assert!(table.contains("authentication failed"), "{table}");
	}

	#[test]
	fn bare_device_refuses_single_match_when_any_remote_did_not_answer() {
		let inv = inventory::Inventory {
			schema_version: 1,
			devices: vec![
				inventory::Device {
					id: "emulator-5554".to_owned(),
					name: "local-emu".to_owned(),
					kind: inventory::DeviceKind::AndroidEmulator,
					state: "device".to_owned(),
					remote: None,
				},
				inventory::Device {
					id: "SM02E4060324957".to_owned(),
					name: "Seeker".to_owned(),
					kind: inventory::DeviceKind::AndroidDevice,
					state: "device".to_owned(),
					remote: Some("studio".to_owned()),
				},
			],
			remotes: vec![
				inventory::RemoteStatus {
					name: "studio".to_owned(),
					url: "ssh://macbookpro".to_owned(),
					reachable: true,
					os: Some("macos".to_owned()),
					error: None,
					incomplete: Vec::new(),
				},
				inventory::RemoteStatus {
					name: "bogus".to_owned(),
					url: "ssh://no-such-host-for-test".to_owned(),
					reachable: false,
					os: None,
					error: Some("Could not resolve hostname".to_owned()),
					incomplete: Vec::new(),
				},
			],
		};

		// Bare --device fails even with one match because "bogus" did not answer.
		let err = target_args(None, None).resolve_with(&inv).unwrap_err();
		let msg = err.to_string();
		assert!(msg.contains("bogus"), "{msg}");
		assert!(msg.contains("Could not resolve hostname"), "{msg}");
		assert!(msg.contains("--remote"), "{msg}");
		assert!(msg.contains("--local"), "{msg}");

		// --local gets past it and resolves the local emulator.
		let mut local_args = target_args(None, None);
		local_args.local = true;
		let local = local_args.resolve_with(&inv).unwrap();
		assert_eq!(local.kind, TargetKind::Android);
		assert_eq!(local.remote, None);

		// --remote studio gets past it and resolves Seeker on studio.
		let mut studio_args = target_args(None, None);
		studio_args.device = Some("SM02E4060324957".to_owned());
		studio_args.remote = Some("studio".to_owned());
		let studio = studio_args.resolve_with(&inv).unwrap();
		assert_eq!(studio.kind, TargetKind::Android);
		assert_eq!(studio.remote.as_deref(), Some("studio"));

		// Combining --local and --remote is rejected.
		let mut both = target_args(None, None);
		both.local = true;
		both.remote = Some("studio".to_owned());
		assert!(both.resolve_with(&inv).is_err());
	}

	#[test]
	fn bare_device_refuses_single_match_when_any_remote_is_incomplete_and_table_reports_it() {
		let inv = inventory::Inventory {
			schema_version: 1,
			devices: vec![
				inventory::Device {
					id: "emulator-5554".to_owned(),
					name: "local-emu".to_owned(),
					kind: inventory::DeviceKind::AndroidEmulator,
					state: "device".to_owned(),
					remote: None,
				},
				inventory::Device {
					id: "host".to_owned(),
					name: "studio-mac".to_owned(),
					kind: inventory::DeviceKind::Host,
					state: "available".to_owned(),
					remote: Some("studio".to_owned()),
				},
			],
			remotes: vec![inventory::RemoteStatus {
				name: "studio".to_owned(),
				url: "ssh://macbookpro".to_owned(),
				reachable: true,
				os: Some("macos".to_owned()),
				error: None,
				incomplete: vec!["adb devices: exceeded 15 seconds".to_owned()],
			}],
		};

		// Bare --device fails even though `emulator-5554` only appeared locally,
		// because `studio` had an incomplete Android listing.
		let err = target_args(None, None).resolve_with(&inv).unwrap_err();
		let msg = err.to_string();
		assert!(msg.contains("studio"), "{msg}");
		assert!(msg.contains("adb devices: exceeded 15 seconds"), "{msg}");
		assert!(msg.contains("--remote"), "{msg}");
		assert!(msg.contains("--local"), "{msg}");

		// --local gets past it and picks the local emulator.
		let mut local_args = target_args(None, None);
		local_args.local = true;
		let local = local_args.resolve_with(&inv).unwrap();
		assert_eq!(local.kind, TargetKind::Android);
		assert_eq!(local.remote, None);

		// --remote studio still resolves a device that WAS listed on studio,
		// and reports the incomplete listing if the device is missing there.
		let mut studio_host = target_args(None, None);
		studio_host.device = Some("host".to_owned());
		studio_host.remote = Some("studio".to_owned());
		let resolved_host = studio_host.resolve_with(&inv).unwrap();
		assert_eq!(resolved_host.kind, TargetKind::Macos);
		assert_eq!(resolved_host.remote.as_deref(), Some("studio"));

		let mut studio_missing = target_args(None, None);
		studio_missing.device = Some("emulator-5554".to_owned());
		studio_missing.remote = Some("studio".to_owned());
		let missing_err = studio_missing.resolve_with(&inv).unwrap_err();
		assert!(
			missing_err
				.to_string()
				.contains("adb devices: exceeded 15 seconds"),
			"{missing_err}"
		);

		// `device list` prints incomplete remotes after the table.
		let table = format_inventory_table(&inv);
		assert!(
			table.contains(
				"remote \"studio\" (ssh://macbookpro): incomplete — adb devices: exceeded 15 seconds"
			),
			"{table}"
		);
	}

	#[test]
	fn new_commands_follow_local_and_unreachable_remote_lookup_rules() {
		let inv = inventory::Inventory {
			schema_version: 1,
			devices: vec![
				inventory::Device {
					id: "emulator-5554".to_owned(),
					name: "local-emu".to_owned(),
					kind: inventory::DeviceKind::AndroidEmulator,
					state: "device".to_owned(),
					remote: None,
				},
				inventory::Device {
					id: "SM02E4060324957".to_owned(),
					name: "Seeker".to_owned(),
					kind: inventory::DeviceKind::AndroidDevice,
					state: "device".to_owned(),
					remote: Some("studio".to_owned()),
				},
			],
			remotes: vec![
				inventory::RemoteStatus {
					name: "studio".to_owned(),
					url: "ssh://macbookpro".to_owned(),
					reachable: true,
					os: Some("macos".to_owned()),
					error: None,
					incomplete: Vec::new(),
				},
				inventory::RemoteStatus {
					name: "bogus".to_owned(),
					url: "ssh://bogus".to_owned(),
					reachable: false,
					os: None,
					error: Some("Could not resolve hostname".to_owned()),
					incomplete: Vec::new(),
				},
			],
		};

		// New commands (`snapshot`, `open-url`, `appearance`, `clear-app-data`)
		// follow the exact same unreachable-remote failure and `--local` rules.
		for make_cmd in [
			|local: bool, remote: Option<String>, device: &str| DeviceCommand::Snapshot {
				target: TargetArgs {
					kind: None,
					device: Some(device.to_owned()),
					remote,
					local,
					app: None,
					url: None,
					browser: None,
					endpoint: None,
					headful: false,
					wait: None,
				},
				interactive: false,
				depth: None,
				unchanged_since: None,
				driver: false,
				show: false,
				json: false,
			},
			|local: bool, remote: Option<String>, device: &str| DeviceCommand::OpenUrl {
				kind: None,
				device: Some(device.to_owned()),
				remote,
				local,
				app: None,
				address: Some("https://example.com".to_owned()),
				url: None,
				then: ThenArgs::default(),
			},
			|local: bool, remote: Option<String>, device: &str| DeviceCommand::Appearance {
				target: TargetArgs {
					kind: None,
					device: Some(device.to_owned()),
					remote,
					local,
					app: None,
					url: None,
					browser: None,
					endpoint: None,
					headful: false,
					wait: None,
				},
				colors: Some(AppearanceArg::Dark),
				mode: None,
			},
			|local: bool, remote: Option<String>, device: &str| DeviceCommand::ClearAppData {
				target: TargetArgs {
					kind: None,
					device: Some(device.to_owned()),
					remote,
					local,
					app: None,
					url: None,
					browser: None,
					endpoint: None,
					headful: false,
					wait: None,
				},
				app: AppArgs {
					name: Some("dev.example.app".to_owned()),
					identifier: None,
				},
			},
		] {
			// Bare --device fails while `bogus` remote is unreachable.
			let bare_err = document_with(make_cmd(false, None, "emulator-5554"), &inv)
				.unwrap_err()
				.to_string();
			assert!(bare_err.contains("bogus"), "{bare_err}");

			// --local succeeds for local emulator and skips remote devices.
			let local_cmd = make_cmd(true, None, "emulator-5554");
			assert!(command_local_only(&local_cmd));
			let local_doc = document_with(local_cmd, &inv).unwrap();
			assert_eq!(local_doc.target.remote, None);

			// --local fails cleanly for a remote-only device.
			assert!(document_with(make_cmd(true, None, "SM02E4060324957"), &inv).is_err());

			// --remote studio resolves the remote phone despite `bogus` being down.
			let remote_doc = document_with(
				make_cmd(false, Some("studio".to_owned()), "SM02E4060324957"),
				&inv,
			)
			.unwrap();
			assert_eq!(remote_doc.target.remote.as_deref(), Some("studio"));

			// Combining --local and --remote is rejected.
			assert!(
				document_with(
					make_cmd(true, Some("studio".to_owned()), "SM02E4060324957"),
					&inv
				)
				.is_err()
			);
		}
	}

	#[test]
	fn inventory_table_sizes_columns_to_widest_cell_including_long_states() {
		let inv = inventory::Inventory {
			schema_version: 1,
			devices: vec![
				inventory::Device {
					id: "host".to_owned(),
					name: "desktop".to_owned(),
					kind: inventory::DeviceKind::Host,
					state: "available".to_owned(),
					remote: None,
				},
				inventory::Device {
					id: "00008030-000A788A0AB8402E".to_owned(),
					name: "iPhone SE".to_owned(),
					kind: inventory::DeviceKind::IosDevice,
					state: "unavailable".to_owned(),
					remote: Some("studio".to_owned()),
				},
				inventory::Device {
					id: "00008130-001C090114B8001C".to_owned(),
					name: "iPhone 16".to_owned(),
					kind: inventory::DeviceKind::IosDevice,
					state: "disconnected".to_owned(),
					remote: Some("studio-long-lab".to_owned()),
				},
				inventory::Device {
					id: "SM02E4060324957".to_owned(),
					name: "Seeker".to_owned(),
					kind: inventory::DeviceKind::AndroidDevice,
					state: "device".to_owned(),
					remote: Some("studio".to_owned()),
				},
			],
			remotes: Vec::new(),
		};

		let table = format_inventory_table(&inv);
		let lines: Vec<&str> = table.lines().collect();
		assert_eq!(lines.len(), 7, "{table}");
		assert!(lines[6].contains("--device host --app"), "{table}");
		let kind_col = lines[0].find("KIND").unwrap();
		let state_col = lines[0].find("STATE").unwrap();
		let remote_col = lines[0].find("REMOTE").unwrap();
		let name_col = lines[0].find("NAME").unwrap();

		for (idx, (kind, state, remote, name)) in [
			("host", "available", "local", "desktop"),
			("ios_device", "unavailable", "studio", "iPhone SE"),
			("ios_device", "disconnected", "studio-long-lab", "iPhone 16"),
			("android_device", "device", "studio", "Seeker"),
		]
		.iter()
		.enumerate()
		{
			let line = lines[idx + 1];
			assert!(
				line[kind_col..].starts_with(kind),
				"row {idx} KIND misaligned:\n{table}"
			);
			assert!(
				line[state_col..].starts_with(state),
				"row {idx} STATE misaligned:\n{table}"
			);
			assert!(
				line[remote_col..].starts_with(remote),
				"row {idx} REMOTE misaligned:\n{table}"
			);
			assert!(
				line[name_col..].starts_with(name),
				"row {idx} NAME misaligned:\n{table}"
			);
		}
	}
}
