//! The console's screens (`docs/agents/cloud-design.md` §7, §10, §14).
//!
//! Each route file's page calls one function here. A page reads the
//! console's state, works out which of its states it is in, and builds that
//! state's view from plain values, so the component tests can draw every
//! state without a server.

pub mod account;
pub mod billing;
pub mod device;
pub mod environment;
pub mod invite;
pub mod join;
pub mod new_project;
pub mod operator;

pub mod organization;
pub mod organizations;
pub mod picture;
pub mod project;
pub mod project_settings;
pub mod projects;
pub mod review;
pub mod sign_in;
pub mod test_mcp;
pub mod username;
pub mod users;
pub mod welcome;

use leptoskit::native::Role;
use leptoskit::prelude::*;
use leptoskit::reactive::spawn_local;
use leptoskit::reactive::use_context;
use leptoskit_router::Routable as _;

use crate::components::Kind;
use crate::components::button;
use crate::components::focus_ring;
use crate::components::link;
use crate::components::link_button;
use crate::components::mark;
use crate::components::problem;
use crate::components::sheet;
use crate::components::skeleton;
use crate::console::Console;
use crate::console::Load;
use crate::console::Who;
use crate::console::first_organization;
use crate::console::route_of;
use crate::routes::Navigation;
use crate::routes::Route;
use crate::routes::SignIn;
use crate::style;

/// Sends the browser to `href` instead of this page: a redirect response
/// while the server renders, and a replaced history entry in the browser.
pub fn redirect(navigation: &Navigation, href: &str) {
	#[cfg(feature = "ssr")]
	if leptoskit::query::is_server() {
		leptoskit::server::redirect(href);

		return;
	}

	let Some(route) = route_of(href) else {
		return;
	};
	let navigation = navigation.clone();
	spawn_local(async move {
		if navigation.current() != route {
			navigation.replace(route);
		}
	});
}

/// Sets the response's status while the server renders. In the browser
/// there's no response to set.
pub fn respond_with(status: u16) {
	#[cfg(feature = "ssr")]
	if let Some(response) = use_context::<leptoskit::server::ResponseOptions>()
		&& let Ok(status) = leptoskit::server::axum::http::StatusCode::from_u16(status)
	{
		response.set_status(status);
	}

	#[cfg(not(feature = "ssr"))]
	let _ = status;
}

/// `/sign-in?next=<href>`: where a signed-out visit to `href` goes.
#[must_use]
pub fn sign_in_href(next: &str) -> String {
	Route::SignIn(SignIn {
		next: Some(next.to_owned()),
		via: None,
		auth: None,
		auth_error: None,
		auth_factors: None,
	})
	.href()
	.to_string()
}

/// `/`: the person's organisation, or sign in.
pub fn home(navigation: &Navigation) -> Element {
	let console = Console::get();

	match console.who() {
		Who::SignedOut => redirect(navigation, &sign_in_href("/")),
		Who::SignedIn(_) => {
			if let Load::Ready(me) = console.me() {
				if me.admitted {
					let href = first_organization(&me).map_or_else(
						|| "/organizations".to_owned(),
						|org| format!("/{}", org.slug),
					);
					redirect(navigation, &href);
				} else {
					redirect(navigation, "/invitations");
				}
			}
		}
		Who::Checking | Who::Unknown(_) => {}
	}

	crate::shell::desk(Fragment::new().with(desk_message(
		"LeptosKit Cloud",
		"Opening your projects.",
		Some(("Your organisations", "/organizations")),
	)))
}

/// Any URL the console has no page for, or one the person can't see.
pub fn not_found() -> Element {
	respond_with(404);

	// Someone signed in keeps the console around them, with the way back
	// to their projects and which account they're using: the likeliest
	// reason for a page they can't see.
	if let Some(console) = use_context::<Console>()
		&& let crate::shell::Frame::SignedIn(mut chrome) =
			crate::shell::Frame::of(&console, &Route::Home)
	{
		// The rail keeps the organisation last on screen, without its
		// project list, which the console only loads on its own pages.
		chrome.projects = Load::Ready(Vec::new());
		let navigation = console.navigation();
		let page = signed_in_not_found(&chrome);
		return crate::shell::build(
			&console,
			&navigation,
			crate::shell::Frame::SignedIn(chrome),
			Fragment::new().with(page),
		);
	}

	crate::shell::desk(Fragment::new().with(desk_message(
		"Page not found",
		"There's no page at this address, or you can't see it.",
		Some(("Your organisations", "/organizations")),
	)))
}

/// Not found, inside the console.
fn signed_in_not_found(chrome: &crate::shell::Chrome) -> Element {
	let (email, home) = match &chrome.me {
		Load::Ready(me) => (
			me.email.clone(),
			chrome
				.organization
				.as_ref()
				.or_else(|| first_organization(me))
				.map(|organization| {
					(
						format!("Projects in {} →", organization.name),
						format!("/{}", organization.slug),
					)
				}),
		),
		_ => (None, None),
	};

	let reason = match email {
		Some(email) => format!(
			"There's no page at this address, or you can't see it as {email}. Another account \
			 may see it."
		),
		None => "There's no page at this address, or you can't see it.".to_owned(),
	};

	missing_page(
		reason,
		home.into_iter()
			.chain([(
				"Your organisations →".to_owned(),
				"/organizations".to_owned(),
			)])
			.collect(),
	)
	.test_id("not-found")
}

/// An organisation that isn't there, or that the person can't see, at
/// any of its pages.
pub(crate) fn no_organization(slug: &str) -> Element {
	missing_page(
		format!("There's no organisation at /{slug}, or you can't see it."),
		vec![(
			"Your organisations →".to_owned(),
			"/organizations".to_owned(),
		)],
	)
	.test_id("organization-not-found")
}

/// A page that isn't there, inside the console: the drawn mark, "Page not
/// found", why, and the ways on. Every missing page in the console reads
/// the same.
pub(crate) fn missing_page(sentence: String, links: Vec<(String, String)>) -> Element {
	View()
		.class("flex-col items-start gap-3")
		.class(style::PAGE_NARROW)
		.child(empty_mark(crate::components::ICON_SEARCH))
		.child(
			View()
				.class(style::PAGE_HEAD)
				.child(Heading(1, "Page not found").class(style::PAGE_TITLE))
				.child(Text(sentence).class(style::SECONDARY)),
		)
		.child(
			View()
				.class("flex-row flex-wrap gap-x-6")
				.children(links.into_iter().map(|(words, href)| link(words, href))),
		)
}

/// The drawn mark an empty or missing page opens with: its icon on the
/// well, in quiet ink, so the page reads as composed rather than blank.
pub(crate) fn empty_mark(path: &str) -> Element {
	View()
		.class(style::EMPTY_TILE)
		.aria_hidden(true)
		.child(crate::components::icon_large(path))
}

/// A short sheet with a heading, a sentence, and a way on.
pub fn desk_message(heading: &str, sentence: &str, next: Option<(&str, &str)>) -> Element {
	sheet(
		[
			masthead(),
			Heading(1, heading).class(style::DISPLAY),
			Text(sentence).class(style::SECONDARY),
		]
		.into_iter()
		.chain(next.map(|(label, href)| link(format!("{label} →"), href))),
	)
}

/// The sheet's masthead: the mark, the product's name and the appearance
/// switch.
pub fn masthead() -> Element {
	// The appearance switch on every sheet, as in the shell's bar: its
	// 44px target reaches past the row rather than making it taller.
	let appearance = use_context::<Console>().map(|console| {
		View()
			.class("-my-2 -mr-2")
			.child(crate::components::theme_toggle(&console))
	});

	// The lockup, as the top bar sets it on a page of no organisation: the
	// 30px mark, then the name about 12px on. Signed in, it's the way into
	// the console from any sheet, as the top bar's mark is.
	let lockup = View()
		.class("flex-row items-center gap-3.5")
		.child(mark(30.0))
		.child(Text("LeptosKit Cloud").class(style::WORDMARK));
	let signed_in =
		use_context::<Console>().is_some_and(|console| matches!(console.who(), Who::SignedIn(_)));
	let lockup = if signed_in {
		Pressable("LeptosKit Cloud: your projects")
			.href("/")
			.class("min-h-11 -my-2 flex-row items-center cursor-pointer")
			.class(style::PRESS)
			.child(lockup)
	} else {
		lockup
	};

	View()
		.class("flex-row items-center gap-2 w-full")
		.child(lockup)
		.child(View().class("grow"))
		.children(appearance)
}

/// Signed out on a page that needs someone signed in: the page stays, and a
/// sheet offers to sign in and come back.
pub fn signed_out(next: &str) -> Element {
	sheet([
		Heading(1, "You've been signed out").class(style::DISPLAY),
		Text("Sign in, and you'll come back here.").class(style::SECONDARY),
		link_button(Kind::Primary, "Sign in", sign_in_href(next)),
	])
	.test_id("signed-out")
}

/// A region that's loading: skeletons in the final layout, busy, and named
/// for assistive technology.
pub fn loading(label: &str, shapes: &[&str]) -> Element {
	View()
		.class("flex-col gap-3 w-full")
		.role(Role::Group)
		.accessibility_label(label)
		.aria_busy(true)
		.children(shapes.iter().map(|shape| skeleton(shape)))
}

/// A region that failed to load: it keeps its place and says what failed,
/// the error, and how to try again.
pub fn load_failed(what: &str, error: &str, retry: impl Fn() + Send + Sync + 'static) -> Element {
	View()
		.class("flex-col items-start gap-3")
		.child(problem(format!(
			"Couldn't load {what}. {}",
			crate::console::plain_sentence(error)
		)))
		.child(button(Kind::Secondary, "Try again", None, retry))
}

/// The session couldn't be read: say so and offer another try.
pub fn session_failed(console: Console, error: &str) -> Element {
	let session = console.session;
	load_failed("your session", error, move || {
		drop(session.refetch());
	})
}

/// `command` with the flags that point it at the project the page is
/// about, and at `environment` unless that's production, on this cloud: it
/// runs as printed from any folder.
pub(crate) fn command_here(
	console: &Console,
	environment: Option<&leptoskit_cloud::projects::EnvironmentSummary>,
	command: &str,
) -> String {
	let navigation = console.navigation();
	let route = leptoskit::reactive::untrack(|| navigation.current());
	let (organization, project) =
		crate::console::project_in(&route).unwrap_or(("<organisation>", "<project>"));
	let host = console.host();

	crate::commands::Scope {
		host: &host,
		organization: Some(organization),
		project: Some(project),
		environment: environment.and_then(named),
	}
	.command(command)
}

/// A card of things done from a terminal: what each does, then the commands
/// that do it, one copyable line each, and the guide's list of them all.
/// A row that can't be undone comes last, set apart. Below `lg` (phones
/// and tablets) a list of more than two commands is folded under a button,
/// so the page's own content comes first; two or fewer are shown as they
/// are.
pub(crate) fn terminal_card(
	console: &Console,
	id: &str,
	sentence: &str,
	rows: Vec<TerminalRow>,
) -> Element {
	let copied = console.copied;
	let shown = console.commands_shown;
	let is_shown = shown.get();
	let list_id = format!("{id}-commands");
	let (pinned, rows): (Vec<_>, Vec<_>) = rows.into_iter().partition(|row| row.pinned);
	let count: usize = rows.iter().map(|row| row.commands.len()).sum();
	let (kept, dangerous): (Vec<_>, Vec<_>) = rows.into_iter().partition(|row| !row.danger);
	// One name, open or not, for what it holds: aria-expanded says which
	// way it's turned, and the chevron shows it.
	let words = if pinned.is_empty() {
		format!("All {count} commands")
	} else {
		format!("The other {count} commands")
	};

	// A short list is no longer than the button that would fold it.
	let folds = count > 2;
	let is_shown = is_shown || !folds;
	let toggle = Pressable(words.clone())
		.class(style::BUTTON_QUIET)
		.class(style::PRESS)
		.aria_expanded(is_shown)
		.aria_controls([list_id.clone()])
		.on_press(move || shown.set(!shown.get_untracked()))
		.child(crate::components::underlined(Text(words)))
		.child(crate::components::glyph(if is_shown {
			crate::components::ICON_CHEVRON_UP
		} else {
			crate::components::ICON_CHEVRON_DOWN
		}));

	View()
		.class(style::CARD)
		.role(Role::Region)
		.accessibility_label("From your terminal")
		.test_id(id)
		.child(
			View()
				.class(style::CARD_HEAD)
				.child(Heading(2, "From your terminal").class(style::CARD_TITLE))
				.child(crate::components::prose(sentence, style::SECONDARY)),
		)
		// The card's main row is never folded away.
		.children((!pinned.is_empty()).then(|| {
			View()
				.class("flex-col gap-6 pt-2")
				.role(Role::List)
				.accessibility_label("Start here")
				.children(pinned.into_iter().map(move |row| terminal_row(row, copied)))
		}))
		.children(
			folds.then(|| {
				focus_ring(console.focus, &format!("{id}-toggle"), toggle).class("lg:hidden")
			}),
		)
		.child(
			View()
				.id(list_id)
				.class(if is_shown {
					"flex-col gap-6 pt-2"
				} else {
					"hidden lg:flex flex-col gap-6 pt-2"
				})
				.child(
					View()
						.class("flex-col gap-6")
						.role(Role::List)
						.accessibility_label("Commands")
						.children(kept.into_iter().map(move |row| terminal_row(row, copied))),
				)
				.children((!dangerous.is_empty()).then(|| {
					// Set apart under a rule, a 1px view, named in words as
					// well as the red.
					View()
						.class("flex-col gap-4")
						.child(View().class(style::RULE_ACROSS).aria_hidden(true))
						.child(
							View()
								.class("flex-row items-center gap-2")
								.child(
									View()
										.class(crate::components::Tone::Bad.text())
										.aria_hidden(true)
										.child(crate::components::glyph(
											crate::components::ICON_CROSS,
										)),
								)
								.child(
									Text("Can't be undone")
										.class(style::GROUP_LABEL_DANGER)
										.aria_hidden(true),
								),
						)
						.child(
							View()
								.class("flex-col gap-6")
								.role(Role::List)
								.accessibility_label("Can't be undone")
								.children(
									dangerous
										.into_iter()
										.map(move |row| terminal_row(row, copied)),
								),
						)
				}))
				.child(link("Day-to-day commands ↗", crate::CLI_DOCS_URL)),
		)
}

fn terminal_row(row: TerminalRow, copied: RwSignal<Option<String>>) -> Element {
	// A row with nothing to run is a note: a sentence in the body's words,
	// its link right under it.
	if row.commands.is_empty() {
		return View()
			.class("flex-col gap-1")
			.role(Role::ListItem)
			.test_id("row-note")
			.child(crate::components::prose(&row.what, style::SECONDARY))
			.children(row.link.map(|(label, href)| link(label, href)));
	}

	View()
		.class("flex-col gap-2")
		.role(Role::ListItem)
		// The words are plain ink, even where they can't be undone: the
		// group's label and its ✕ say that. Every row's words are its label,
		// at one size, under the group's label, filling their line before
		// they wrap.
		.child(
			View()
				.test_id("row-label")
				.child(crate::components::prose(&row.what, style::LABEL)),
		)
		// The card's first steps run once, in order, so they're one block
		// with one Copy, as everywhere a first ship is shown; other rows'
		// commands each have their own line and Copy, since one may need
		// what the other printed. Apart enough that one Copy's 44px target
		// never meets the next's.
		.children((!row.commands.is_empty()).then(|| {
			if row.pinned && row.commands.len() > 1 {
				crate::components::CommandBlock {
					commands: row.commands,
				}
				.build(copied)
			} else {
				View().class("flex-col gap-3").children(
					row.commands.into_iter().map(move |command| {
						crate::components::CommandLine { command }.build(copied)
					}),
				)
			}
		}))
		// Fine print after the command, set apart from the label over it
		// by its quieter ink and 4px more room.
		.children(row.note.map(|note| {
			View()
				.class("pt-1")
				.test_id("row-fine-print")
				.child(crate::components::prose(&note, style::ROW_NOTE))
		}))
		.children(row.link.map(|(label, href)| link(label, href)))
}

/// The sections of an environment or a project, each a page: the words,
/// where it is, and whether it's the page on screen. They're tabs on a
/// dashed rule, the current one in ink over a coral bar lying on the rule,
/// as the shared language marks a chosen tab and as the drop-ins' tabs draw
/// it: the bar starts on the page's edge and the words sit in by the tab's
/// padding. It sits a little closer to what's over it than the page's gap:
/// the 44px targets already leave air between.
pub(crate) fn section_tabs(
	console: &Console,
	label: &str,
	sections: Vec<(&'static str, String, bool)>,
) -> Element {
	let focus = console.focus;

	View().class("flex-col -mt-2").child(
		View()
			.class(style::SECTION_TABS)
			.test_id("section-tabs")
			.role(Role::Navigation)
			.accessibility_label(label)
			.children(sections.into_iter().map(move |(words, href, current)| {
				let mut item = Pressable(words)
					.href(href)
					.class(if current {
						style::SECTION_TAB_CURRENT
					} else {
						style::SECTION_TAB
					})
					.child(Text(words));

				if current {
					item = item.aria_current(leptoskit::native::Current::Page);
				}

				focus_ring(
					focus,
					&format!("section-{}", words.to_lowercase().replace(' ', "-")),
					item,
				)
			})),
	)
}

/// `words` with a capital first letter, for a list of roles that starts a
/// sentence.
pub(crate) fn capitalised(words: &str) -> String {
	let mut letters = words.chars();
	letters.next().map_or_else(String::new, |first| {
		first.to_uppercase().chain(letters).collect()
	})
}

/// Where to see who's in `organization` and their roles, as a link's words
/// and address, for those who see them: a contributor doesn't.
pub(crate) fn members_link(
	organization: &leptoskit_cloud::account::OrganizationSummary,
) -> Option<(String, String)> {
	organization
		.role
		.allows(leptoskit_cloud::access::Permission::ViewMembers)
		.then(|| {
			(
				"See the members and their roles in Organisation settings →".to_owned(),
				format!("/{}/settings/organization", organization.slug),
			)
		})
}

/// One thing to do from the terminal: what it does, its commands, and a
/// link where a command alone won't do it.
pub(crate) struct TerminalRow {
	pub what: String,
	pub commands: Vec<String>,
	pub link: Option<(String, String)>,
	/// Whether it can't be undone, which sets it apart.
	pub danger: bool,
	/// Whether it's the card's main row, shown above the fold on phones and
	/// tablets, such as a project's first deploy.
	pub pinned: bool,
	/// A quiet sentence under its commands: what running one leaves
	/// behind, such as how long a scale lasts.
	pub note: Option<String>,
}

impl TerminalRow {
	/// What it does, and its commands.
	pub(crate) fn new(what: impl Into<String>, commands: Vec<String>) -> Self {
		Self {
			what: what.into(),
			commands,
			link: None,
			danger: false,
			pinned: false,
			note: None,
		}
	}

	/// This row, with `note` under its commands.
	pub(crate) fn noting(self, note: &str) -> Self {
		Self {
			note: Some(note.to_owned()),
			..self
		}
	}

	/// This row, shown above the fold.
	pub(crate) fn pinned(self) -> Self {
		Self {
			pinned: true,
			..self
		}
	}

	/// What it does and its commands, which can't be undone.
	pub(crate) fn danger(what: impl Into<String>, commands: Vec<String>) -> Self {
		Self {
			danger: true,
			..Self::new(what, commands)
		}
	}
}

/// What a plan's limits allow each of an environment's processes, in
/// words with its sizes as code: "size `xs` or `s` and one instance".
/// `None` when it limits neither.
pub(crate) fn scale_limits(limits: &leptoskit_cloud::billing::PlanLimits) -> Option<String> {
	use leptoskit_cloud::size::Size;

	let sizes = limits.max_size.map(|largest| match largest {
		// A no-break space keeps "size" on the line of its chip.
		Size::Xs => "size\u{a0}`xs`".to_owned(),
		Size::S => "size\u{a0}`xs` or `s`".to_owned(),
		largest => format!("sizes\u{a0}`xs` to `{largest}`"),
	});

	// A plan that asks for sleep says so with its instances, so a scale
	// that stays awake reads as what's over.
	let sleeps = |one: bool| match (limits.require_sleep, one) {
		(false, _) => "",
		(true, true) => " that sleeps when idle",
		(true, false) => " that sleep when idle",
	};

	let instances = match limits.max_replicas {
		Some(1) => Some(format!("one instance{}", sleeps(true))),
		Some(most) => Some(format!("up to {most} instances{}", sleeps(false))),
		None => limits
			.require_sleep
			.then(|| format!("instances{}", sleeps(false))),
	};

	match (sizes, instances) {
		(Some(sizes), Some(instances)) => Some(format!("{sizes} and {instances}")),
		(Some(one), None) | (None, Some(one)) => Some(one),
		(None, None) => None,
	}
}

/// How to change an environment's scale, within the limits of the plan
/// `organization` is on. The example is a real change the plan allows, and
/// its words say what it does: the app moves to the size beside its own,
/// smaller where it can be, or, on a plan with one size, to another number
/// of instances. On a plan that allows one size and one instance there's
/// nothing to change, so the row says what the plan runs and leads to
/// Billing. `command` scopes the example.
pub(crate) fn scale_row(
	console: &Console,
	organization: &str,
	environment: &str,
	current: &leptoskit_cloud::projects::ProcessScale,
	process: Option<&str>,
	shipped: bool,
	command: impl Fn(&str) -> String,
) -> TerminalRow {
	use leptoskit_cloud::size::Size;

	// "Its" where the environment is one process; the process named where
	// it has services, so the change isn't read as the whole environment's.
	let its = process.map_or_else(
		|| "its scale".to_owned(),
		|name| format!("the scale of `{name}`"),
	);

	// When the change takes effect and how long it lasts, as the Scale
	// card says once it's saved and the CLI says once it's run: said here
	// too, before the command is run, on its own fine line under it, with
	// the `leptoskit.toml` keys that keep it.
	let lasts = |to: &leptoskit_cloud::projects::ProcessScale| {
		let keys = current.keys_to(to, process.is_none_or(|name| name == "app"));
		scale_note(environment, process, shipped, &keys)
	};
	let neighbour = |largest: Size| {
		let index = Size::ALL
			.iter()
			.position(|size| *size == current.size)
			.unwrap_or(0);
		let smaller = index.checked_sub(1).map(|index| Size::ALL[index]);
		let larger = Size::ALL
			.get(index + 1)
			.copied()
			.filter(|size| *size <= largest);
		smaller.or(larger)
	};
	let resize = |to: Size, allows: &str| {
		TerminalRow::new(
			format!(
				"Change {its}, such as to size\u{a0}`{to}`, {} than its `{}` now; {allows}",
				if to < current.size {
					"smaller"
				} else {
					"larger"
				},
				current.size
			),
			vec![command(&format!(
				"lk cloud env update {environment} --size {to}"
			))],
		)
		.noting(&lasts(&leptoskit_cloud::projects::ProcessScale {
			size: to,
			..*current
		}))
	};

	let Some(plan) = plan_of(console, organization) else {
		return match neighbour(Size::Xl) {
			Some(to) => resize(to, "sizes run from `xs` to `xl`"),
			None => TerminalRow::new(
				format!("Change {its}: sizes run from `xs` to `xl`"),
				vec![command(&format!(
					"lk cloud env update {environment} --size s"
				))],
			)
			.noting(&lasts(&leptoskit_cloud::projects::ProcessScale {
				size: Size::S,
				..*current
			})),
		};
	};
	let limits = plan.limits;
	let largest = limits.max_size.unwrap_or(Size::Xl);
	let most = limits.max_replicas.unwrap_or(3).min(3);

	if largest == Size::Xs && most <= 1 {
		return TerminalRow {
			what: format!(
				"The {} plan runs one `xs` instance{}. Another plan runs larger and more.",
				plan.name,
				if limits.require_sleep {
					" that sleeps when idle"
				} else {
					""
				}
			),
			commands: Vec::new(),
			link: Some((
				"Billing →".to_owned(),
				format!("/{organization}/settings/billing"),
			)),
			danger: false,
			pinned: false,
			note: None,
		};
	}

	// What the plan allows, in the words Billing's plan card uses.
	let allows = scale_limits(&limits).map_or_else(
		|| format!("on {}, sizes run from `xs` to `{largest}`", plan.name),
		|allowed| format!("{} allows {allowed}", plan.name),
	);

	if over_plan(current, &limits) {
		let fits = current.within_plan(limits.max_size, limits.max_replicas, limits.require_sleep);
		return TerminalRow::new(
			format!("Bring {its} within the plan: {allows}"),
			vec![command(&format!(
				"lk cloud env update {environment} {}",
				fits.flags()
			))],
		)
		.noting(&lasts(&fits));
	}

	if let Some(to) = neighbour(largest) {
		return resize(to, &allows);
	}

	// One size: the number of instances is what changes, the fewest
	// brought down with the most where they'd pass it.
	let to = if current.max > 1 { 1 } else { most };
	let fewest = if current.min > to {
		format!(" --min {to}")
	} else {
		String::new()
	};

	TerminalRow::new(
		format!(
			"Change {its}, such as to {to} instance{} at most, {} than now; {allows}",
			if to == 1 { "" } else { "s" },
			if to < current.max { "fewer" } else { "more" },
		),
		vec![command(&format!(
			"lk cloud env update {environment} --max {to}{fewest}"
		))],
	)
	.noting(&lasts(&leptoskit_cloud::projects::ProcessScale {
		min: current.min.min(to),
		max: to,
		..*current
	}))
}

/// The `leptoskit.toml` table an environment's process is set under:
/// the environment's own for the app, a service's under it.
pub(crate) fn scale_table(environment: &str, process: Option<&str>) -> String {
	match process {
		Some(name) if name != "app" => {
			format!("[cloud.environments.{environment}.services.{name}]")
		}

		_ => format!("[cloud.environments.{environment}]"),
	}
}

/// How long a scale saved from a terminal lasts and how to keep it, the
/// end of every sentence that says so (the scale row's note, the Scale
/// card's "Scale changed", the project page's): the deployment after the
/// one that ships it takes `leptoskit.toml`'s scale again, so `keys`, or
/// the scale where they're none, go under the process's table there.
pub(crate) fn scale_kept(environment: &str, process: Option<&str>, keys: &[String]) -> String {
	let what = match keys {
		[] => "it".to_owned(),
		[only] => only.clone(),
		[rest @ .., last] => format!("{} and {last}", rest.join(", ")),
	};

	format!(
		"after that `leptoskit.toml` sets the scale again, so set {what} under `{}` there to keep \
		 it.",
		scale_table(environment, process)
	)
}

/// The scale row's note: when the change takes effect (now, as the cloud
/// restarts a shipped environment at a saved scale, or at its first
/// deployment), then [`scale_kept`].
fn scale_note(environment: &str, process: Option<&str>, shipped: bool, keys: &[String]) -> String {
	let kept = scale_kept(environment, process, keys);

	if shipped {
		format!("It restarts at the new scale now, and the next deployment keeps it; {kept}")
	} else {
		format!("The environment's first deployment starts at this scale; {kept}")
	}
}

/// What a plan allows, as a sentence for its card: each process's scale,
/// then its projects and custom domains, or `None` for a plan with no
/// limits. Billing says it, so the scale card and the refusals that send
/// people there name limits they can find.
pub(crate) fn plan_allows(limits: &leptoskit_cloud::billing::PlanLimits) -> Option<String> {
	// One is said as a word ("one custom domain"), as the scale's "one
	// instance" is, so the sentence doesn't mix "one" and "1".
	let count = |number: u64, one: &str, many: &str| {
		if number == 1 {
			format!("one {one}")
		} else {
			format!("up to {number} {many}")
		}
	};
	// The scale is its own clause, since it has an "and" of its own; the
	// counts follow after a semicolon.
	let scale = scale_limits(limits).map(|scale| format!("{scale} for each process"));
	let mut counts = Vec::new();

	if let Some(projects) = limits.projects {
		counts.push(count(projects, "project", "projects"));
	}

	match limits.custom_domains {
		Some(0) => counts.push("no custom domains".to_owned()),
		Some(domains) => counts.push(count(domains, "custom domain", "custom domains")),
		None => {}
	}

	let counts = match counts.as_slice() {
		[] => None,
		[one] => Some(one.clone()),
		[first, second] => Some(format!("{first} and {second}")),
		[rest @ .., last] => Some(format!("{}, and {last}", rest.join(", "))),
	};

	// Two sentences, so the scale's own "and" doesn't run into the list.
	Some(match (scale, counts) {
		(Some(scale), Some(counts)) => {
			format!("It allows {scale}. The organisation can have {counts}.")
		}
		(Some(scale), None) => format!("It allows {scale}."),
		(None, Some(counts)) => format!("The organisation can have {counts}."),
		(None, None) => return None,
	})
}

/// The plan `organization` is on, once the console knows it and the plans.
pub(crate) fn plan_of(
	console: &Console,
	organization: &str,
) -> Option<leptoskit_cloud::billing::PlanSummary> {
	let plan = console
		.whoami
		.data()?
		.organizations
		.into_iter()
		.find(|org| org.slug == organization)?
		.plan;
	console
		.billing
		.plans
		.data()?
		.plans
		.into_iter()
		.find(|offered| offered.id == plan)
}

/// A scale `limits` allows, as `lk cloud env update` takes it, written
/// out whole, as the command keeps an environment's own sleep otherwise and
/// refuses one that doesn't match. From `current`, the process's own
/// scale, it keeps what the plan allows of it and brings the rest within
/// the plan, so copying it never makes the process larger or more
/// numerous than it is: its size, its fewest and most instances (none
/// fewest, so it sleeps, where the plan asks for that).
pub(crate) fn fitting_scale(
	limits: &leptoskit_cloud::billing::PlanLimits,
	current: &leptoskit_cloud::projects::ProcessScale,
) -> String {
	// The server's refusal offers the same, from the same function.
	current
		.within_plan(limits.max_size, limits.max_replicas, limits.require_sleep)
		.flags()
}

/// Whether `scale` asks for more than `limits` allow, as the server
/// decides it: a larger size, more instances, or staying awake on a plan
/// that asks for sleep.
pub(crate) fn over_plan(
	scale: &leptoskit_cloud::projects::ProcessScale,
	limits: &leptoskit_cloud::billing::PlanLimits,
) -> bool {
	limits.max_size.is_some_and(|largest| scale.size > largest)
		|| limits
			.max_replicas
			.is_some_and(|most| scale.max > most || scale.min > most)
		|| (limits.require_sleep
			&& (scale.min > 0 || scale.sleep != leptoskit_cloud::size::Sleep::WhenIdle))
}

/// The environment's name as `--environment` takes it, or `None` for
/// production, which `lk` acts on by default.
pub(crate) fn named(environment: &leptoskit_cloud::projects::EnvironmentSummary) -> Option<&str> {
	match environment.kind {
		leptoskit_cloud::projects::EnvironmentKind::Production => None,
		leptoskit_cloud::projects::EnvironmentKind::Staging
		| leptoskit_cloud::projects::EnvironmentKind::Preview => Some(environment.name.as_str()),
	}
}

/// `10000` as `10,000`.
pub(crate) fn thousands(number: u64) -> String {
	let digits = number.to_string();
	let mut out = String::new();

	for (index, digit) in digits.chars().enumerate() {
		if index > 0 && (digits.len() - index).is_multiple_of(3) {
			out.push(',');
		}

		out.push(digit);
	}

	out
}
