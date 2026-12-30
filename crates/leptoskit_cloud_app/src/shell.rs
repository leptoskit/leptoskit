//! The two frames every page sits in (`docs/agents/cloud-design.md` §3).
//!
//! The desk holds the sign-in, welcome and device sheets: paper and nothing
//! else. The console is the signed-in frame: a top bar, a rail of projects
//! on tablets and desktops, and a tab bar on phones. Both are one tree whose
//! classes change at the breakpoints, so phones and desktops get the same
//! components in a different arrangement.

use leptoskit::native::Current;
use leptoskit::native::Role;
use leptoskit::native::SubmitLabel;
use leptoskit::prelude::*;
use leptoskit_cloud::account::OrganizationSummary;
use leptoskit_cloud::account::WhoAmI;
use leptoskit_cloud::projects::ProjectSummary;
use leptoskit_router::Routable as _;

use crate::components::CostMeter;
use crate::components::ICON_ACCOUNT;
use crate::components::ICON_APPS;
use crate::components::ICON_BILLING;
use crate::components::ICON_OPERATOR;
use crate::components::ICON_PEOPLE;
use crate::components::ICON_PLUS;
use crate::components::ICON_SEARCH;
use crate::components::ICON_SWITCH;
use crate::components::OfflineChip;
use crate::components::ShippingChip;
use crate::components::Subject;
use crate::components::avatar;
use crate::components::focus_ring;
use crate::components::icon;
use crate::components::mark;
use crate::components::theme_toggle;
use crate::console::Console;
use crate::console::Load;
use crate::console::Who;
use crate::console::environment_in;
use crate::console::first_organization;
use crate::console::project_in;
use crate::routes::Navigation;
use crate::routes::Route;
use crate::screens;
use crate::style;

/// The desk: a sheet centred on paper, scrolling when it's taller than the
/// window.
pub fn desk(children: Children) -> Element {
	ScrollView()
		.class("h-screen w-full")
		.class(style::PAGE)
		.class(style::TEXT_FACE)
		.child(
			View()
				.class(style::DESK)
				.role(Role::Main)
				.children(children),
		)
}

/// The organisation the console is showing: the one in the address, or the
/// person's own on pages that belong to no organisation.
#[must_use]
pub fn current_organization<'a>(route: &Route, me: &'a WhoAmI) -> Option<&'a OrganizationSummary> {
	match organization_slug(route) {
		Some(org) => me
			.organizations
			.iter()
			.find(|organization| organization.slug == org),
		None => first_organization(me),
	}
}

/// The organisation `route` is about, by slug, if any.
#[must_use]
pub fn organization_slug(route: &Route) -> Option<&str> {
	match route {
		Route::Org(crate::routes::Org { org })
		| Route::OrgNew(crate::routes::OrgNew { org })
		| Route::OrgBilling(crate::routes::OrgBilling { org })
		| Route::OrgSettings(crate::routes::OrgSettings { org })
		| Route::OrgProject(crate::routes::OrgProject { org, .. })
		| Route::OrgProjectSettings(crate::routes::OrgProjectSettings { org, .. })
		| Route::OrgProjectEnv(crate::routes::OrgProjectEnv { org, .. })
		| Route::EnvUsers(crate::routes::EnvUsers { org, .. })
		| Route::EnvUser(crate::routes::EnvUser { org, .. })
		| Route::EnvOrganizations(crate::routes::EnvOrganizations { org, .. })
		| Route::EnvOrganization(crate::routes::EnvOrganization { org, .. }) => Some(org),
		_ => None,
	}
}

/// What the shell shows around a page, worked out from the console's state.
#[derive(Clone, Debug, PartialEq)]
pub enum Frame {
	/// The session hasn't loaded.
	Checking,
	/// No one is signed in.
	SignedOut {
		/// The page, to come back to.
		here: String,
	},
	/// The session couldn't be read.
	SessionFailed(String),
	/// Signed in on an invite-only cloud without admission yet.
	InviteRequired {
		/// The signed-in person's email address, when known.
		email: Option<String>,
		/// Whether they're on the waitlist.
		waitlisted: bool,
	},
	/// A page this person can't see, such as `/operator` for someone who
	/// doesn't run the cloud: the console's ordinary not-found page.
	NotFound,
	/// Signed in.
	SignedIn(Box<Chrome>),
}

/// The signed-in shell's contents.
#[derive(Clone, Debug, PartialEq)]
pub struct Chrome {
	/// The person, once loaded.
	pub me: Load<WhoAmI>,
	/// The organisation on screen, by slug, once known.
	pub organization: Option<OrganizationSummary>,
	/// Its projects, for the rail.
	pub projects: Load<Vec<ProjectSummary>>,
	/// The route, for what's current.
	pub route: Route,
	/// The rail's filter.
	pub filter: String,
}

impl Frame {
	/// The frame the console's state calls for on `route`.
	#[must_use]
	pub fn of(console: &Console, route: &Route) -> Self {
		match console.who() {
			Who::Checking => Self::Checking,
			Who::SignedOut => Self::SignedOut {
				here: route.href().to_string(),
			},
			Who::Unknown(error) => Self::SessionFailed(error),
			Who::SignedIn(_) => {
				let me = console.me();
				if let Load::Ready(ref who) = me
					&& !who.admitted
				{
					return Self::InviteRequired {
						email: who.email.clone(),
						waitlisted: who.waitlisted,
					};
				}

				if let Load::Ready(ref who) = me
					&& *route == Route::Operator
					&& !who.operator
				{
					return Self::NotFound;
				}

				// A page of no organisation's keeps the one last on screen,
				// so a tab away and back doesn't switch it.
				let organization = match &me {
					Load::Ready(me) => match organization_slug(route) {
						Some(_) => {
							let organization = current_organization(route, me).cloned();
							if let Some(organization) = &organization {
								console.remember_organization(&organization.slug);
							}

							organization
						}
						None => {
							crate::console::remembered(me, console.last_organization()).cloned()
						}
					},

					_ => None,
				};

				Self::SignedIn(Box::new(Chrome {
					me,
					organization,
					projects: Load::of(&console.projects, crate::console::rpc_problem),
					route: route.clone(),
					filter: console.filter.get(),
				}))
			}
		}
	}
}

/// The console around `children`.
pub fn console(children: Children, route: &Route, navigation: &Navigation) -> Element {
	let console = Console::get();
	let frame = Frame::of(&console, route);

	match &frame {
		Frame::SignedOut { here } => {
			screens::redirect(navigation, &screens::sign_in_href(here));
		}
		Frame::InviteRequired { .. } => {
			screens::redirect(navigation, "/invitations");
		}
		Frame::Checking | Frame::SessionFailed(_) | Frame::NotFound | Frame::SignedIn(_) => {}
	}

	build(&console, navigation, frame, children)
}

/// The shell for `frame`, holding `children` when someone is signed in.
pub fn build(
	console: &Console,
	navigation: &Navigation,
	frame: Frame,
	children: Children,
) -> Element {
	match frame {
		Frame::Checking => desk(Fragment::new().with(screens::loading(
			"Loading your session",
			&["h-64 w-full max-w-md"],
		))),
		Frame::SignedOut { here } => desk(Fragment::new().with(screens::signed_out(&here))),
		Frame::SessionFailed(error) => {
			desk(Fragment::new().with(screens::session_failed(*console, &error)))
		}
		Frame::InviteRequired { email, waitlisted } => {
			let sheet = screens::invite::InviteSheet::read(console, None, email, waitlisted);
			desk(Fragment::new().with(screens::invite::view(console, navigation, &sheet)))
		}
		Frame::NotFound => screens::not_found(),
		Frame::SignedIn(chrome) => signed_in(console, &chrome, children),
	}
}

fn signed_in(console: &Console, chrome: &Chrome, children: Children) -> Element {
	let console = *console;
	let turned = console.turned;
	let typing = console.typing;

	// No single-character key acts from just anywhere: the rail's filter is
	// a Tab stop like any other, and "W" turns a card only from the card's
	// own control (WCAG 2.1.4).
	View()
		.class(style::SHELL)
		.test_id("console")
		.on_key(move |key| {
			// While someone types in a field, every key is the field's.
			if typing.get_untracked() {
				return EventOutcome::Unhandled;
			}

			if key.is("w", false, false, false) || key.is("W", false, false, false) {
				return if turned.turn_focused() {
					EventOutcome::Handled
				} else {
					EventOutcome::Unhandled
				};
			}

			// Like "W", every card turns only from a card's own control, so
			// the letter is never taken from the rest of the page.
			if (key.is("W", false, false, true) || key.is("w", false, false, true))
				&& turned.has_focus()
			{
				turned.turn_all();
				return EventOutcome::Handled;
			}

			if key.is("Escape", false, false, false) && turned.turn_back_all() {
				return EventOutcome::Handled;
			}

			EventOutcome::Unhandled
		})
		// The first Tab stop, off screen until it has focus. A link to the
		// page, so it works before the script has loaded; once it has, the
		// press lands on the page's heading instead.
		.child(
			Pressable("Skip to the page")
				.href("#page")
				.class(style::BUTTON_SECONDARY)
				.test_id("skip-to-page")
				.on_press(crate::focus::skip_to_page)
				.child(Text("Skip to the page")),
		)
		.child(top_bar(&console, chrome))
		.child(View().class(style::RULE_ACROSS).aria_hidden(true))
		.child(
			View()
				.class("flex-1 flex-row min-h-0")
				.child(rail(&console, chrome))
				.child(
					View()
						.class("hidden md:flex")
						.class(style::RULE_DOWN)
						.aria_hidden(true),
				)
				.child(
					// On a short screen (or one zoomed far in) the page scrolls as a
					// whole, the bars with it (`style::document_css`).
					ScrollView().class("flex-1").test_id("page-scroll").child(
						View()
							.id("page")
							.tab_index(-1)
							.class(style::CONTENT)
							.role(Role::Main)
							.children(children),
					),
				),
		)
		.child(
			View()
				.class("flex md:hidden")
				.class(style::RULE_ACROSS)
				.aria_hidden(true)
				.test_id("tab-rule"),
		)
		.child(tab_bar(chrome))
}

#[expect(clippy::too_many_lines, reason = "one bar, from its start to its end")]
fn top_bar(console: &Console, chrome: &Chrome) -> Element {
	let organization = chrome.organization.as_ref();
	let home = organization.map_or_else(
		|| "/organizations".to_owned(),
		|org| format!("/{}", org.slug),
	);
	let shipping = organization.and_then(|_| {
		ShippingChip {
			in_flight: crate::data::InFlight::NotAvailable,
		}
		.build()
	});
	let cost = organization.map(|org| {
		// On Billing it leads to the page you're on, and says so.
		CostMeter {
			plan: org.plan.clone(),
			spend: crate::data::Spend::NotAvailable,
			href: Some(format!("/{}/settings/billing", org.slug)),
			current: matches!(chrome.route, Route::OrgBilling(_)),
		}
		.build()
	});
	let offline = OfflineChip {
		connection: console.connection.get(),
	}
	.build();
	// On a project's pages, the project after the organisation, and on an
	// environment's, its pill: each a link up. On a phone only the deepest
	// place shows, so the bar never squeezes one name over another.
	let in_project = organization
		.and_then(|org| project_in(&chrome.route).filter(|(slug, _)| *slug == org.slug));
	let in_environment = environment_in(&chrome.route).is_some();
	// A page about the person or the whole cloud belongs to no
	// organisation: the bar names the product, and the rail keeps the
	// organisation last on screen to go back to.
	let own_page = matches!(
		chrome.route,
		Route::Account | Route::Organizations | Route::Operator
	);

	// A phone has room for one crumb: the page above this one, so the bar
	// is the way up rather than the heading again.
	let crumb: Option<(Option<Element>, Element)> = organization.filter(|_| !own_page).map(|org| {
		let current = in_project.is_none() && matches!(chrome.route, Route::Org(_));
		// Billing and Settings are tabs of their own wherever the tab bar
		// carries them, below 768px: there the organisation beside them
		// isn't the way back, so it's named, not linked, and leads up
		// from 768px, beside the rail.
		let tab_page = matches!(chrome.route, Route::OrgBilling(_) | Route::OrgSettings(_));
		// It gives way before the project's name, which on an
		// environment's pages shows nowhere else. There, below 1280px,
		// it leaves the bar to the project and the environment, as a
		// phone's bar leaves it to the project, so neither name is cut;
		// from 768px the rail names the organisation.
		let mut crumb = Pressable(format!("{}: projects", org.name))
			.href(home.clone())
			// From 640px to 1279px (`style::document_css`) it keeps
			// whole, leaving the project 11rem, so the "/" after it follows
			// its words and the project's name, the page's own, wraps
			// instead; past that it wraps, never under its longest word.
			// From 1280px, it gives way first.
			.class("min-h-11 min-w-0 px-1.5 -mx-1.5 flex-row items-center cursor-pointer shrink-3")
			.class(style::PRESS)
			.test_id("crumb-org")
			.class(if in_environment {
				"hidden xl:flex"
			} else if tab_page {
				"hidden md:flex"
			} else if in_project.is_some() {
				// Beside the rail, which names it, the project's name
				// has the trail to itself until 1280px.
				"flex md:hidden xl:flex"
			} else {
				"flex"
			})
			.child(crumb_words(
				Text(org.name.clone())
					.class(style::CARD_TITLE)
					.class("truncate"),
				current,
				// Below the rail, the way up on its own unless the
				// project follows it.
				in_project.is_none(),
			));

		if current {
			crumb = crumb.aria_current(Current::Page);
		}

		let named = tab_page.then(|| {
			Text(org.name.clone())
				.class(style::CARD_TITLE)
				.class("truncate min-w-0 flex md:hidden")
				.test_id("crumb-text")
		});

		(named, crumb)
	});
	let project = in_project
		.map(|(org, project)| {
			let name = match &chrome.projects {
				Load::Ready(projects) => projects
					.iter()
					.find(|summary| summary.slug == project)
					.map_or_else(|| project.to_owned(), |summary| summary.name.clone()),
				_ => project.to_owned(),
			};

			// From 640px to 1279px its name takes up to three lines, in
			// the room the organisation leaves it.
			let mut link = Pressable(format!("{name}: overview"))
				.href(format!("/{org}/{project}"))
				.class("min-h-11 min-w-0 px-1.5 -mx-1.5 flex-row items-center cursor-pointer shrink").class(style::PRESS)
				.class(if in_environment {
					"flex"
				} else {
					"hidden sm:flex"
				})
				.child(crumb_words(
					Text(name).class(style::CARD_TITLE).class("truncate"),
					!in_environment,
					false,
				));

			if !in_environment {
				link = link.aria_current(Current::Page);
			}

			let mut crumbs = vec![
				Text("/")
					.class(style::SECONDARY)
					.class(if in_environment {
						"hidden xl:flex shrink-0 mx-1"
					} else {
						"hidden sm:flex md:hidden xl:flex shrink-0 mx-1"
					})
					.aria_hidden(true),
				link,
			];

			// On an environment's pages, the environment: on one such as
			// Users the way back to its overview, and on the overview the
			// place you are, so its three tabs share one trail. A phone
			// shows only the project, the way up.
			if let Some((_, _, env)) = environment_in(&chrome.route) {
				let overview = matches!(chrome.route, Route::OrgProjectEnv(_));
				// A crumb like the others: the pills are the switcher's.
				crumbs.push(
					Text("/")
						.class(style::SECONDARY)
						.class("hidden sm:flex shrink-0 mx-1")
						.aria_hidden(true),
				);
				crumbs.push(
					Pressable(format!("{env}: overview"))
						.href(format!("/{org}/{project}/{env}"))
						// The environment's name is short and the place you
						// are: it keeps whole, and the names before it give
						// way first.
						.class("min-h-11 min-w-0 max-w-[9rem] xl:max-w-[16rem] px-1.5 -mx-1.5 hidden sm:flex flex-row items-center cursor-pointer shrink-0").class(style::PRESS)
						.aria_current(if overview {
							Current::Page
						} else {
							Current::Location
						})
						.child(crumb_words(
							Text(env.to_owned()).class(style::CARD_TITLE).class("truncate"),
							overview,
							false,
						)),
				);
			}

			crumbs
		})
		.unwrap_or_default();

	let (email, picture) = match &chrome.me {
		Load::Ready(me) => (
			me.email.clone(),
			first_organization(me)
				.filter(|own| own.personal)
				.and_then(|own| own.picture.clone()),
		),
		_ => (None, None),
	};

	View()
		.class(style::TOP_BAR)
		.role(Role::Banner)
		.test_id("top-bar")
		.child(
			Pressable("LeptosKit Cloud: your projects")
				.href(home)
				.class(style::TARGET)
				.class(style::PRESS)
				.child(mark(30.0)),
		)
		.child({
			// A trail only when there's one: an empty landmark is noise.
			// It starts where the product's name does on a page of no
			// organisation, about 12px from the mark, inside its target.
			let trail = View().class("flex-1 min-w-0 -ml-1.5 flex-row items-center gap-1 sm:gap-2");
			if own_page {
				// The page's own heading says it on a phone, where the bar
				// leads up instead: Operator and Your organisations are
				// listed on the account page, which the Account tab opens.
				let up = matches!(chrome.route, Route::Operator | Route::Organizations).then(|| {
					Pressable("Account")
						.href("/account")
						// Below the rail there's no avatar, so the way up
						// stays.
						.class("min-h-11 min-w-0 px-1.5 -mx-1.5 flex md:hidden flex-row items-center cursor-pointer shrink").class(style::PRESS)
						.child(crumb_words(
							Text("Account").class(style::CARD_TITLE).class("truncate"),
							false,
							true,
						))
				});
				trail
					// A page that belongs to no organisation has no trail: the
					// bar carries the product's name beside its mark, as a
					// sheet's masthead does, rather than the page's heading
					// again. A phone's bar on Operator and Your organisations
					// leads up instead.
					.child(
						// The lockup a sheet's masthead has: the name about
						// 12px from the mark (the trail starts there).
						Text("LeptosKit Cloud")
							.class(style::WORDMARK)
							.class(if up.is_some() {
								"truncate hidden md:flex"
							} else {
								"truncate flex"
							})
							.aria_hidden(true),
					)
					.children(up)
			} else if crumb.is_some() || !project.is_empty() {
				// Below 768px, Billing and Settings only name the
				// organisation: it stays out of the trail's landmark, which
				// shows from 768px with the linked crumb in it, so no width
				// lists a landmark with nothing in it.
				let (named, crumb) = crumb.map_or((None, None), |(named, crumb)| (named, Some(crumb)));
				if let Some(named) = named {
					trail.child(named).child(
						View()
							.class("hidden md:flex flex-1 min-w-0 flex-row items-center gap-2")
							.role(Role::Navigation)
							.accessibility_label("Where you are")
							.children(crumb)
							.children(project),
					)
				} else {
					trail
						.role(Role::Navigation)
						.accessibility_label("Where you are")
						.children(crumb)
						.children(project)
				}
			} else {
				trail
			}
		})
		.child(offline)
		.children(shipping)
		// The plan is an organisation's: pages about the person, or the
		// whole cloud, don't show one. Below the rail the tab bar has
		// Billing and Account's More has Docs, so the bar leaves its room
		// to the trail, whose names then keep whole.
		.children(
			cost.filter(|_| !own_page)
				.map(|cost| View().class("hidden md:flex").child(cost)),
		)
		.child(
			View()
				.class("hidden md:flex")
				.child(crate::components::link("Docs ↗", crate::DOCS_URL)),
		)
		// The appearance at every width: a phone's bar has room for it
		// beside its one crumb, so it's never a scroll away.
		.child(theme_toggle(console))
		.child(
			View()
				.class("hidden md:flex")
				.child(account_button(email.as_deref(), picture.as_deref(), &chrome.route)),
		)
}

/// The person's picture, or their initial, in a circle, to `/account`.
fn account_button(email: Option<&str>, picture: Option<&str>, route: &Route) -> Element {
	// On the account page the circle is ringed in ink, as the current tab's
	// mark is, so it says where the person is to the eye as well.
	let here = *route == Route::Account;
	let mut link = Pressable("Your account")
		.href("/account")
		.class(style::TARGET)
		// Its focus ring is round, as the avatar is.
		.class(style::ROUND)
		.class(style::PRESS)
		.child(
			View()
				.class(if here {
					style::AVATAR_CURRENT
				} else {
					style::AVATAR
				})
				.test_id("account-avatar")
				.child(avatar(
					Subject::Person,
					email.unwrap_or_default(),
					picture,
					if here { 24 } else { 32 },
				)),
		);

	if here {
		link = link.aria_current(Current::Page);
	}

	link
}

fn rail(console: &Console, chrome: &Chrome) -> Element {
	let organizations = match &chrome.me {
		Load::Ready(me) => me.organizations.len(),
		_ => 0,
	};

	let operator = operator_item(console, chrome);
	let Some(organization) = &chrome.organization else {
		return View()
			.class(style::RAIL)
			.role(Role::Navigation)
			.accessibility_label("Console")
			.children(matches!(chrome.me, Load::Loading).then(|| {
				screens::loading(
					"Loading your organisations",
					&["h-11 w-full", "h-11 w-full"],
				)
			}))
			.children(operator);
	};
	let projects_href = format!("/{}", organization.slug);
	let on_projects = matches!(&chrome.route, Route::Org(route) if route.org == organization.slug);
	let switch = (organizations > 1).then(|| {
		rail_item(
			console.focus,
			"rail-switch",
			"Your organisations",
			"Your organisations",
			ICON_SWITCH,
			"/organizations",
			chrome.route == Route::Organizations,
		)
	});

	// The landmark says whose it is, so the name over it isn't a bare word
	// to a screen reader.
	View()
		.class(style::RAIL)
		.role(Role::Navigation)
		.accessibility_label(format!("Console: {}", organization.name))
		.child(
			View()
				.class("flex-row items-center gap-2 px-3 min-h-11")
				.aria_hidden(true)
				.child(avatar(
					if organization.personal {
						Subject::Person
					} else {
						Subject::Logo
					},
					&organization.name,
					organization.picture.as_deref(),
					24,
				))
				// Whole, over two lines if it must: beside the page from 768px,
				// the top bar leaves the organisation's name to the rail.
				.child(
					Text(organization.name.clone())
						.class(style::CARD_TITLE)
						.class(style::RAIL_WORDS)
						.test_id("rail-words"),
				),
		)
		.children(switch)
		.child(rail_item(
			console.focus,
			"rail-projects",
			"Projects",
			"Projects",
			ICON_APPS,
			&projects_href,
			on_projects,
		))
		// The filter sits over the list it filters, and only once there's
		// a list to filter.
		.children(
			matches!(&chrome.projects, Load::Ready(projects) if projects.len() > 3)
				.then(|| filter(console)),
		)
		.children(rail_projects(console, chrome, &organization.slug))
		// Only for those who may make one.
		.children(
			organization
				.role
				.allows(leptoskit_cloud::access::Permission::CreateProject)
				.then(|| {
					rail_item(
						console.focus,
						"rail-new",
						"New project",
						"New project",
						ICON_PLUS,
						&format!("/{}/new", organization.slug),
						matches!(&chrome.route, Route::OrgNew(route) if route.org == organization.slug),
					)
				}),
		)
		.child(rail_group(
			// Someone's own account isn't an organisation to them.
			if screens::organization::is_own_account(organization) {
				"Personal account"
			} else {
				"Organisation"
			},
			// A contributor works on projects, and has no part in its bill.
			on_the_team(organization)
				.then(|| {
					rail_item(
						console.focus,
						"rail-billing",
						"Billing",
						"Billing",
						ICON_BILLING,
						&format!("/{}/settings/billing", organization.slug),
						matches!(&chrome.route, Route::OrgBilling(route) if route.org == organization.slug),
					)
				})
				.into_iter()
				.chain([rail_item(
					console.focus,
					"rail-organization",
					// As the phone's tab names it: starting with the word shown.
					&format!("Settings for {}", organization.name),
					"Settings",
					ICON_PEOPLE,
					&format!("/{}/settings/organization", organization.slug),
					matches!(&chrome.route, Route::OrgSettings(route) if route.org == organization.slug),
				)])
				.collect(),
		))
		.children(
			operator
				.into_iter()
				.map(|operator| rail_group("This cloud", vec![operator])),
		)
}

/// Whether the person is in the organisation itself, and not only on some
/// of its projects as a contributor is.
fn on_the_team(organization: &OrganizationSummary) -> bool {
	organization
		.role
		.allows(leptoskit_cloud::access::Permission::ViewMembers)
}

/// A group of the rail's entries under its name, in capitals under a rule.
/// A screen reader hears the group by its name, as the rule and the
/// capitals show it.
fn rail_group(name: &str, items: Vec<Element>) -> Element {
	View()
		.class("flex-col gap-1")
		.role(Role::Group)
		.accessibility_label(name)
		.child(
			View()
				.class("flex-col gap-2 pt-3")
				.aria_hidden(true)
				.child(View().class(style::RULE_ACROSS))
				.child(
					View()
						.class("px-3 pt-1")
						.child(Text(name.to_owned()).class(style::GROUP_LABEL)),
				),
		)
		.children(items)
}

/// Whether the person runs the cloud, so the console offers the operator
/// screen.
fn runs_the_cloud(chrome: &Chrome) -> bool {
	matches!(&chrome.me, Load::Ready(me) if me.operator)
}

/// The rail's way to the operator screen, for operators only.
fn operator_item(console: &Console, chrome: &Chrome) -> Option<Element> {
	runs_the_cloud(chrome).then(|| {
		rail_item(
			console.focus,
			"rail-operator",
			"Operator",
			"Operator",
			ICON_OPERATOR,
			"/operator",
			chrome.route == Route::Operator,
		)
	})
}

fn filter(console: &Console) -> Element {
	let filter = console.filter;
	let typing = console.typing;
	let input = TextInput()
		.submit_label(SubmitLabel::Search)
		.value(filter.get())
		.placeholder("Filter")
		.on_change(move |text: &str| filter.set(text.to_owned()))
		.on(NativeEventSlot::Focus, move |_| {
			typing.set(true);
			EventOutcome::Unhandled
		})
		.on(NativeEventSlot::Blur, move |_| {
			typing.set(false);
			EventOutcome::Unhandled
		})
		.on_key(move |key| {
			if key.is("Escape", false, false, false) {
				filter.set(String::new());
				return EventOutcome::Handled;
			}

			EventOutcome::Unhandled
		});

	View().class("hidden md:flex").child(
		View()
			.class(style::INPUT)
			.class(style::RAIL_FILTER)
			.test_id("rail-filter")
			.child(icon(ICON_SEARCH))
			.child(
				input
					.id("rail-filter")
					.aria_label("Filter projects")
					.class(style::RAIL_FILTER_INPUT),
			),
	)
}

fn rail_projects(console: &Console, chrome: &Chrome, organization: &str) -> Option<Element> {
	// Named for screen readers, which skip the caption above it.
	let list = View()
		.class("flex-col gap-1")
		.role(Role::List)
		.accessibility_label("Projects");

	Some(match &chrome.projects {
		Load::Loading => list.child(screens::loading(
			"Loading projects",
			&["h-11 w-full", "h-11 w-full"],
		)),
		Load::Failed(error) => list.child(View().class("px-3").child(crate::components::problem(
			format!("Projects didn't load. {error}"),
		))),
		Load::Ready(projects) => {
			let needle = chrome.filter.trim().to_lowercase();
			let shown: Vec<&ProjectSummary> = projects
				.iter()
				.filter(|project| {
					needle.is_empty()
						|| project.name.to_lowercase().contains(&needle)
						|| project.slug.contains(&needle)
				})
				.collect();

			// No projects at all: no empty list for a screen reader to
			// count, nor a gap in the rail; the page has the empty state.
			if projects.is_empty() {
				return None;
			}

			// Always there, so a filter that matches nothing is heard.
			let matches = Status(if shown.is_empty() && !needle.is_empty() {
				format!("No projects match “{}”.", chrome.filter.trim())
			} else {
				String::new()
			})
			.class(style::MUTED)
			.class("px-3");

			if shown.is_empty() {
				return Some(View().class("flex-col gap-1").child(list).child(matches));
			}

			let list = list.children(shown.into_iter().map(|project| {
				let href = format!("/{organization}/{}", project.slug);
				let id = format!("rail-project-{}", project.slug);
				let current = project_in(&chrome.route)
					.is_some_and(|(org, slug)| org == organization && slug == project.slug);
				let mut item = Pressable(project.name.clone())
					.href(href)
					.class(if current {
						style::RAIL_ITEM_CURRENT
					} else {
						style::RAIL_ITEM
					})
					.child(avatar(
						Subject::Logo,
						&project.name,
						project.picture.as_deref(),
						20,
					))
					.child(
						Text(project.name.clone())
							.class(style::RAIL_WORDS)
							.test_id("rail-words"),
					);

				// The overview is the project's page; on one of its
				// environments' pages the project is where the person is.
				if current {
					item = item.aria_current(if matches!(chrome.route, Route::OrgProject(_)) {
						Current::Page
					} else {
						Current::Location
					});
				}

				View()
					.role(Role::ListItem)
					.child(focus_ring(console.focus, &id, item).class("w-full"))
			}));

			View().class("flex-col gap-1").child(list).child(matches)
		}
	})
}

fn rail_item(
	focus: RwSignal<Option<String>>,
	id: &str,
	label: &str,
	words: &str,
	path: &str,
	href: &str,
	current: bool,
) -> Element {
	let mut item = Pressable(label)
		.href(href)
		.class(if current {
			style::RAIL_ITEM_CURRENT
		} else {
			style::RAIL_ITEM
		})
		.child(icon(path))
		.child(Text(words).class(style::RAIL_WORDS).test_id("rail-words"));

	if current {
		item = item.aria_current(Current::Page);
	}

	focus_ring(focus, id, item).class("w-full")
}

fn tab_bar(chrome: &Chrome) -> Element {
	let apps = chrome.organization.as_ref().map_or_else(
		|| "/organizations".to_owned(),
		|org| format!("/{}", org.slug),
	);
	// A tab is the page only on its own page; on the pages under it, it
	// marks where they are, so the trail's current page is the one page.
	let on_apps = match chrome.route {
		Route::Org(_) => Some(Current::Page),
		Route::OrgNew(_)
		| Route::OrgProject(_)
		| Route::OrgProjectSettings(_)
		| Route::OrgProjectEnv(_)
		| Route::EnvUsers(_)
		| Route::EnvUser(_)
		| Route::EnvOrganizations(_)
		| Route::EnvOrganization(_) => Some(Current::Location),
		_ => None,
	};

	// Your organisations and the operator page sit under Account.
	let on_account = match chrome.route {
		Route::Account => Some(Current::Page),
		Route::Organizations | Route::Operator => Some(Current::Location),
		_ => None,
	};

	let page = |current: bool| current.then_some(Current::Page);
	let organization = chrome.organization.as_ref();

	View()
		.class(style::TAB_BAR)
		.role(Role::Navigation)
		.accessibility_label("Sections")
		.test_id("tab-bar")
		.child(tab("Projects", "Projects", ICON_APPS, &apps, on_apps))
		.children(organization.filter(|org| on_the_team(org)).map(|org| {
			tab(
				"Billing",
				"Billing",
				ICON_BILLING,
				&format!("/{}/settings/billing", org.slug),
				page(matches!(&chrome.route, Route::OrgBilling(_))),
			)
		}))
		.children(organization.map(|org| {
			// "Settings", as the rail's Organisation group says it: the
			// longer word doesn't fit a 360px phone's tab. Its name says
			// whose, so it isn't heard as the person's own, under Account.
			tab(
				"Settings",
				&format!("Settings for {}", org.name),
				ICON_PEOPLE,
				&format!("/{}/settings/organization", org.slug),
				page(matches!(&chrome.route, Route::OrgSettings(_))),
			)
		}))
		.child(tab(
			"Account",
			"Account",
			ICON_ACCOUNT,
			"/account",
			on_account,
		))
}

/// A tab showing `label`, named `name`, which starts with it; `current`
/// when it's where the person is.
fn tab(label: &str, name: &str, path: &str, href: &str, current: Option<Current>) -> Element {
	let marked = current.is_some();
	let mut tab = Pressable(name)
		.href(href)
		.class(if marked {
			style::TAB_CURRENT
		} else {
			style::TAB
		})
		.child(if marked {
			View().class(style::TAB_BAR_MARK)
		} else {
			View().class(style::TAB_BAR_SPACE)
		})
		.child(icon(path))
		// Two lines if it must, never cut, under larger text or wider
		// spacing.
		.child(
			Text(label)
				.class(style::TAB_LABEL)
				.test_id("tab-label")
				.aria_hidden(true),
		);

	if let Some(current) = current {
		tab = tab.aria_current(current);
	}

	tab
}

/// A crumb's words, with a faint line under them at rest when they lead
/// somewhere else, as a link's do; none under the page you're on. `alone`
/// is a crumb that has no other after it until the rail comes at 768px.
fn crumb_words(words: Element, current: bool, alone: bool) -> Element {
	let words = if current {
		words
	} else {
		words.class(style::LINK_HOVER)
	};

	let words = View()
		.class("min-w-0 shrink flex-col gap-0.5")
		// On a phone a long name takes up to three lines rather than an
		// ellipsis, so the page above is named whole; in a browser it's
		// underlined line by line, as links are (`style::document_css`).
		.child(words.test_id("crumb-text"))
		.children((!current).then(|| {
			View()
				.class(style::CRUMB_LINE)
				.test_id("crumb-line")
				.aria_hidden(true)
		}));

	if current {
		return words;
	}

	// A phone shows one crumb, the page above: its back arrow says it's
	// the way up, not the page's title. Up to the rail, a crumb with no
	// other after it keeps its arrow, so it never reads as the page's name.
	// The arrow keeps to the first line when a long name takes more.
	View()
		.class("min-w-0 shrink flex-row items-start gap-1")
		.child(
			View()
				.class(if alone {
					"flex md:hidden shrink-0 mt-1.5"
				} else {
					"flex sm:hidden shrink-0 mt-1.5"
				})
				.class(style::ICON_INK)
				.aria_hidden(true)
				.child(crate::components::glyph(crate::components::ICON_BACK)),
		)
		.child(words)
}
