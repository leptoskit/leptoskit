//! The console's routes: the generated module is current, every address
//! parses to the screen it names, and no organisation can take a path the
//! console uses.

use std::path::Path;

use leptoskit_cloud::access::RESERVED_ENVIRONMENT_NAMES;
use leptoskit_cloud::access::RESERVED_ORGANIZATION_SLUGS;
use leptoskit_cloud::access::RESERVED_PROJECT_SLUGS;
use leptoskit_cloud_app::routes::Device;
use leptoskit_cloud_app::routes::Invitations;
use leptoskit_cloud_app::routes::Org;
use leptoskit_cloud_app::routes::OrgBilling;
use leptoskit_cloud_app::routes::OrgProject;
use leptoskit_cloud_app::routes::OrgProjectEnv;
use leptoskit_cloud_app::routes::OrgProjectSettings;
use leptoskit_cloud_app::routes::Review;
use leptoskit_cloud_app::routes::Route;
use leptoskit_cloud_app::routes::SignIn;
use leptoskit_cloud_app::routes::SignInEmail;
use leptoskit_router::Routable as _;
use leptoskit_router_codegen::Status;

#[test]
fn the_route_module_is_current() {
	let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/routes");
	let generated = leptoskit_router_codegen::generate(&dir).expect("the routes generate");
	let output = leptoskit_router_codegen::output_path(&dir);

	assert_eq!(
		leptoskit_router_codegen::status(&output, &generated).expect("the module reads"),
		Status::Current,
		"src/routes.rs is out of date: run `lk plugin:router routes` in crates/leptoskit_cloud_app"
	);
}

#[test]
fn every_page_has_its_address() {
	let cases = [
		("/", Route::Home),
		(
			"/sign-in",
			Route::SignIn(SignIn {
				next: None,
				via: None,
				auth: None,
				auth_error: None,
				auth_factors: None,
			}),
		),
		(
			"/sign-in?next=%2Fdevice%3Fuser_code%3DWDJB-MJHT",
			Route::SignIn(SignIn {
				next: Some("/device?user_code=WDJB-MJHT".to_owned()),
				via: None,
				auth: None,
				auth_error: None,
				auth_factors: None,
			}),
		),
		(
			"/sign-in/email?to=ana%40example.com",
			Route::SignInEmail(SignInEmail {
				to: Some("ana@example.com".to_owned()),
				next: None,
			}),
		),
		("/welcome", Route::Welcome),
		(
			"/device?user_code=WDJB-MJHT",
			Route::Device(Device {
				user_code: Some("WDJB-MJHT".to_owned()),
			}),
		),
		("/device", Route::Device(Device { user_code: None })),
		(
			"/review?at=r-abcdefghij234567klmn&organization=acme&project=web",
			Route::Review(Review {
				at: Some("r-abcdefghij234567klmn".to_owned()),
				organization: Some("acme".to_owned()),
				project: Some("web".to_owned()),
				version: None,
			}),
		),
		(
			"/invitations?code=lki_12345678_abcdef",
			Route::Invitations(Invitations {
				code: Some("lki_12345678_abcdef".to_owned()),
			}),
		),
		(
			"/invitations",
			Route::Invitations(Invitations { code: None }),
		),
		("/organizations", Route::Organizations),
		("/account", Route::Account),
		(
			"/acme",
			Route::Org(Org {
				org: "acme".to_owned(),
			}),
		),
		(
			"/acme/settings/billing",
			Route::OrgBilling(OrgBilling {
				org: "acme".to_owned(),
			}),
		),
		(
			"/acme/notes",
			Route::OrgProject(OrgProject {
				org: "acme".to_owned(),
				project: "notes".to_owned(),
			}),
		),
		(
			"/acme/notes/settings",
			Route::OrgProjectSettings(OrgProjectSettings {
				org: "acme".to_owned(),
				project: "notes".to_owned(),
			}),
		),
		(
			"/acme/notes/production",
			Route::OrgProjectEnv(OrgProjectEnv {
				org: "acme".to_owned(),
				project: "notes".to_owned(),
				env: "production".to_owned(),
			}),
		),
	];

	for (url, route) in cases {
		assert_eq!(Route::parse(url).expect(url), route, "{url}");
		let href = route.href().to_string();
		assert_eq!(Route::parse(&href).expect(&href), route, "{href}");
	}

	assert!(matches!(
		Route::parse("/acme/notes/production/42"),
		Ok(Route::NotFound(_))
	));
}

#[test]
fn no_organisation_can_take_a_path_the_console_uses() {
	let words: Vec<String> = leptoskit_cloud_app::routes::axum_route_list()
		.into_iter()
		.filter_map(|path| {
			let first = path.trim_start_matches('/').split('/').next()?.to_owned();
			(!first.is_empty() && !first.starts_with(['{', ':'])).then_some(first)
		})
		.collect();

	// The list is read from the routes, so check it found the pages.
	for page in [
		"sign-in",
		"welcome",
		"device",
		"invitations",
		"organizations",
		"account",
	] {
		assert!(words.iter().any(|word| word == page), "{page} in {words:?}");
	}

	for word in words {
		assert!(
			RESERVED_ORGANIZATION_SLUGS.contains(&word.as_str()),
			"`/{word}` is a console page, so `{word}` must be a reserved organisation slug"
		);
	}
}

#[test]
fn no_project_or_environment_can_take_a_path_the_console_uses() {
	let paths = leptoskit_cloud_app::routes::axum_route_list();
	let segments = |path: &str| -> Vec<String> {
		path.trim_start_matches('/')
			.split('/')
			.map(str::to_owned)
			.collect()
	};
	let named = |segment: &str| !segment.is_empty() && !segment.starts_with(['{', ':']);

	for path in &paths {
		let segments = segments(path);

		// `/<org>/<word>…`: a word where a project's slug could be.
		if let [org, word, ..] = segments.as_slice()
			&& !named(org)
			&& named(word)
		{
			assert!(
				RESERVED_PROJECT_SLUGS.contains(&word.as_str()),
				"`{path}` is a console page, so `{word}` must be a reserved project slug"
			);
		}

		// `/<org>/<project>/<word>…`: a word where an environment's name
		// could be.
		if let [org, project, word, ..] = segments.as_slice()
			&& !named(org)
			&& !named(project)
			&& named(word)
		{
			assert!(
				RESERVED_ENVIRONMENT_NAMES.contains(&word.as_str()),
				"`{path}` is a console page, so `{word}` must be a reserved environment name"
			);
		}
	}

	assert!(
		paths
			.iter()
			.any(|path| segments(path).len() == 3 && segments(path).iter().all(|s| !named(s))),
		"the environment pages are in the list: {paths:?}"
	);
}
