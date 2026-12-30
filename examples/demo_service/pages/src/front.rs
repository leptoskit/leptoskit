//! The front door: who to be, and how sign-in travels to the admin.

use leptoskit::native::Role;
use leptoskit::prelude::*;

use crate::Shell;
use crate::chrome;
use crate::chrome::Tone;
use crate::model::Door;
use crate::model::Notice;
use crate::model::Persona;
use crate::model::countdown_text;
use crate::model::query_value;
use crate::ops::Mint;

/// What the front door keeps while it is open: which drawer is out, and
/// how the last choice went.
#[derive(Clone, Copy)]
pub struct Front {
	/// Whether the Workings drawer is open.
	route_open: RwSignal<bool>,
	/// Whether a choice is on its way to the server.
	busy: RwSignal<bool>,
	/// Whether the day has handed out all its people, so choosing again
	/// cannot work until the reset.
	full: RwSignal<bool>,
	/// What the last choice was refused with.
	problem: RwSignal<Option<Problem>>,
}

impl Front {
	/// A front door nobody has touched yet.
	#[must_use]
	pub fn new() -> Self {
		Self {
			route_open: RwSignal::new(false),
			busy: RwSignal::new(false),
			full: RwSignal::new(false),
			problem: RwSignal::new(None),
		}
	}
}

impl Default for Front {
	fn default() -> Self {
		Self::new()
	}
}

/// Why a choice did not go through, in the page's words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Problem {
	pub(crate) tone: Tone,
	pub(crate) title: &'static str,
	pub(crate) body: String,
	/// Whether choosing again cannot work today.
	pub(crate) full: bool,
}

/// How long a refusal asks the visitor to wait, in words.
pub(crate) fn wait_words(wait: Option<std::time::Duration>) -> String {
	match wait.map(|wait| wait.as_secs().max(1)) {
		None => "in a little while".to_owned(),

		Some(seconds) if seconds < 90 => format!("in {seconds} s"),
		Some(seconds) => format!("in {} min", seconds.div_ceil(60)),
	}
}

/// The words for a refused or failed choice.
pub(crate) fn problem_of(error: &leptoskit::rpc::FnError, seconds_to_reset: i64) -> Problem {
	use leptoskit::rpc::FnError;

	match error {
		FnError::Network(_) => Problem {
			tone: Tone::Bad,
			title: "Couldn't reach Notes.",
			body: "Check your connection and try again.".to_owned(),
			full: false,
		},
		FnError::Refused {
			code, retry_after, ..
		} if code == leptoskit::rpc::RATE_LIMITED => Problem {
			tone: Tone::Warn,
			title: "That's a lot of new people from your network.",
			body: format!(
				"The demo hands out a few an hour to each network. Try again {}.",
				wait_words(*retry_after)
			),
			full: false,
		},

		FnError::Refused { code, .. } if code == crate::ops::FULL => Problem {
			tone: Tone::Warn,
			title: "Today's demo is full.",
			body: format!(
				"It has handed out all of today's people. It opens again at 00:00 UTC, in {}.",
				countdown_text(seconds_to_reset)
			),
			full: true,
		},

		_ => Problem {
			tone: Tone::Bad,
			title: "That choice didn't go through.",
			body: "Reload the page and try again.".to_owned(),
			full: false,
		},
	}
}

/// Asks the server for this browser's person, then opens the sign-in the
/// server names. A refusal stays on the page, in words.
fn choose(shell: &Shell, front: Front, persona: Persona, return_to: String) {
	if front.busy.get_untracked() {
		return;
	}

	front.busy.set(true);
	front.problem.set(None);
	let shell = shell.clone();
	crate::spawn(async move {
		match leptoskit::rpc::client::call(Mint { persona, return_to }).await {
			Ok(minted) => crate::go(&minted.next),
			Err(error) => {
				let problem = problem_of(&error, (shell.seconds_to_reset())());
				shell.announce(problem.title);
				front.full.set(problem.full);
				front.busy.set(problem.full);
				front.problem.set(Some(problem));
			}
		}
	});
}

/// The sign-in link for a person, carrying the validated return target.
fn sign_in_href(persona: &str, return_to: &str) -> String {
	format!("/sign-in?as={persona}&return_to={}", query_value(return_to))
}

/// The notices above the hero: the new day, welcome back, signed out, and
/// a place for the page's script to say the day is full.
fn notices(door: &Door, front: Front) -> Vec<Element> {
	let mut notices = Vec::new();

	match door.notice {
		Notice::NewDay => {
			notices.push(chrome::status(
				Tone::Info,
				"notice-new-day",
				"A new demo day started at 00:00 UTC.",
				"Yesterday's people and everything saved in the demo were cleared, including your \
				 Ada or Grace. Pick who to be today.",
				Vec::new(),
			));
		}
		Notice::SignedOut | Notice::None => {}
	}

	let signed_in = door.people.iter().find(|person| person.signed_in);

	if let Some(person) = signed_in {
		let notes = Pressable("Go to your notes")
			.href("/notes")
			.test_id("go-notes")
			.class(
				"self-start text-sm font-semibold  text-[var(--admin-ink-2)] \
				       cursor-pointer",
			)
			.child(Text("Go to your notes"));
		notices.push(chrome::status(
			Tone::Good,
			"notice-signed-in",
			&format!(
				"You're signed in as {} #{}.",
				person.first_name(),
				person.tag
			),
			"Your person stays yours until 00:00 UTC.",
			vec![notes],
		));
	} else if !door.people.is_empty() {
		let links = door
			.people
			.iter()
			.map(|person| {
				Pressable(format!(
					"Sign in as {} #{}",
					person.first_name(),
					person.tag
				))
				.href(sign_in_href(person.persona.slug(), &door.return_to))
				.test_id(format!("welcome-back:{}", person.persona.slug()))
				.class(
					"self-start min-h-[28px] text-sm font-semibold  \
						       text-[var(--admin-ink-2)] cursor-pointer",
				)
				.child(Text(format!(
					"Sign in as {} #{}",
					person.first_name(),
					person.tag
				)))
			})
			.collect::<Vec<_>>();
		let (title, body) = if matches!(door.notice, Notice::SignedOut) {
			(
				"Signed out of Notes.",
				"Your person stays yours until 00:00 UTC. The admin keeps its own session, so \
				 sign out there too if you opened it.",
			)
		} else {
			(
				"Welcome back.",
				"This browser already has someone to be today. They stay yours until 00:00 UTC.",
			)
		};
		let tone = if matches!(door.notice, Notice::SignedOut) {
			Tone::Good
		} else {
			Tone::Info
		};

		notices.push(chrome::status(
			tone,
			"notice-welcome-back",
			title,
			body,
			links,
		));
	}

	// The day-full and rate-limit answers arrive from the mint, so this
	// region fills in when one does rather than the server guessing.
	let problem = front.problem.get().map(|problem| {
		chrome::status(
			problem.tone,
			"mint-problem",
			problem.title,
			&problem.body,
			Vec::new(),
		)
	});
	notices.push(
		View()
			.class("flex-col gap-3")
			.test_id("mint-notice")
			.role(Role::Group)
			.aria_label("Notices from choosing a person")
			.children(Fragment::new().with(problem)),
	);

	notices
}

/// One of the two persona cards.
fn persona_card(shell: &Shell, front: Front, door: &Door, persona: Persona) -> Element {
	let ada = persona == Persona::Ada;
	let disabled = front.busy.get() || front.full.get();
	let press = {
		let shell = shell.clone();
		let return_to = door.return_to.clone();
		move || choose(&shell, front, persona, return_to.clone())
	};
	let persona = persona.slug();
	let (name, role, blurb, can) = if ada {
		(
			"Ada",
			"admin role",
			"Runs Notes. The admin lets her in to analytics, saved insights, and simulated \
			 infrastructure.",
			[
				("Signs in with a real emailed code", true),
				("Opens the admin: analytics and saved insights", true),
				("Plans a deploy on a stand-in cloud", true),
			],
		)
	} else {
		(
			"Grace",
			"no admin role",
			"Isn't an admin. The admin turns her away, and shows you how that's decided.",
			[
				("Signs in with a real emailed code", true),
				("Gets refused by the admin, on purpose", false),
				("Sees the roles hook that decided it", false),
			],
		)
	};

	let avatar = if ada {
		"bg-[var(--admin-ember-fill)] text-[var(--admin-on-ember)]"
	} else {
		"bg-[var(--admin-sunken)] border border-[var(--admin-line-strong)] text-[var(--admin-ink)]"
	};
	let chip = if ada {
		"border-[var(--admin-ink)] text-[var(--admin-ink)] font-semibold"
	} else {
		"border-[var(--admin-line-strong)] text-[var(--admin-ink-2)] font-medium"
	};

	let heading_id = format!("persona-{persona}");

	let items = can
		.into_iter()
		.map(|(text, yes)| {
			let dot = if yes {
				"bg-[var(--admin-ember)]"
			} else {
				"bg-[var(--admin-line-strong)]"
			};

			View()
				.class("flex-row items-start gap-2 py-0.5")
				.role(Role::ListItem)
				.child(
					View()
						.class(format!(
							"mt-[7px] h-[7px] w-[7px] shrink-0 rounded-sm {dot}"
						))
						.aria_hidden(true),
				)
				.child(
					Text(text)
						.class("min-w-0 flex-1 text-sm leading-normal text-[var(--admin-ink-2)]"),
				)
		})
		.collect::<Vec<_>>();

	let button = if ada {
		chrome::raised(
			Button("Continue as Ada")
				.class(format!("{} w-full", chrome::BUTTON_PRIMARY))
				.test_id("mint:ada")
				.enabled(!disabled)
				.on_press(press),
			false,
		)
	} else {
		Button("Continue as Grace")
			.class(format!("{} self-start", chrome::BUTTON_SECONDARY))
			.test_id("mint:grace")
			.enabled(!disabled)
			.on_press(press)
	};

	View()
		.class(
			"min-w-0 flex-col gap-3.5 rounded-xl border border-[var(--admin-line-strong)] \
			       bg-[var(--admin-surface)] p-4 md:p-6",
		)
		.role(Role::Article)
		.aria_labelled_by([heading_id.clone()])
		.child(
			View()
				.class("flex-row items-center gap-3")
				.child(
					View()
						.class(format!(
							"h-11 w-11 shrink-0 items-center justify-center rounded-xl {avatar}"
						))
						.aria_hidden(true)
						.child(
							Text(name.chars().next().map(String::from).unwrap_or_default())
								.class("text-[19px] font-bold"),
						),
				)
				.child(
					View()
						.class("flex-col items-start gap-1.5")
						.child(
							Heading(2, name)
								.id(heading_id)
								.class("text-xl font-bold leading-none text-[var(--admin-ink)]"),
						)
						.child(
							View()
								.class(format!(
									"rounded-full border px-2.5 py-px bg-[var(--admin-surface)] {chip}"
								))
								.child(Text(role).class("text-xs")),
						),
				),
		)
		.child(Text(blurb).class(chrome::SECONDARY))
		.child(
			View()
				.class("flex-col gap-1 border-t border-[var(--admin-line)] pt-3")
				.role(Role::List)
				.aria_label(format!("What {name} can do"))
				.children(Fragment::new().with(items)),
		)
		.child(
			View()
				.class("mt-auto pt-1")
				.test_id(format!("persona-actions:{persona}"))
				.children(Fragment::new().with(button)),
		)
}

/// "Notes → signs you in to → Notes admin", with the Workings drawer that
/// explains the ID token and its `roles` claim.
fn route(door: &Door, front: Front) -> Element {
	let open = front.route_open.get();
	let route_open = front.route_open;
	// Closed, the drawer is hidden; with scripts off it shows all the same
	// (`assets/demo.css`).
	let workings_class = if open {
		"flex-col gap-2 rounded-xl border border-[var(--admin-underside-line)] \
		 bg-[var(--admin-underside)] p-4"
	} else {
		"hidden flex-col gap-2 rounded-xl border border-[var(--admin-underside-line)] \
		 bg-[var(--admin-underside)] p-4"
	};

	let node = |host: &str, name: &str, what: &str| {
		View()
			.class(
				"flex-1 min-w-0 flex-col gap-0.5 rounded-xl border border-[var(--admin-line)] \
					       bg-[var(--admin-surface)] px-4 py-3.5",
			)
			.child(
				Text(host.to_owned())
					.class("font-[var(--admin-font-mono)] text-xs text-[var(--admin-ink-3)] "),
			)
			.child(Text(name.to_owned()).class("text-[15px] font-semibold text-[var(--admin-ink)]"))
			.child(Text(what.to_owned()).class("text-[13px] text-[var(--admin-ink-2)]"))
	};

	View()
		.class("flex-col gap-3")
		.role(Role::Region)
		.aria_labelled_by(["route-title"])
		.child(
			View()
				.class("flex-row flex-wrap items-center gap-3")
				.child(
					Heading(2, "How sign-in travels")
						.id("route-title")
						.class("text-lg font-semibold text-[var(--admin-ink)]"),
				)
				.child(
					Button("")
						.test_id("route-toggle")
						.aria_expanded(open)
						.aria_controls(["route-workings"])
						.on_press(move || route_open.update(|open| *open = !*open))
						.class(
							"flex-row items-center gap-1.5 rounded-full border border-[var(--admin-mint)]/50 \
							       bg-[var(--admin-mint-wash)] py-0.5 pl-1.5 pr-2.5 text-xs font-semibold \
							       text-[var(--admin-mint-text)] cursor-pointer min-h-[36px]",
						)
						.child(
							View()
								.class(
									"h-3 w-3 shrink-0 rounded-[3px] bg-[var(--admin-mint)] -rotate-12",
								)
								.aria_hidden(true),
						)
						.child(Text("Workings")),
				),
		)
		.child(
			View()
				.class("flex-col gap-3 md:flex-row md:items-stretch")
				.test_id("route")
				.child(node(
					&door.context.site_host,
					"Notes",
					"Accounts, sign-in codes, roles",
				))
				.child(
					View()
						.class(
							"shrink-0 flex-col items-center justify-center gap-1 px-2 py-1 text-center \
							       md:w-[150px]",
						)
						.aria_label("signs you in to, with OpenID Connect")
						.child(
							Text("signs you in to")
								.class("text-xs font-semibold text-[var(--admin-mint-text)]")
								.aria_hidden(true),
						)
						.child(
							Text("→")
								.class(
									"text-lg font-semibold leading-none text-[var(--admin-mint)]",
								)
								.aria_hidden(true)
								.test_id("route-arrow"),
						)
						.child(
							Text("OpenID Connect")
								.class(
									"font-[var(--admin-font-mono)] text-[11.5px] text-[var(--admin-ink-3)]",
								)
								.aria_hidden(true),
						),
				)
				.child(node(
					&door.context.admin_host,
					"Notes admin",
					"Analytics, saved insights, simulated infrastructure",
				)),
		)
		.child(
			View()
				.id("route-workings")
				.test_id("route-workings")
				.class(workings_class)
				.child(chrome::rich(
					"text-[13.5px] leading-relaxed text-[var(--admin-on-underside-2)]",
					&[
						(
							"The admin has no accounts of its own. It sends you to Notes; Notes \
							 signs you in with a code and hands the admin an ID token saying who \
							 you are and which ",
							false,
						),
						("roles", true),
						(" you have. Ada's token says ", false),
						("[\"admin\"]", true),
						(
							". Grace's says nothing, so the admin refuses her. Two hostnames, so \
							 the two sessions never share a cookie.",
							false,
						),
					],
				)),
		)
}

fn body(shell: &Shell, door: &Door, front: Front) -> Element {
	View()
		.id("main")
		.role(Role::Main)
		.tab_index(-1)
		.class(format!(
			"{} flex-col gap-5 py-6 md:gap-7 md:py-8",
			chrome::COLUMN
		))
		.children(notices(door, front))
		.child(
			View()
				.class("flex-col items-start gap-4")
				.child(
					View()
						.class(
							"flex-row items-center gap-2 rounded-full border border-[var(--admin-line-strong)] \
								       bg-[var(--admin-surface)] py-0.5 pl-2 pr-3",
						)
						.child(chrome::mark(16.0))
						.child(
							Text("A leptoskit demo")
								.class("text-[12.5px] font-semibold text-[var(--admin-ink-2)]"),
						),
				)
				.child(
					Heading(1, "Be Ada or Grace for a day.")
						.id("front-title")
						.tab_index(-1)
						.class(
							"max-w-[700px] text-3xl font-bold leading-[1.1] tracking-tight md:text-5xl \
							       text-[var(--admin-ink)]",
						),
				)
				.child(
					Text(
						"Notes is a small note-taking app built with leptoskit, with a real admin beside \
											 it. Pick a person, sign in with a real emailed code, and see how the admin \
											 decides who gets in.",
					)
					.class(
						"max-w-[560px] text-base leading-relaxed text-[var(--admin-ink-2)] md:text-[17px]",
					),
				),
		)
		.child(
			View()
				.class("grid grid-cols-1 gap-4 md:grid-cols-2 md:gap-6")
				.role(Role::Group)
				.aria_label("Choose who to be")
				.child(persona_card(shell, front, door, Persona::Ada))
				.child(persona_card(shell, front, door, Persona::Grace)),
		)
		.child(
			Text(
				"You get your own Ada or Grace: a made-up account at a made-up address that only \
								 this browser can sign in to. Nobody else shares it, and it's gone at 00:00 UTC.",
			)
			.class(format!("max-w-[700px] {}", chrome::MUTED)),
		)
		.child(route(door, front))
}

/// The front door.
pub(crate) fn page(shell: &Shell, door: &Door, front: Front) -> Element {
	let right = vec![
		Pressable("Sign in")
			.href(format!(
				"/sign-in?return_to={}",
				query_value(&door.return_to)
			))
			.test_id("app-bar-sign-in")
			.class(chrome::BUTTON_SECONDARY)
			.child(Text("Sign in")),
	];

	View()
		.class(chrome::PAGE)
		.child(chrome::skip_link())
		.child(chrome::band(shell))
		.child(chrome::app_bar(right))
		.child(body(shell, door, front))
		.child(chrome::reset_dialog(shell))
		.child(chrome::announcer(shell))
}

/// What a visitor without scripts gets: the same choice as a plain form
/// post to the mint, so the front door never depends on JavaScript. It is
/// plain HTML placed before the page, and `return_to` is escaped into it.
#[must_use]
pub fn noscript_form(return_to: &str) -> String {
	format!(
		"<noscript><form class=\"plain-mint\" method=\"post\" action=\"/demo/pass\"><p>This page \
		 runs better with scripts on. Without them you can still choose who to be:</p><input \
		 type=\"hidden\" name=\"return_to\" value=\"{}\"><button name=\"persona\" \
		 value=\"ada\">Continue as Ada</button> <button name=\"persona\" value=\"grace\">Continue \
		 as Grace</button></form></noscript>",
		crate::escape(return_to)
	)
}
