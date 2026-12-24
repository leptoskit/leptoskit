//! The console as a web app: rendered on the server, hydrated in the
//! browser, with one tree of leptoskit components for both.

use leptoskit::native::remember::ScreenState;
use leptoskit::reactive::Effect;
use leptoskit::reactive::Get as _;
use leptoskit::reactive::GetUntracked as _;
use leptoskit::reactive::GetValue as _;
use leptoskit::reactive::Set as _;
use leptoskit::reactive::SetValue as _;
use leptoskit::reactive::StoredValue;
use leptoskit::reactive::on_cleanup;
use leptoskit::reactive::provide_context;
#[cfg(feature = "ssr")]
use leptoskit::reactive::use_context;
use leptoskit::rpc::client::LiveState;

use crate::components::Connection;
use crate::console::Console;
use crate::routes::Navigation;
use crate::routes::Route;

/// The route the browser or the request is on.
fn navigation() -> Navigation {
	#[cfg(target_arch = "wasm32")]
	{
		Navigation::from_browser().unwrap_or_else(|_| Navigation::new(Route::Home))
	}

	#[cfg(all(not(target_arch = "wasm32"), feature = "ssr"))]
	{
		leptoskit_router::ssr::navigation_from_request::<Route>()
			.unwrap_or_else(|_| Navigation::new(Route::Home))
	}

	#[cfg(all(not(target_arch = "wasm32"), not(feature = "ssr")))]
	{
		Navigation::new(Route::Home)
	}
}

/// Where the console is, as the address bar shows it: the request's `Host`
/// on the server and the page's host in the browser, so both render the
/// same words.
fn host() -> String {
	#[cfg(target_arch = "wasm32")]
	{
		web_sys::window()
			.and_then(|window| window.location().host().ok())
			.unwrap_or_default()
	}

	#[cfg(all(not(target_arch = "wasm32"), feature = "ssr"))]
	{
		use_context::<leptoskit::server::axum::http::request::Parts>()
			.and_then(|parts| {
				parts
					.headers
					.get(leptoskit::server::axum::http::header::HOST)
					.and_then(|host| host.to_str().ok())
					.map(str::to_owned)
			})
			.unwrap_or_default()
	}

	#[cfg(all(not(target_arch = "wasm32"), not(feature = "ssr")))]
	{
		String::new()
	}
}

/// The document's title for `route`: the page, then where it is, then the
/// product, so a tab and a screen reader's announcement both say where the
/// person is.
#[must_use]
pub fn page_title(route: &Route) -> String {
	let page = match route {
		Route::Home => return "LeptosKit Cloud".to_owned(),
		Route::Account => "Your account".to_owned(),
		Route::Device(_) => "Sign in a terminal".to_owned(),
		Route::Invitations(_) => "Enter your invite code".to_owned(),
		Route::Operator => "Operator".to_owned(),
		Route::Organizations => "Your organisations".to_owned(),
		Route::SignIn(_) => "Sign in".to_owned(),
		Route::SignInEmail(_) => "Check your email".to_owned(),
		Route::Welcome => "Ship your first app".to_owned(),
		Route::Join(_) => "Join an organisation".to_owned(),
		Route::Setup(_) => "Set up single sign-on".to_owned(),
		Route::Org(route) => format!("Projects · {}", route.org),
		Route::OrgNew(route) => format!("New project · {}", route.org),
		Route::OrgBilling(route) => format!("Billing · {}", route.org),
		Route::OrgSettings(route) => format!("Organisation settings · {}", route.org),
		Route::OrgProject(route) => format!("{} · {}", route.project, route.org),
		Route::OrgProjectSettings(route) => {
			format!("Project settings · {} · {}", route.project, route.org)
		}
		Route::OrgProjectEnv(route) => format!("{} · {}", route.env, route.project),
		Route::EnvUsers(route) => format!("App users · {} {}", route.project, route.env),
		Route::EnvUser(route) => format!("App user · {} {}", route.project, route.env),
		Route::EnvOrganizations(route) => {
			format!("App organisations · {} {}", route.project, route.env)
		}
		Route::EnvOrganization(route) => {
			format!("App organisation · {} {}", route.project, route.env)
		}
		Route::NotFound(_) => "Page not found".to_owned(),
	};

	format!("{page} · LeptosKit Cloud")
}

/// The tab's title for `route` as the console shows it: "Page not found"
/// when the organisation, project or environment in the address isn't there
/// for this person, as the page itself says.
#[must_use]
pub fn shown_title(console: &Console, route: &Route) -> String {
	use crate::console::Load;
	use crate::screens::environment::EnvironmentFrame;
	use crate::screens::project::ProjectPage;
	use crate::screens::project_settings::SettingsPage;

	let missing = match route {
		Route::Org(_) | Route::OrgNew(_) | Route::OrgBilling(_) | Route::OrgSettings(_) => {
			matches!(
				console.me(),
				Load::Ready(me) if crate::shell::current_organization(route, &me).is_none()
			)
		}
		Route::OrgProject(project) => {
			matches!(
				ProjectPage::read(console, project),
				ProjectPage::NotFound(_)
			)
		}
		Route::OrgProjectSettings(settings) => {
			matches!(
				SettingsPage::read(console, settings),
				SettingsPage::NotFound(_)
			)
		}
		Route::OrgProjectEnv(_)
		| Route::EnvUsers(_)
		| Route::EnvUser(_)
		| Route::EnvOrganizations(_)
		| Route::EnvOrganization(_) => {
			matches!(
				EnvironmentFrame::read(console, route),
				EnvironmentFrame::NotFound(_)
			)
		}
		_ => false,
	};

	if missing {
		return "Page not found · LeptosKit Cloud".to_owned();
	}

	// Signed out, the invite page is the sign-in sheet, and says so.
	if matches!(route, Route::Invitations(_))
		&& matches!(console.who(), crate::console::Who::SignedOut)
	{
		return "Sign in · LeptosKit Cloud".to_owned();
	}

	// Organisations and projects are named as their pages name them, by
	// their names; an environment's name is its slug.
	let organization = |slug: &str| match console.me() {
		Load::Ready(me) => me
			.organizations
			.iter()
			.find(|organization| organization.slug == slug)
			.map_or_else(|| slug.to_owned(), |organization| organization.name.clone()),
		_ => slug.to_owned(),
	};

	// An environment's page knows its project by its own query, before the
	// rail's list has loaded.
	let framed = match route {
		Route::OrgProjectEnv(_)
		| Route::EnvUsers(_)
		| Route::EnvUser(_)
		| Route::EnvOrganizations(_)
		| Route::EnvOrganization(_) => match EnvironmentFrame::read(console, route) {
			EnvironmentFrame::Environment(place) => Some(place.project.name.clone()),
			_ => None,
		},

		_ => None,
	};

	let project = |slug: &str| {
		if let Some(name) = &framed {
			return name.clone();
		}

		console
			.projects
			.data()
			.and_then(|projects| {
				projects
					.into_iter()
					.find(|project| project.slug == slug)
					.map(|project| project.name)
			})
			.unwrap_or_else(|| slug.to_owned())
	};

	let page = match route {
		Route::Org(route) => format!("Projects · {}", organization(&route.org)),
		Route::OrgNew(route) => format!("New project · {}", organization(&route.org)),
		Route::OrgBilling(route) => format!("Billing · {}", organization(&route.org)),
		Route::OrgSettings(route) => {
			format!("Organisation settings · {}", organization(&route.org))
		}
		Route::OrgProject(route) => {
			format!("{} · {}", project(&route.project), organization(&route.org))
		}
		Route::OrgProjectSettings(route) => format!(
			"Project settings · {} · {}",
			project(&route.project),
			organization(&route.org)
		),
		Route::OrgProjectEnv(route) => format!("{} · {}", route.env, project(&route.project)),
		Route::EnvUsers(route) => format!("App users · {} {}", project(&route.project), route.env),
		Route::EnvUser(route) => format!("App user · {} {}", project(&route.project), route.env),
		Route::EnvOrganizations(route) => {
			format!(
				"App organisations · {} {}",
				project(&route.project),
				route.env
			)
		}
		Route::EnvOrganization(route) => {
			format!(
				"App organisation · {} {}",
				project(&route.project),
				route.env
			)
		}
		_ => return page_title(route),
	};

	format!("{page} · LeptosKit Cloud")
}

/// Installs the console's `QueryClient`, `Navigation`, and `Console` once on
/// the current reactive owner, returning the navigation and console handles.
#[must_use]
pub fn init_console() -> (Navigation, Console) {
	leptoskit::query::QueryClient::new().provide();
	let navigation = navigation();
	provide_context(navigation.clone());
	// This runs once, inside the page's first build, and a page lets go of
	// what its next build doesn't ask for again. So what the console
	// remembers, such as where focus goes next, is kept apart from the page,
	// for as long as the console runs.
	let kept = ScreenState::new();
	let console = kept.build(|| Console::new(&navigation, host())).provide();
	on_cleanup(move || drop(kept));

	(navigation, console)
}

/// What only the browser knows: that the page is live, so the server's page
/// and the browser's first render agree; and whether the live connection
/// is up, for the offline chip. Offline counts only after the connection
/// has been open: before that there's nothing to say.
pub fn start_live(console: &Console) {
	let console = *console;
	console.mounted.set(true);
	crate::components::theme_toggle::start(&console);

	// The tab's title follows the page as the person moves between pages,
	// and after a move focus goes to the new page's heading, so a screen
	// reader says where they are and the next Tab starts on the page.
	#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
	if let Some(navigation) = leptoskit::reactive::use_context::<Navigation>() {
		// The title also follows what loads ("Page not found" once the
		// organisation turns out not to be there), so it has its own
		// effect: a refetch retitles the tab and never moves focus.
		{
			let navigation = navigation.clone();
			Effect::new(move |_| {
				let title = shown_title(&console, &navigation.current());
				if let Some(document) = web_sys::window().and_then(|window| window.document()) {
					document.set_title(&title);
				}
			});
		}

		// Focus moves only when the page does.
		Effect::new(move |moved: Option<()>| {
			// A page that leads with a field puts focus there instead,
			// once: the emailed code's field, or the terminal's code.
			let leads_with_field = match navigation.current() {
				Route::SignInEmail(_) => true,
				Route::Device(device) => device.user_code.is_none(),
				_ => false,
			};
			if leads_with_field {
				console.field_focus.request();
			} else if moved.is_some() {
				crate::focus::heading_soon();
			}
		});
	}

	let live = leptoskit::rpc::client::use_live_status();
	let was_live = StoredValue::new(false);
	Effect::new(move |_| {
		let connection = match live.get().state {
			LiveState::Live { .. } => {
				was_live.set_value(true);
				Connection::Fine
			}
			LiveState::Reconnecting { next_in, .. } => Connection::Reconnecting { next_in },
			LiveState::Offline if was_live.get_value() => Connection::Offline,
			LiveState::Connecting | LiveState::Offline => Connection::Fine,
		};

		if console.connection.get_untracked() != connection {
			console.connection.set(connection);
		}
	});
}

/// Renders the console for SSR: populates the document's `<head>` metadata
/// (tokens, fonts, favicon, title) on each Async SSR pass, reuses the request
/// owner's `Navigation` and `Console` across settlement passes, and returns
/// the current route's page.
#[cfg(feature = "ssr")]
#[must_use]
pub fn render_ssr() -> leptoskit::web::HtmlNode {
	let navigation = use_context::<Navigation>().unwrap_or_else(|| init_console().0);

	if let Some(meta) = leptoskit::web::MetaContext::current() {
		let title = use_context::<Console>().map_or_else(
			|| page_title(&navigation.current()),
			|console| shown_title(&console, &navigation.current()),
		);
		meta.set_title(title);
		// Cover the whole screen, so the tab bar's safe-area padding works
		// on phones with a home indicator; an open keyboard shrinks the
		// frame, so a low field and the top bar both stay in view.
		meta.set_meta(
			"viewport",
			"width=device-width, initial-scale=1, viewport-fit=cover, \
			 interactive-widget=resizes-content",
		);
		meta.set_meta("color-scheme", "light dark");
		// A phone's browser bar takes the top bar's surface, in each scheme.
		for (scheme, appearance) in [
			("light", crate::style::Appearance::Light),
			("dark", crate::style::Appearance::Dark),
		] {
			meta.add_head_node(
				leptoskit::web::html::meta()
					.attr("name", "theme-color")
					.attr("media", format!("(prefers-color-scheme: {scheme})"))
					.attr("content", crate::style::surface(appearance)),
			);
		}
		meta.add_link(
			leptoskit::web::html::link()
				.attr("rel", "icon")
				.attr("type", "image/svg+xml")
				.attr("href", crate::style::FAVICON_PATH),
		);

		// Both faces load with the page rather than after its first paint.
		for font in [crate::style::TEXT_FONT, crate::style::MONO_FONT] {
			meta.add_link(
				leptoskit::web::html::link()
					.attr("rel", "preload")
					.attr("as", "font")
					.attr("type", "font/woff2")
					.attr("crossorigin", "")
					.attr("href", format!("{}/{font}", crate::style::FONT_PATH)),
			);
		}

		meta.add_head_node(leptoskit::web::html::style().raw_html(
			leptoskit::web::RawHtml::trusted(crate::style::document_css()),
		));
	}

	leptoskit::web::render(navigation.render())
}
