//! `/device`: approve a terminal (`docs/agents/cloud-design.md` §7.4).
//!
//! The person who ran `lk cloud login` compares the code their terminal
//! shows with the one here, and approves it. Approving someone else's code
//! by accident should be hard: the sheet says what the terminal will be able
//! to do, as whom, and to approve only a code you started yourself.

use leptoskit::auth::ErrorResponse;
use leptoskit::auth_ui::ConfirmItsYou;
use leptoskit::idp::DeviceDecision;
use leptoskit::idp::DeviceRequest;
use leptoskit::native::Role;
use leptoskit::native::SubmitLabel;
use leptoskit::prelude::*;
use leptoskit::query::ErrorArgs;
use leptoskit::query::MutateCallbacks;
use leptoskit_router::Routable as _;

use super::masthead;
use super::redirect;
use crate::components::CommandLine;
use crate::components::Kind;
use crate::components::Stamp;
use crate::components::StampSize;
use crate::components::Tone;
use crate::components::block_button;
use crate::components::focus_ring;
use crate::components::link;
use crate::components::margin_note;
use crate::components::plain_button;
use crate::components::problem;
use crate::components::raised;
use crate::components::sheet;
use crate::components::sheet_rule;
use crate::console::Console;
use crate::console::DeviceFlow;
use crate::console::Load;
use crate::console::Who;
use crate::console::first_organization;
use crate::console::looks_new;
use crate::console::normalize_code;
use crate::console::spell_code;
use crate::routes::Device;
use crate::routes::Navigation;
use crate::routes::Route;
use crate::style;

/// The device sheet's states.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeviceSheet {
	/// No code in the address: ask for it.
	Enter {
		/// What's wrong with what was typed.
		problem: Option<String>,
	},
	/// The code is being looked up.
	Loading,
	/// No terminal is waiting for this code.
	Expired {
		/// The code.
		code: String,
	},
	/// The lookup failed for another reason.
	Failed {
		/// The code.
		code: String,
		/// What went wrong.
		error: String,
	},
	/// A terminal is waiting: approve or deny it.
	Ask(Box<Ask>),
	/// Approved.
	Approved {
		/// The organisation to go on to.
		organization: Option<String>,
		/// Whether the person has projects, in an organisation where their
		/// role may deploy.
		has_projects: bool,
	},
	/// Denied.
	Denied,
}

/// A terminal waiting for approval.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
	/// What the terminal asks for.
	pub request: DeviceRequest,
	/// Who it will act as.
	pub person: String,
	/// The account was just made.
	pub new_account: bool,
	/// The decision is being sent.
	pub deciding: Option<bool>,
	/// The decision failed.
	pub problem: Option<String>,
}

/// What to say when the device flow fails, from the server's error.
#[must_use]
pub fn device_problem(error: &ErrorResponse) -> String {
	match error.error.as_str() {
		// The one rate-limit sentence, as sign-in and the account say it.
		"rate_limited" => format!(
			"Too many tries from this network. {}",
			super::sign_in::retry_sentence(error.retry_after)
		),
		"not_found" => EXPIRED.to_owned(),
		_ => super::sign_in::sentence(&error.message),
	}
}

/// A code that's gone. The command itself is shown beside it, in the mono
/// face, never quoted inside the sentence.
const EXPIRED: &str =
	"This code has expired or was already used. Running the login command again makes a new one.";

impl DeviceSheet {
	/// The sheet the console's state calls for on `route`.
	#[must_use]
	pub fn read(console: &Console, route: &Device) -> Self {
		let flow = console.device;
		let code = route
			.user_code
			.as_deref()
			.map(normalize_code)
			.filter(|code| !code.is_empty());
		let Some(code) = code else {
			return Self::Enter {
				problem: flow
					.empty
					.get()
					.then(|| "Enter the code your terminal shows.".to_owned()),
			};
		};

		if let Some(decision) = flow.decide.variables()
			&& flow.decide.is_success()
			&& decision.user_code == code
		{
			if !decision.approve {
				return Self::Denied;
			}

			// The organisation goes in the commands only when there's one
			// to name: with several, the page can't know which the app's
			// project is in, so the commands say `<organisation>`. Deploying
			// is offered only where there are projects and the person's role
			// may deploy, as a project's page offers it: both read in the
			// organisation whose projects were read (the one last on screen,
			// else the person's own).
			let (organization, has_projects) = match console.me() {
				Load::Ready(me) => (
					(me.organizations.len() == 1)
						.then(|| first_organization(&me).map(|org| org.slug.clone()))
						.flatten(),
					console
						.projects
						.data()
						.is_some_and(|projects| !projects.is_empty())
						&& crate::console::remembered(&me, console.last_organization())
							.is_some_and(|org| {
								org.role
									.allows(leptoskit_cloud::access::Permission::Deploy)
							}),
				),
				_ => (None, false),
			};

			return Self::Approved {
				organization,
				has_projects,
			};
		}

		match (flow.request.data(), flow.request.error()) {
			(Some(request), _) => {
				let me = console.me();
				let person = match (&me, console.who()) {
					(Load::Ready(me), _) if me.email.is_some() => {
						me.email.clone().unwrap_or_default()
					}
					_ => "you".to_owned(),
				};
				let new_account = match &me {
					Load::Ready(me) => looks_new(me, console.projects.data().as_deref()),
					_ => false,
				};
				let decision_error = flow.decide.error();

				if decision_error
					.as_ref()
					.is_some_and(|error| error.error == "not_found")
				{
					return Self::Expired { code };
				}

				Self::Ask(Box::new(Ask {
					request,
					person,
					new_account,
					deciding: flow
						.decide
						.is_pending()
						.then(|| flow.decide.variables().is_some_and(|d| d.approve)),
					// Asking for a recent sign-in is the dialog's to say.
					problem: decision_error
						.filter(|error| !ConfirmItsYou::answers(error))
						.map(|error| device_problem(&error)),
				}))
			}
			(None, Some(error)) if error.error == "not_found" => Self::Expired { code },
			(None, Some(error)) => Self::Failed {
				code,
				error: device_problem(&error),
			},
			(None, None) => Self::Loading,
		}
	}
}

/// `/device`.
pub fn page(route: &Device, navigation: &Navigation) -> Element {
	let console = Console::get();
	let here = Route::Device(route.clone()).href().to_string();

	match console.who() {
		Who::SignedOut => {
			redirect(navigation, &super::sign_in_href(&here));
			return super::signed_out(&here);
		}
		Who::Checking => return super::loading("Loading your session", &["h-80 w-full max-w-md"]),
		Who::Unknown(error) => return super::session_failed(console, &error),
		Who::SignedIn(_) => {}
	}

	view(&console, navigation, &DeviceSheet::read(&console, route))
}

/// The device sheet in `state`.
pub fn view(console: &Console, navigation: &Navigation, state: &DeviceSheet) -> Element {
	let body: Vec<Element> = match state {
		DeviceSheet::Enter { problem } => enter(console, navigation, problem.as_deref()),
		DeviceSheet::Loading => {
			vec![super::loading(
				"Looking up the code",
				&["h-10 w-48", "h-24 w-full"],
			)]
		}
		DeviceSheet::Expired { code } => {
			vec![
				Heading(1, "This code can't be used").class(style::DISPLAY),
				code_text(code),
				problem(EXPIRED),
				View()
					.class("flex-col gap-2 w-full")
					.child(Text("In your terminal:").class(style::SECONDARY))
					.child(
						CommandLine {
							command: crate::commands::login(&console.host()),
						}
						.build(console.copied),
					),
				link("Enter a different code →", "/device"),
			]
		}
		DeviceSheet::Failed { code, error } => {
			let request = console.device.request;
			vec![
				Heading(1, "Does your terminal show this code?").class(style::DISPLAY),
				code_text(code),
				super::load_failed("this code", error, move || {
					drop(request.refetch());
				}),
			]
		}
		DeviceSheet::Ask(ask) => {
			let mut lines = self::ask(console, ask);
			lines.push(console.device.confirm.view());
			lines
		}
		DeviceSheet::Approved {
			organization,
			has_projects,
		} => approved(console, organization.as_deref(), *has_projects),
		DeviceSheet::Denied => denied(console),
	};

	// On the first step the heading says it; after that, a label keeps the
	// errand in view.
	let label = (!matches!(state, DeviceSheet::Enter { .. }))
		.then(|| Text("Sign in a terminal").class(style::GROUP_LABEL));

	sheet(std::iter::once(masthead()).chain(label).chain(body))
	.test_id("device")
}

/// The code, large, spelled out for a screen reader.
fn code_text(code: &str) -> Element {
	Text(code.to_owned())
		.class(style::DEVICE_CODE)
		.class("self-center")
		.accessibility_label(spell_code(code))
		.test_id("device-code")
}

fn enter(console: &Console, navigation: &Navigation, problem_text: Option<&str>) -> Vec<Element> {
	let flow = console.device;
	let typing = console.typing;
	let code_field = console.field_focus;
	let go = {
		let navigation = navigation.clone();
		// An empty press says what's missing on the field, and puts focus
		// there so it's read.
		move || {
			let code = normalize_code(&flow.typed.get_untracked());

			if code.is_empty() {
				flow.empty.set(true);
				crate::focus::again(code_field);
				return;
			}

			navigation.navigate(Device {
				user_code: Some(code),
			});
		}
	};
	let input = TextInput()
		.submit_label(SubmitLabel::Go)
		.value(flow.typed.get())
		.class(style::MONO)
		.autocomplete("off")
		.capitalize(leptoskit::native::Capitalize::Characters)
		.autocorrect(false)
		.focus_on(console.field_focus)
		.on_change(move |text: &str| {
			flow.empty.set(false);
			flow.typed.set(text.to_owned());
		})
		.on(NativeEventSlot::Focus, move |_| {
			typing.set(true);
			EventOutcome::Unhandled
		})
		.on(NativeEventSlot::Blur, move |_| {
			typing.set(false);
			EventOutcome::Unhandled
		})
		.on_key({
			let go = go.clone();
			move |key| {
				if key.is("Enter", false, false, false) {
					go();
					return EventOutcome::Handled;
				}

				EventOutcome::Unhandled
			}
		});

	vec![
		// The heading and what to do go together, as on the other sheets.
		View()
			.class("flex-col gap-2")
			.child(Heading(1, "Sign in a terminal").class(style::DISPLAY))
			// The field is described by this too, so focus landing in it
			// still says how to get a code.
			.child(
				crate::components::prose(
					"Enter the code your terminal shows. No code yet? Run `lk cloud login` in \
					 your terminal:",
					style::SECONDARY,
				)
				.id("device-intro"),
			)
			.child(
				CommandLine {
					command: crate::commands::login(&console.host()),
				}
				.build(console.copied),
			),
		crate::components::field_focused_led(
			"device-code-input",
			"Code from your terminal",
			input,
			problem_text,
			// What a code looks like stays said as it's typed in, rather
			// than a placeholder's example that goes.
			crate::components::prose("Eight letters, such as `WDJB-MJHT`; the dash can be left out.", style::MUTED),
			"device-intro",
		),
		focus_ring(
			console.focus,
			"device-continue",
			block_button("Continue", None, go),
		)
		.class("w-full"),
	]
}

fn ask(console: &Console, ask: &Ask) -> Vec<Element> {
	let flow = console.device;
	let land = console.field_focus;
	let code = ask.request.user_code.clone();
	let decide = move |approve: bool| {
		let decision = DeviceDecision {
			user_code: code.clone(),
			approve,
		};
		move || answer(flow, land, decision.clone())
	};
	let mut lines = Vec::new();

	if ask.new_account {
		lines.push(margin_note("Your account is ready."));
	}

	lines.push(Heading(1, "Does your terminal show this code?").class(style::DISPLAY));
	lines.push(code_text(&ask.request.user_code));
	lines.push(sheet_rule());
	lines.push(
		Text(format!(
			"{} asks to act as {}:",
			ask.request.app.name, ask.person
		))
		.class(style::BODY),
	);
	lines.push(
		View()
			.class("flex-col gap-1.5 pl-1")
			.role(Role::List)
			.accessibility_label("What it can do")
			.children(ask.request.scopes.iter().map(|scope| {
				View()
					.class("flex-row items-start gap-2")
					.role(Role::ListItem)
					.child(
						View()
							.class(style::LIST_MARK)
							.child(crate::components::glyph(crate::components::ICON_DOT)),
					)
					// Takes the row's width and wraps, rather than running
					// past the sheet's edge.
					.child(
						Text(scope.description.clone())
							.class(style::SECONDARY)
							.class("flex-1"),
					)
			})),
	);
	lines.push(sheet_rule());
	lines.push(Text("Only approve a code you started yourself, just now.").class(style::BODY));

	if let Some(problem_text) = &ask.problem {
		lines.push(problem(problem_text.clone()));
	}

	let approving = ask.deciding == Some(true);
	let denying = ask.deciding == Some(false);
	let mut deny = plain_button(
		Kind::Quiet,
		"Not me, deny",
		denying.then_some("Denying…"),
		decide(false),
	);

	if approving {
		deny = deny.enabled(false);
	}

	let mut approve = crate::components::button(
		Kind::Primary,
		"Approve this terminal",
		approving.then_some("Approving…"),
		decide(true),
	);

	if denying {
		approve = approve.enabled(false);
	}

	lines.push(
		View()
			.class("flex-row flex-wrap items-center gap-3")
			.child(focus_ring(console.focus, "device-approve", approve))
			.child(focus_ring(console.focus, "device-deny", deny)),
	);

	lines
}

/// Sends `decision`. A terminal that asked for a recent sign-in, as
/// `lk cloud login --fresh` does, waits for the person to confirm it's
/// them, or sign in again, and is approved once they have. Once answered,
/// focus moves to what comes next (`land`), once.
fn answer(flow: DeviceFlow, land: FocusRequest, decision: DeviceDecision) {
	let again = decision.clone();
	flow.decide.mutate_with(
		decision,
		MutateCallbacks::new()
			.on_success(move |_| land.request())
			.on_error(
			move |args: ErrorArgs<ErrorResponse, DeviceDecision, ()>| {
				let why = match args.error.error.as_str() {
					"step_up_required" => {
						"This terminal asks for a recent sign-in. Confirm it's you to approve it."
					}
					"reauthenticate" => {
						"This terminal asks for a recent sign-in. Sign in again, then approve it."
					}
					_ => return,
				};
				let retry = again.clone();
				flow.confirm
					.refused(&args.error, Some(why.to_owned()), move || {
						answer(flow, land, retry.clone());
					});
			},
		),
	);
}

fn approved(console: &Console, organization: Option<&str>, has_projects: bool) -> Vec<Element> {
	let host = console.host();
	let mut lines = vec![
		Stamp {
			words: "Approved".to_owned(),
			label: "Approved".to_owned(),
			tone: Tone::Good,
			seed: "device".to_owned(),
			size: StampSize::Sheet,
		}
		.build(),
		// Focus lands on what happened, so a screen reader says it. Most
		// people came from a list of commands, so the next is there; for
		// someone starting here, what to run depends on the folder.
		View()
			.class("flex-col gap-2")
			.child(
				Heading(1, "Your terminal is signed in")
					.class(style::DISPLAY)
					.focus_on(console.field_focus),
			)
			.child(crate::components::prose(
				"Back in your terminal, carry on with the next command. Ran only `lk cloud \
				 login`? In the app's folder:",
				style::BODY,
			)),
		View()
			.class("flex-col gap-2")
			.child(Text("For an app not on this cloud yet, launch it").class(style::LABEL))
			.child(
				CommandLine {
					command: crate::commands::launch(&host, None),
				}
				.build(console.copied),
			)
			// Where it lands, as lk decides it in a folder not yet linked.
			// With one organisation there's no other to name.
			.child(crate::components::prose(
				if organization.is_some() {
					"Launch makes the project in your personal organisation."
				} else {
					"Launch makes the project in your personal organisation. For another, add \
					 `--org <organisation>`."
				},
				style::MUTED,
			)),
	];

	if has_projects {
		// A project made in the console has no folder yet: launching would
		// make a second one.
		lines.push(
			View()
				.class("flex-col gap-2")
				.child(
					crate::components::prose(
						if organization.is_some() {
							"For a project made here, link the folder to it, then deploy: its \
							 slug goes in place of `<project>`"
						} else {
							"For a project made here, link the folder to it, then deploy: its \
							 slug goes in place of `<project>`, and its organisation's in place \
							 of `<organisation>`"
						},
						style::LABEL,
					),
				)
				.child(
					crate::components::CommandBlock {
						commands: crate::commands::deploy(
							&host,
							organization.unwrap_or("<organisation>"),
							"<project>",
							None,
						),
					}
					.build(console.copied),
				),
		);
		lines.push(
			View()
				.class("flex-col gap-2")
				.child(Text("For a folder already linked, deploy").class(style::LABEL))
				.child(
					CommandLine {
						command: "lk cloud deploy".to_owned(),
					}
					.build(console.copied),
				),
		);
	}

	// Named for the page it opens: without an organisation, the list of
	// them.
	let (next, label) = organization.map_or_else(
		|| ("/organizations".to_owned(), "Your organisations"),
		|org| (format!("/{org}"), "Projects"),
	);
	lines.push(focus_ring(
		console.focus,
		"device-next",
		raised(
			Pressable(label)
				.href(next)
				.class(Kind::Primary.class_name())
				.child(Text(label)),
		),
	));

	lines
}

fn denied(console: &Console) -> Vec<Element> {
	vec![
		Stamp {
			words: "Denied".to_owned(),
			label: "Denied".to_owned(),
			tone: Tone::Bad,
			seed: "device".to_owned(),
			size: StampSize::Sheet,
		}
		.build(),
		Heading(1, "Terminal denied")
			.class(style::DISPLAY)
			.focus_on(console.field_focus),
		Text(
			"Your terminal will say so. If you didn't start this, someone may have sent you the \
			 link; you don't need to do anything else.",
		)
		.class(style::BODY),
		link("Projects →", "/"),
	]
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn expired_and_used_codes_read_the_same() {
		let error = ErrorResponse {
			error: "not_found".to_owned(),
			message: "no such code".to_owned(),
			retry_after: None,
		};
		assert_eq!(
			device_problem(&error),
			EXPIRED
		);
	}
}
