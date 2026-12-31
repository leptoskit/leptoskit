//! Generates a workspace with one application crate and app-owned platform
//! runners.

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::Path;

use anyhow::Context;
use anyhow::Result;
use camino::Utf8Path;
use camino::Utf8PathBuf;
use leptoskit_config::AppConfig;
use leptoskit_config::AuthConfig;
use leptoskit_config::BuildConfig;
use leptoskit_config::DbConfig;
use leptoskit_config::DbDialect;
use leptoskit_config::LeptoskitConfig;
use leptoskit_config::LintConfig;
use leptoskit_config::LintLevel;
use leptoskit_config::LintRules;
use leptoskit_config::MarkupStyle;
use leptoskit_config::NativeConfig;
use leptoskit_config::NativeTarget;
use leptoskit_config::Platform;
use leptoskit_config::PluginSpec;
use leptoskit_config::RenderMode;
const NATIVE_PLATFORMS: [&str; 6] = ["ios", "android", "macos", "windows", "linux", "tui"];

/// Rustup channel new apps pin. Keep aligned with the repository
/// `rust-toolchain.toml` so `--sdk-path` builds and `edition = "2024"` work
/// even when the machine's default toolchain is older.
const APP_RUST_TOOLCHAIN_CHANNEL: &str = "1.98.0";

/// Writes a new application workspace, depending on the published SDK.
///
/// # Errors
///
/// Returns an error for an invalid package name or an existing template file.
pub fn run(path: &str, platform: Platform, name: Option<&str>) -> Result<()> {
	run_with_sdk(path, platform, name, None)
}

/// Writes a new workspace, optionally depending on a local SDK checkout.
///
/// Standard workspaces enable all six platforms, with `platform` choosing
/// the default build destination. HarmonyOS uses its experimental standalone
/// starter. Existing files are checked before writing any part of the scaffold.
///
/// # Errors
///
/// Returns an error for an invalid package name, SDK checkout, or conflicting
/// file.
pub fn run_with_sdk(
	path: &str,
	platform: Platform,
	name: Option<&str>,
	sdk: Option<&str>,
) -> Result<()> {
	run_with_database(path, platform, name, sdk, None, false)
}

/// Writes a new workspace like [`run_with_sdk`], with a database when
/// `database` names a dialect: a `<name>_db` crate declaring the tables, an
/// empty `migrations/` directory, and a server that migrates at startup.
/// `extension` adds a browser extension: the `extension` platform, a popup
/// and background worker in `[extension]`, and the app's entry points.
///
/// # Errors
///
/// Returns an error for an invalid package name, SDK checkout, or conflicting
/// file, or a database on the standalone HarmonyOS starter.
pub fn run_with_database(
	path: &str,
	platform: Platform,
	name: Option<&str>,
	sdk: Option<&str>,
	database: Option<DbDialect>,
	extension: bool,
) -> Result<()> {
	run_with_options(path, platform, name, sdk, database, extension, false)
}

/// Writes a new workspace like [`run_with_database`], with sign-in wired up
/// when `auth` is set: the `[auth]` table, a user table created on sign-up,
/// the server's routes and layer, and the generated sign-in screens in front
/// of the app. Sign-in keeps its accounts in the database, so `auth` without
/// `database` picks SQLite.
///
/// # Errors
///
/// As [`run_with_database`].
pub fn run_with_options(
	path: &str,
	platform: Platform,
	name: Option<&str>,
	sdk: Option<&str>,
	database: Option<DbDialect>,
	extension: bool,
	auth: bool,
) -> Result<()> {
	run_configured(NewAppOptions {
		path,
		platform,
		name,
		sdk,
		database,
		extension,
		auth,
		cloud: false,
		platforms: None,
		serve_port: None,
		quiet: false,
	})
}

pub use frontends::run_frontends;
pub use frontends::run_frontends_with_options;

mod frontends;

/// Options for scaffolding one leptoskit application directory.
#[expect(
	clippy::struct_excessive_bools,
	reason = "mirrors independent scaffold feature switches (--extension, --auth, --cloud, quiet)"
)]
pub(crate) struct NewAppOptions<'a> {
	pub(crate) path: &'a str,
	pub(crate) platform: Platform,
	pub(crate) name: Option<&'a str>,
	pub(crate) sdk: Option<&'a str>,
	pub(crate) database: Option<DbDialect>,
	pub(crate) extension: bool,
	pub(crate) auth: bool,
	/// Adds a starter `[cloud]` table for `LeptosKit` Cloud and defaults
	/// `--auth` without `--db` to Postgres instead of SQLite.
	pub(crate) cloud: bool,
	/// When set, replaces the default platform list (then the default platform
	/// is added if missing).
	pub(crate) platforms: Option<Vec<Platform>>,
	pub(crate) serve_port: Option<u16>,
	/// Skip the success banner (multi-frontend prints one summary).
	pub(crate) quiet: bool,
}

/// Scaffolds one application with the given options.
///
/// # Errors
///
/// Returns an error for an invalid package name, SDK checkout, conflicting
/// file, or unsupported platform combination.
#[expect(
	clippy::too_many_lines,
	reason = "one scaffold path with early platform starters reads better than split writers"
)]
pub(crate) fn run_configured(options: NewAppOptions<'_>) -> Result<()> {
	let NewAppOptions {
		path,
		platform,
		name,
		sdk,
		database,
		extension,
		auth,
		cloud,
		platforms,
		serve_port,
		quiet,
	} = options;

	if platform == Platform::Harmonyos {
		anyhow::ensure!(
			database.is_none() && !auth,
			"the HarmonyOS starter has no server; create a standard workspace for a database or \
			 sign-in"
		);
		anyhow::ensure!(
			!extension,
			"the HarmonyOS starter has no web client; create a standard workspace for an extension"
		);
		anyhow::ensure!(
			platforms.is_none(),
			"HarmonyOS uses its standalone starter; leave out custom platforms"
		);
		return crate::native::scaffold::run_for_target(
			path,
			name,
			sdk,
			Some(NativeTarget::Harmonyos),
		);
	}

	if matches!(platform, Platform::Wearos | Platform::Watchos) {
		anyhow::ensure!(
			database.is_none() && !auth,
			"the Wear OS and watchOS starters have no server; create a standard workspace for a \
			 database or sign-in"
		);
		anyhow::ensure!(
			!extension,
			"the Wear OS and watchOS starters have no web client; create a standard workspace for \
			 an extension"
		);
		anyhow::ensure!(
			platforms.is_none(),
			"Wear OS and watchOS use their standalone starters; leave out custom platforms"
		);
		let target = if platform == Platform::Wearos {
			NativeTarget::Wearos
		} else {
			NativeTarget::Watchos
		};

		return crate::native::scaffold::run_for_target(path, name, sdk, Some(target));
	}

	let database = database.or(auth.then_some(if cloud {
		DbDialect::Postgres
	} else {
		DbDialect::Sqlite
	}));

	let sdk = sdk.map(resolve_sdk).transpose()?;
	std::fs::create_dir_all(path).with_context(|| format!("could not create {path}"))?;
	let dir = std::fs::canonicalize(path).with_context(|| format!("could not resolve {path}"))?;
	let dir = Utf8PathBuf::from_path_buf(dir)
		.map_err(|dir| anyhow::anyhow!("{} is not UTF-8", dir.display()))?;
	let name = name
		.or_else(|| dir.file_name())
		.context("the project directory has no name")?;
	ensure_package_name(name)?;
	let platform = concrete_platform(platform);

	// A requested destination beyond the defaults a new app enables, such as
	// the terminal, joins the enabled set; a default for a disabled platform
	// only fails the first build.
	let mut app = AppConfig {
		name: name.to_owned(),
		default_platform: platform,
		render: RenderMode::Ssr,
		platforms: platforms.unwrap_or_else(|| Platform::APPLICATION.to_vec()),
		..AppConfig::default()
	};

	if !app.platforms.contains(&platform) {
		app.platforms.push(platform);
	}

	if extension {
		app.platforms.push(Platform::Extension);
	}

	let cloud_config = cloud.then(|| leptoskit_config::cloud::CloudConfig {
		database: database.map(|_| leptoskit_config::cloud::CloudDatabase::default()),
		..leptoskit_config::cloud::CloudConfig::default()
	});

	let config = LeptoskitConfig {
		app,
		build: BuildConfig {
			backend: Some(true),
			client_package: Some(format!("{name}_app")),
			..BuildConfig::default()
		},
		serve: leptoskit_config::ServeConfig {
			probes: true,
			port: serve_port.unwrap_or(3000),
			..leptoskit_config::ServeConfig::default()
		},
		// File routes are on by default: `dev` / `build` regenerate
		// `{name}_app/src/routes.rs` from `{name}_app/src/routes/`.
		plugins: vec![router_plugin(name)],
		// Starter screens use builders; match lint so a fresh project is clean
		// under `leptoskit lint --deny-warnings` without a post-scaffold edit.
		lint: LintConfig {
			markup: MarkupStyle::Builder,
			rules: LintRules {
				markup_style: LintLevel::Deny,
				component_attribute: LintLevel::Deny,
				..LintRules::default()
			},
			..LintConfig::default()
		},
		native: NativeConfig {
			package_id: leptoskit_config::default_package_id(name),
			..if auth {
				auth_native_config()
			} else if database.is_some() {
				rpc_native_config()
			} else {
				NativeConfig::default()
			}
		},
		db: database.map(|dialect| DbConfig {
			dialect,
			..DbConfig::default()
		}),
		extension: extension.then(|| extension_config(name)),
		auth: auth.then(AuthConfig::default),
		cloud: cloud_config,
		..LeptoskitConfig::default()
	};
	let files = template(&config, sdk.as_deref())?;

	for (relative, _) in &files {
		let path = dir.join(relative);
		preflight_file(&dir, &path)?;
	}

	for (relative, contents) in &files {
		write_new_bytes(&dir.join(relative), contents)?;
	}

	if wants_native_hosts(&config) {
		#[cfg(unix)]
		{
			use std::os::unix::fs::PermissionsExt as _;
			std::fs::set_permissions(
				dir.join("android/gradlew"),
				std::fs::Permissions::from_mode(0o755),
			)?;
		}
	}

	if !quiet {
		let cli = crate::cli::invoked_name();
		crate::ui::success(format_args!(
			"created {dir} (platforms: {}; default: {platform})",
			config
				.app
				.platforms
				.iter()
				.map(ToString::to_string)
				.collect::<Vec<_>>()
				.join(", ")
		));
		crate::ui::hint("next", format_args!("cd {dir} && {cli} build"));

		if database.is_some() {
			crate::ui::hint("then", format_args!("{cli} db migration create init"));
		}

		crate::ui::hint(
			"then",
			format_args!("{cli} doctor checks every tool your platforms build with"),
		);

		if extension {
			println!("build the extension with: {cli} build --platform extension");
		}

		println!("working with a coding agent? give it leptoskit's skill: {cli} skill install");

		if auth {
			println!(
				"before starting the server, store AUTH_ENCRYPTION_KEYS with Monosecret: \
				 monosecret set AUTH_ENCRYPTION_KEYS --provider keyring \"$(date \
				 +%Y-%m):$(openssl rand 32 | basenc --base64url | tr -d =)\""
			);
		}
	}

	Ok(())
}

/// Whether the scaffold should write ios/android/… host crates.
fn wants_native_hosts(config: &LeptoskitConfig) -> bool {
	config.app.platforms.iter().any(|platform| {
		matches!(
			platform,
			Platform::Ios
				| Platform::Android
				| Platform::Macos
				| Platform::Windows
				| Platform::Linux
				| Platform::Tui
				| Platform::Native
		)
	})
}

/// The runtime plugins the sign-in client needs in a native app: `http` to
/// reach the server, `secure-store` for the refresh token, `passkeys` for
/// passkeys and Sign in with Apple, and `web-auth` for other providers in
/// the system browser.
pub(crate) const AUTH_PLUGINS: [(&str, &str); 4] = [
	("http", "leptoskit_plugin_http"),
	("secure-store", "leptoskit_plugin_secure_store"),
	("passkeys", "leptoskit_plugin_passkeys"),
	("web-auth", "leptoskit_plugin_web_auth"),
];

/// The origins a new app's HTTP plugin may reach: the development server,
/// as a simulator or desktop sees it and as the Android emulator does.
pub(crate) const AUTH_DEV_ORIGINS: [&str; 2] = ["http://localhost:3000", "http://10.0.2.2:3000"];

/// The platforms whose hosts run runtime plugins, and so depend on the
/// sign-in client's.
pub(crate) const PLUGIN_PLATFORMS: [&str; 6] =
	["ios", "android", "macos", "linux", "windows", "tui"];

/// `[native]` for a new app with sign-in: the plugins granted, and the
/// development server as the HTTP plugin's only origins.
fn auth_native_config() -> NativeConfig {
	NativeConfig {
		plugins: AUTH_PLUGINS.map(|(name, _)| name.to_owned()).to_vec(),
		plugin_options: [("http".to_owned(), http_plugin_options())].into(),
		..NativeConfig::default()
	}
}

/// `[native]` for a new app with a database but no sign-in: the HTTP plugin
/// reaches the development server, so the notes screen works in native apps.
fn rpc_native_config() -> NativeConfig {
	NativeConfig {
		plugins: vec!["http".to_owned()],
		plugin_options: [("http".to_owned(), http_plugin_options())].into(),
		..NativeConfig::default()
	}
}

/// The HTTP plugin's development origins: the server as a simulator or
/// desktop sees it, and as the Android emulator does.
fn http_plugin_options() -> toml::Table {
	let mut http = toml::Table::new();
	http.insert(
		"origins".into(),
		toml::Value::Array(AUTH_DEV_ORIGINS.map(toml::Value::from).to_vec()),
	);
	http
}

/// The file-router plugin for a new app: routes live in the app crate.
fn router_plugin(name: &str) -> PluginSpec {
	let mut options = toml::Table::new();
	options.insert(
		"dir".into(),
		toml::Value::String(format!("{name}_app/src/routes")),
	);
	PluginSpec {
		name: "router".to_owned(),
		options,
		..PluginSpec::default()
	}
}

/// Writes the starter route files into a temp directory and returns the
/// generated `routes.rs` the file router commits beside them.
fn generated_routes_module(files: &[(&str, &str)]) -> Result<String> {
	let dir = tempfile::tempdir().context("create a temporary routes directory")?;
	let routes = dir.path().join("routes");
	std::fs::create_dir_all(&routes)
		.with_context(|| format!("could not create {}", routes.display()))?;

	for (relative, contents) in files {
		let path = routes.join(relative);

		if let Some(parent) = path.parent() {
			std::fs::create_dir_all(parent)
				.with_context(|| format!("could not create {}", parent.display()))?;
		}

		std::fs::write(&path, contents)
			.with_context(|| format!("could not write {}", path.display()))?;
	}

	let generated = leptoskit_router_codegen::generate(&routes)
		.map_err(|error| anyhow::anyhow!("the starter routes failed to generate:\n{error}"))?;
	Ok(generated.source)
}

/// Rejects existing files and redirected parents before writing the workspace.
pub(crate) fn preflight_file(root: &Utf8Path, path: &Utf8Path) -> Result<()> {
	for entry in path.ancestors().take_while(|entry| *entry != root) {
		let metadata = match std::fs::symlink_metadata(entry) {
			Ok(metadata) => metadata,

			Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
			Err(error) => return Err(error).with_context(|| format!("could not inspect {entry}")),
		};

		anyhow::ensure!(entry != path, "{path} already exists");
		anyhow::ensure!(
			metadata.is_dir() && !metadata.file_type().is_symlink(),
			"{entry} must be an ordinary directory"
		);
	}

	Ok(())
}

/// Converts legacy build selectors into a concrete application destination.
fn concrete_platform(platform: Platform) -> Platform {
	if platform != Platform::Native {
		return platform;
	}

	match std::env::consts::OS {
		"macos" => Platform::Macos,
		"windows" => Platform::Windows,
		_ => Platform::Linux,
	}
}

/// Creates a text file without replacing an existing destination.
pub(crate) fn write_new(path: &Utf8Path, contents: &str) -> Result<()> {
	write_new_bytes(path, contents.as_bytes())
}

/// Creates a template file, including bundled binary assets.
pub(crate) fn write_new_bytes(path: &Utf8Path, contents: &[u8]) -> Result<()> {
	if let Some(parent) = path.parent() {
		std::fs::create_dir_all(parent).with_context(|| format!("could not create {parent}"))?;
	}

	let mut file = std::fs::OpenOptions::new()
		.write(true)
		.create_new(true)
		.open(path)
		.with_context(|| format!("could not create {path}"))?;
	file.write_all(contents)
		.with_context(|| format!("could not write {path}"))
}

/// Rejects names Cargo would refuse as a package name.
pub(crate) fn ensure_package_name(name: &str) -> Result<()> {
	let mut characters = name.chars();
	let valid = characters
		.next()
		.is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
		&& characters.all(|character| {
			character.is_ascii_alphanumeric() || character == '_' || character == '-'
		});
	anyhow::ensure!(
		valid,
		"`{name}` is not a valid cargo package name: use ASCII letters, digits, `_`, and `-`, \
		 starting with a letter or `_` (or pass --name)"
	);
	Ok(())
}

/// Resolves the SDK once; each dependency below also checks its crate manifest.
pub(crate) fn resolve_sdk(sdk: &str) -> Result<Utf8PathBuf> {
	let root = std::fs::canonicalize(sdk).context("resolve --sdk-path")?;
	let root = Utf8PathBuf::from_path_buf(root)
		.map_err(|root| anyhow::anyhow!("{} is not UTF-8", root.display()))?;
	anyhow::ensure!(
		root.join("crates/leptoskit/Cargo.toml").is_file(),
		"--sdk-path {root} has no crates/leptoskit"
	);
	Ok(root)
}

/// A pinned SDK dependency with an optional local path and feature list.
pub(crate) fn sdk_dependency(
	package: &str,
	sdk: Option<&Utf8Path>,
	features: &[&str],
) -> Result<String> {
	let version = env!("CARGO_PKG_VERSION");
	let mut dependency = format!("{{ version = \"={version}\", default-features = false");

	if let Some(sdk) = sdk {
		let path = sdk.join("crates").join(package);
		anyhow::ensure!(
			path.join("Cargo.toml").is_file(),
			"--sdk-path lacks {package}"
		);
		write!(dependency, ", path = {}", toml::Value::from(path.as_str()))?;
	}

	if !features.is_empty() {
		write!(dependency, ", features = {features:?}")?;
	}

	dependency.push_str(" }");
	Ok(dependency)
}

/// Assembles every template before creating any destination files.
#[expect(
	clippy::too_many_lines,
	reason = "the starter file list is one table, including the kit and platforms screens"
)]
fn template(config: &LeptoskitConfig, sdk: Option<&Utf8Path>) -> Result<Vec<(String, Vec<u8>)>> {
	let name = &config.app.name;
	let app = format!("{name}_app");
	let backend = format!("{name}_backend");
	let shared = format!("{name}_shared");
	let crate_name = name.replace('-', "_");
	let expand = |source: &str| {
		source
			.replace("__NAME__", name)
			.replace("__CRATE__", &crate_name)
	};
	let mut files = vec![
		(
			leptoskit_config::CONFIG_FILE.to_owned(),
			config.to_toml_string().context("serialize config")?,
		),
		("monosecret.toml".into(), secrets_manifest(config)?),
		("rust-toolchain.toml".into(), rust_toolchain_toml()),
		(
			".gitignore".into(),
			"/target\n/dist\n/.env\n/.env.*\n/.leptoskit\n/android/.gradle\n/android/**/build\n/\
			 android/local.properties\n"
				.into(),
		),
		(
			"Cargo.toml".into(),
			server_manifest(
				name,
				sdk,
				config.db.as_ref(),
				config.auth.is_some(),
				wants_native_hosts(config),
			)?,
		),
		(
			"src/main.rs".into(),
			expand(include_str!("new_project/templates/server.rs")),
		),
		(
			// Publishes to the stores in [publish] on a version tag; it does
			// nothing until one is configured.
			RELEASE_WORKFLOW.into(),
			release_workflow(),
		),
		(
			format!("{app}/Cargo.toml"),
			app_manifest(name, sdk, config.auth.is_some(), config.db.is_some())?,
		),
		(
			format!("{app}/build.rs"),
			"fn main() -> Result<(), leptoskit_build::Error> \
			 {\n\tleptoskit_build::platforms()\n}\n"
				.into(),
		),
		(
			format!("{app}/src/lib.rs"),
			expand(include_str!("new_project/templates/app.rs")),
		),
		(
			format!("{app}/src/routes.rs"),
			generated_routes_module(&[
				("index.rs", include_str!("new_project/templates/index.rs")),
				("kit.rs", include_str!("new_project/templates/kit.rs")),
				(
					"platforms.rs",
					include_str!("new_project/templates/platforms.rs"),
				),
				(
					"_layout.rs",
					include_str!("new_project/templates/layout.rs"),
				),
				(
					"+not-found.rs",
					include_str!("new_project/templates/not_found.rs"),
				),
			])?,
		),
		(
			format!("{app}/src/routes/index.rs"),
			include_str!("new_project/templates/index.rs").into(),
		),
		(
			format!("{app}/src/routes/kit.rs"),
			include_str!("new_project/templates/kit.rs").into(),
		),
		(
			format!("{app}/src/routes/platforms.rs"),
			include_str!("new_project/templates/platforms.rs").into(),
		),
		(
			format!("{app}/src/routes/_layout.rs"),
			include_str!("new_project/templates/layout.rs").into(),
		),
		(
			format!("{app}/src/routes/+not-found.rs"),
			include_str!("new_project/templates/not_found.rs").into(),
		),
		(
			format!("{app}/src/components/mod.rs"),
			"//! Reusable application components shared by all platforms.\n".into(),
		),
		(
			format!("{app}/src/services/mod.rs"),
			include_str!("new_project/templates/services.rs").into(),
		),
		(
			format!("{backend}/Cargo.toml"),
			backend_manifest(name, sdk, None)?,
		),
		(
			format!("{backend}/src/lib.rs"),
			include_str!("new_project/templates/backend.rs").into(),
		),
		(
			format!("{backend}/src/rpc/mod.rs"),
			expand(include_str!("new_project/templates/rpc.rs")),
		),
		(
			format!("{shared}/Cargo.toml"),
			format!(
				"[package]\nname = \"{shared}\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish \
				 = false\n\n[dependencies]\nschemars = {{ version = \"1\", optional = true \
				 }}\nserde = {{ version = \"1\", features = [\"derive\"] }}\n\n[features]\nserver \
				 = [\"dep:schemars\"]\n"
			),
		),
		(
			format!("{shared}/src/lib.rs"),
			include_str!("new_project/templates/shared.rs").into(),
		),
		("web/index.html".into(), index_html(name)),
		(
			"assets/app.css".into(),
			include_str!("new_project/templates/app.css").into(),
		),
		("README.md".into(), readme(name)),
	];

	if let Some(db) = &config.db {
		database_files(&mut files, name, db, sdk, config.auth.is_some())?;

		if config.auth.is_some() {
			auth_files(&mut files, name)?;
		}
	}

	if config.extension.is_some() {
		extension_files(&mut files, name, config.db.is_some())?;
	}

	if wants_native_hosts(config) {
		files.extend(platform_files(config, sdk)?);
	}

	let mut files: Vec<_> = files
		.into_iter()
		.map(|(path, source)| (path, source.into_bytes()))
		.collect();

	if wants_native_hosts(config) {
		files.push((
			"android/gradle/wrapper/gradle-wrapper.jar".into(),
			include_bytes!("native/templates/gradle/gradle-wrapper.jar").to_vec(),
		));
	}

	Ok(files)
}

/// A new app's extension: a popup at the home screen, a background worker
/// that answers messages, and the Chromium and Firefox packages.
fn extension_config(name: &str) -> leptoskit_config::ExtensionConfig {
	use leptoskit_config::extension::ExtensionBackground;
	use leptoskit_config::extension::ExtensionPage;
	use leptoskit_config::extension::FirefoxSettings;

	leptoskit_config::ExtensionConfig {
		name: Some(name.to_owned()),
		popup: Some(ExtensionPage {
			route: "/".to_owned(),
			browsers: None,
			title: None,
			open_at_install: None,
		}),
		background: Some(ExtensionBackground {
			events: vec!["runtime.message".to_owned()],
		}),
		firefox: Some(FirefoxSettings {
			id: format!("{name}@example.com"),
			strict_min_version: None,
			data_collection: vec!["none".to_owned()],
		}),
		..leptoskit_config::ExtensionConfig::default()
	}
}

/// The app crate's extension: its feature, its entry points, and the start
/// function the website keeps to itself.
fn extension_files(files: &mut Vec<(String, String)>, name: &str, database: bool) -> Result<()> {
	let app = format!("{name}_app");

	for (path, source) in files.iter_mut() {
		if *path == format!("{app}/Cargo.toml") {
			*source = source.replacen(
				"\n[dependencies]",
				"# The browser extension: `leptoskit build --platform extension`.\nextension = \
				 [\"csr\", \"leptoskit/extension\"]\n\n[dependencies]",
				1,
			);
		} else if *path == format!("{app}/src/lib.rs") {
			*source = source
				// Without the newline, so a Windows checkout's CRLF template
				// matches too.
				.replacen(
					"pub mod services;",
					"pub mod services;\n#[cfg(feature = \"extension\")]\nmod extension;",
					1,
				)
				.replacen(
					"#[cfg(all(target_arch = \"wasm32\", feature = \"web\", not(feature = \
					 \"hydrate\")))]",
					"#[cfg(all(\n\ttarget_arch = \"wasm32\",\n\tfeature = \"web\",\n\tnot(feature \
					 = \"hydrate\"),\n\tnot(feature = \"extension\")\n))]",
					1,
				);
			source.push_str(
				"\n// The browser extension's popup and background worker; see \
				 `extension.rs`.\n#[cfg(feature = \
				 \"extension\")]\nleptoskit::extension::entry!(main: extension::main, background: \
				 extension::background);\n",
			);
		} else if path == "README.md" {
			let _ = write!(
				source,
				"\n## The browser extension\n\n`{app}/src/extension.rs` opens the home screen in \
				 the extension's popup, and answers messages in its background worker. \
				 `[extension]` in `leptoskit.toml` lists its surfaces.\n\n```bash\nleptoskit \
				 build --platform extension   # .leptoskit/extension/chromium and \
				 firefox\nleptoskit dev --platform extension     # in Chrome for Testing, \
				 reloaded on every change\nleptoskit test extension               # every \
				 surface, in a real browser\n```\n"
			);
		}
	}

	anyhow::ensure!(
		files.iter().any(|(path, source)| {
			*path == format!("{app}/src/lib.rs") && source.contains("entry!")
		}),
		"the app template changed shape; update the extension scaffold"
	);

	files.push((
		format!("{app}/src/extension.rs"),
		if database {
			include_str!("new_project/templates/extension_db.rs").into()
		} else {
			include_str!("new_project/templates/extension.rs").into()
		},
	));
	Ok(())
}

/// The `leptoskit` feature that connects to a dialect's database.
fn database_feature(db: &DbConfig) -> &'static str {
	match db.dialect {
		DbDialect::Postgres => "db-postgres",
		DbDialect::Sqlite => "db-sqlite",
	}
}

/// Replaces the backend and server with versions that use the database, and
/// adds the crate that declares the tables and the empty migrations directory.
/// With `auth`, the server signs people in, the backend reads the database
/// the sign-in layer gives each request, and the tables include the users.
fn database_files(
	files: &mut Vec<(String, String)>,
	name: &str,
	db: &DbConfig,
	sdk: Option<&Utf8Path>,
	auth: bool,
) -> Result<()> {
	let crate_name = name.replace('-', "_");
	let backend_crate = format!("{name}_backend");
	let shared = format!("{name}_shared");
	let database = format!("{name}_db");
	let feature = database_feature(db);

	let url = match db.dialect {
		DbDialect::Postgres => {
			format!(
				"std::env::var(\"DATABASE_URL\")\n\t\t.map_err(|_| \"set DATABASE_URL to the \
				 Postgres database, such as postgres://localhost/{name}\")?"
			)
		}
		DbDialect::Sqlite => {
			format!(
				"std::env::var(\"DATABASE_URL\")\n\t\t.unwrap_or_else(|_| \
				 \"sqlite://{name}.sqlite3\".to_owned())"
			)
		}
	};

	let expand = |source: &str| {
		source
			.replace("__DATABASE_URL__", &url)
			.replace("__NAME__", name)
			.replace("__CRATE__", &crate_name)
	};

	let mut replace = |path: String, contents: String| match files
		.iter_mut()
		.find(|(existing, _)| *existing == path)
	{
		Some(entry) => entry.1 = contents,
		None => files.push((path, contents)),
	};

	let (server, operations, tables) = if auth {
		(
			include_str!("new_project/templates/server_auth.rs"),
			include_str!("new_project/templates/shared_auth.rs"),
			include_str!("new_project/templates/db_auth.rs"),
		)
	} else {
		(
			include_str!("new_project/templates/server_db.rs"),
			include_str!("new_project/templates/shared_db.rs"),
			include_str!("new_project/templates/db.rs"),
		)
	};

	replace("src/main.rs".into(), expand(server));
	let app = format!("{name}_app");

	if !auth {
		replace(
			format!("{app}/src/lib.rs"),
			expand(include_str!("new_project/templates/app_db.rs")),
		);
	}

	replace(
		format!("{app}/src/notes.rs"),
		expand(include_str!("new_project/templates/notes.rs")),
	);
	replace(
		format!("{app}/src/tasks.rs"),
		include_str!("new_project/templates/tasks.rs").into(),
	);
	replace(
		format!("{app}/src/routes/index.rs"),
		if auth {
			include_str!("new_project/templates/index_auth.rs").into()
		} else {
			include_str!("new_project/templates/index_notes.rs").into()
		},
	);
	replace(
		format!("{backend_crate}/Cargo.toml"),
		backend_manifest(name, sdk, Some(feature))?,
	);
	replace(
		format!("{backend_crate}/src/lib.rs"),
		expand(include_str!("new_project/templates/backend_db.rs")),
	);
	// The operations live with the contracts, so every client calls them by
	// their argument structs; only the `server` feature keeps their bodies,
	// and with them the database driver.
	let client_features: &[&str] = if auth { &["rpc", "auth"] } else { &["rpc"] };
	replace(
		format!("{shared}/Cargo.toml"),
		format!(
			"[package]\nname = \"{shared}\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = \
			 false\n\n[dependencies]\n{database} = {{ path = \"../{database}\" }}\nleptoskit = \
			 {leptoskit}\nschemars = \"1\"\nserde = {{ version = \"1\", features = [\"derive\"] \
			 }}\n\n[features]\n# The server side of the operations: their bodies, run on the \
			 database, and\n# their descriptions in the published API. Never enable it in a \
			 client build.\nserver = [\"{database}/server\", \"leptoskit/rpc-ssr\", \
			 \"leptoskit/{feature}\"]\n",
			leptoskit = sdk_dependency("leptoskit", sdk, client_features)?,
		),
	);
	replace(format!("{shared}/src/lib.rs"), expand(operations));
	let dialect = db.dialect.as_str();
	let (auth_dependency, auth_feature) = if auth {
		(
			format!(
				"leptoskit_auth = {}\n",
				sdk_dependency("leptoskit_auth", sdk, &[])?
			),
			format!(", \"leptoskit_auth/{dialect}\""),
		)
	} else {
		(String::new(), String::new())
	};

	replace(
		format!("{database}/Cargo.toml"),
		format!(
			"[package]\nname = \"{database}\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = \
			 false\n\n[dependencies]\n{auth_dependency}leptoskit_db = {dependency}\n# The server \
			 side keeps the operations' receipts in the `rpc` schema pack.\nleptoskit_rpc = \
			 {rpc}\n\n[features]\n# The server side of the tables: rows, queries, migrations, and \
			 the driver.\nserver = [\"leptoskit_db/{dialect}\"{auth_feature}, \
			 \"dep:leptoskit_rpc\", \"leptoskit_rpc/{dialect}\"]\n",
			dependency = sdk_dependency("leptoskit_db", sdk, &[])?,
			rpc = optional(&sdk_dependency("leptoskit_rpc", sdk, &[])?),
		),
	);
	replace(format!("{database}/src/lib.rs"), tables.into());
	replace(
		format!("{}/registry.txt", db.migrations.display()),
		"# The migrations, in the order they apply. `leptoskit db migration create` adds to it.\n"
			.into(),
	);

	if db.dialect == DbDialect::Sqlite {
		let gitignore = files
			.iter_mut()
			.find(|(path, _)| path == ".gitignore")
			.expect("the scaffold writes .gitignore");
		writeln!(gitignore.1, "/{name}.sqlite3*")?;
	}

	let readme = files
		.iter_mut()
		.find(|(path, _)| path == "README.md")
		.expect("the scaffold writes README.md");
	readme.1.push_str(&database_readme(name, db, auth));
	Ok(())
}

/// Puts the drop-in sign-in screens in front of the app, and gives the
/// server its sign-in module. With the file router on, also writes
/// `/sign-in` and `/account` under `src/routes/` so `generate auth` finds
/// nothing left to do.
fn auth_files(files: &mut Vec<(String, String)>, name: &str) -> Result<()> {
	let app = format!("{name}_app");
	let lib = format!("{app}/src/lib.rs");
	let source = include_str!("new_project/templates/app_auth.rs").replace("__NAME__", name);

	match files.iter_mut().find(|(path, _)| *path == lib) {
		Some(entry) => entry.1 = source,
		None => files.push((lib, source)),
	}

	for (path, contents) in crate::auth_pages::pages(crate::auth_pages::Mode::default()) {
		files.push((format!("{app}/src/{path}"), contents));
	}

	let index = format!("{app}/src/routes/index.rs");
	let contents = include_str!("new_project/templates/index_auth.rs").into();

	match files.iter_mut().find(|(path, _)| *path == index) {
		Some(entry) => entry.1 = contents,
		None => files.push((index, contents)),
	}

	for (file, contents) in crate::auth_pages::routes(crate::auth_pages::Mode::default()) {
		files.push((format!("{app}/src/routes/{file}"), contents));
	}

	let prefix = format!("{app}/src/routes/");
	let route_files: Vec<(String, String)> = files
		.iter()
		.filter(|(path, _)| {
			path.starts_with(&prefix)
				&& Path::new(path)
					.extension()
					.is_some_and(|ext| ext.eq_ignore_ascii_case("rs"))
		})
		.map(|(path, contents)| {
			(
				path.strip_prefix(&prefix)
					.expect("filtered to the routes prefix")
					.to_owned(),
				contents.clone(),
			)
		})
		.collect();
	let generated = generated_routes_module(
		&route_files
			.iter()
			.map(|(path, contents)| (path.as_str(), contents.as_str()))
			.collect::<Vec<_>>(),
	)?;
	let routes_module = format!("{app}/src/routes.rs");

	match files.iter_mut().find(|(path, _)| *path == routes_module) {
		Some(entry) => entry.1 = generated,
		None => files.push((routes_module, generated)),
	}

	files.push((
		"src/sign_in.rs".into(),
		crate::auth_pages::server_module("../leptoskit.toml", false),
	));

	if let Some(readme) = files.iter_mut().find(|(path, _)| path == "README.md") {
		readme.1.push_str(&auth_readme(name));
	}

	Ok(())
}

fn auth_readme(name: &str) -> String {
	format!(
		r#"
## Sign-in

The app starts on a sign-in screen: an email address, then a code emailed to it. The same two steps create an account for a new address, and each new account gets a row in `{name}_db`'s `User` table. Once signed in, the button at the top opens a menu to manage your account or sign out.

The server needs its keys before it starts. Store them with Monosecret; `leptoskit dev` resolves them from the generated manifest:

```sh
monosecret set AUTH_ENCRYPTION_KEYS --provider keyring "$(date +%Y-%m):$(openssl rand 32 | basenc --base64url | tr -d =)"
```

Before you deploy, set `origin` in `[auth]` to your site's URL, such as `https://myapp.com`, and say how to send email in `[auth.mail]`. In a debug build, emails aren't sent: open `/_leptoskit/mail` to read them, or sign in to any address without a code by posting `{{ "email": "ada@example.com" }}` to `/auth/dev/sign-in`. Release builds have neither, and refuse to start without `[auth.mail]`.

The screens are leptoskit's drop-in ones, mounted from `{name}_app/src/auth/mod.rs`: restyle them in its `appearance()`, or run `leptoskit generate auth --eject` to own their source. They work the same in the browser and in native apps. A native app finds the server at `SERVER` in `{name}_app/src/lib.rs`. It reaches it through the `http` plugin and keeps its refresh token with `secure-store`; both are granted in `[native]` in `leptoskit.toml`, and the HTTP plugin may reach the development server. Before you ship, set `SERVER` to your site's origin and put that origin in `[native.plugin-options.http] origins`. The Linux, Windows, and terminal runners can't host plugins yet, so there the screens answer that sign-in isn't set up.

## Notes and accounts

Once signed in, the home screen is the notes screen in `{name}_app/src/notes.rs`. It calls the shared `Notes` and `AddNote` operations, so the server runs each as the signed-in person and the `Note` table's policy keeps every account to its own rows. Signing out drops the screen, and signing in as someone else builds a new one after removing the previous account's cached list; one person's notes never show under another's name. The browser keeps the list current over `/live`. Native apps read it over the `http` plugin and offer Refresh; the Linux, Windows, and terminal hosts can't host plugins, so the list reports that it can't reach the server there.
"#
	)
}

fn database_readme(name: &str, db: &DbConfig, auth: bool) -> String {
	let url = match db.dialect {
		DbDialect::Postgres => {
			"`leptoskit dev` runs a development Postgres and hands the server its URL in \
			 `DATABASE_URL`: devenv's `services.postgres` when `devenv.nix` turns it on, and \
			 otherwise one it runs itself, with its data in `.leptoskit/db/postgres`. The first \
			 run downloads Postgres once into `~/.cache/leptoskit/postgresql`. To use another \
			 database, set `DATABASE_URL`; to never start one, set `dev_server = \"off\"` under \
			 `[db]` in `leptoskit.toml`."
				.to_owned()
		}
		DbDialect::Sqlite => {
			format!(
				"The server keeps its data in `{name}.sqlite3`, in the directory it starts from, \
				 unless `DATABASE_URL` names another database."
			)
		}
	};

	let caller = if auth {
		" A native app's calls go to `SERVER` in `{name}_app/src/lib.rs` with the signed-in \
		 person's token, since the sign-in client's `configure` sets this client up too. Each runs \
		 as whoever signed in, and the `Note` table's policy shows and changes only their own \
		 notes; before sign-in, both answer `401`."
			.replace("{name}", name)
	} else {
		" A native app reaches the server through the `http` plugin, which the generated hosts \
		 grant and point at `SERVER` in `{name}_app/src/lib.rs`; set both to your site's origin \
		 before you ship. Native apps read the list over HTTP and use the Refresh button, since \
		 the generated hosts don't grant the WebSocket plugin. The Linux, Windows, and terminal \
		 hosts can't host plugins yet, so there the notes screen reports that it can't reach the \
		 server."
			.replace("{name}", name)
	};

	let operations = format!(
		r#"## Operations

`{name}_shared` declares the app's queries and mutations next to its contracts: `notes` lists the newest notes, and `add_note` adds one. Every screen calls them the same way, in the browser, in a native app, and while the server renders a page: `leptoskit::rpc::client::call(AddNote {{ body }}).await`. Their bodies, and the database code in them, compile only into the server, through `{name}_shared`'s `server` feature.{caller}

The generated home screen in `{name}_app/src/notes.rs` uses those same types: it shows loading, empty, failed, and loaded states, checks the body before sending it, reports the mutation's result, and offers Refresh. In the browser the list stays current over the live socket; SSR loads query data in process and streams it into the browser cache, with a loading state in the initial HTML.

The server answers each at `POST /api/<name>`, with its arguments as one JSON object: `POST /api/notes` with `{{}}`, and `POST /api/add_note` with `{{"body": "Milk"}}`. A failure answers `Kind|message` as text with its status, such as `400` for an empty note. The live socket at `/live` sends a subscribed query's result again whenever a write changes it.

`#[api]` publishes both, with the backend's `health`, so generated clients call the same routes and subscribe over the same socket:

```sh
leptoskit rpc list
leptoskit rpc generate --target typescript --out clients/typescript
```

`leptoskit rpc` builds the server and runs it with `LEPTOSKIT_RPC_SPEC_OUT` set: it writes the published API and exits before it reads its configuration, opens the database, or loads any keys, so it needs neither `DATABASE_URL` nor secrets."#
	);

	format!(
		r"
## Database

`{name}_db` declares the tables as Rust structs. The server sees every column; clients only ever get the `Public…` types, which leave out `private` and `secret` columns. Create the first migration, then run the server, which applies pending migrations as it starts:

```sh
leptoskit db migration create init
leptoskit dev
```

While `leptoskit dev` runs, a change to the tables that keeps every row becomes a migration under `migrations/`, applied straight away; a change that would delete data writes nothing and says which command to run. You can also run `leptoskit db migration create <name>` yourself. Review and commit what it writes. `leptoskit db check` fails when the tables changed without a migration, so run it in CI. {url}

{operations}
"
	)
}

/// The backend: server-only code, with the shared crate's server side when
/// the app has a database (`database` names its `leptoskit` feature). Its
/// `#[server]` functions use `leptoskit_rpc`, and `rpc-ssr` registers their
/// descriptions for the published API.
fn backend_manifest(name: &str, sdk: Option<&Utf8Path>, database: Option<&str>) -> Result<String> {
	let backend = format!("{name}_backend");
	let shared = format!("{name}_shared");
	let mut features = vec!["server", "rpc-ssr"];

	if let Some(feature) = database {
		features.push(feature);
	}

	Ok(format!(
		"[package]\nname = \"{backend}\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = \
		 false\n\n[dependencies]\n{shared} = {{ path = \"../{shared}\", features = [\"server\"] \
		 }}\nleptoskit = {}\nleptoskit_rpc = {}\n",
		sdk_dependency("leptoskit", sdk, &features)?,
		sdk_dependency("leptoskit_rpc", sdk, &["ssr"])?,
	))
}

/// `dependency`, an inline table from [`sdk_dependency`], made optional.
fn optional(dependency: &str) -> String {
	let fields = dependency
		.strip_suffix(" }")
		.expect("sdk_dependency writes an inline table");
	format!("{fields}, optional = true }}")
}

/// The root SSR package owns workspace composition and imports the shared app.
///
/// It depends on `leptoskit` alone for the server: `axum`, `tokio`, and SSR
/// route rendering come re-exported through its `server` feature, at the
/// versions leptoskit was built against. With a database it also depends on
/// the crate that declares the tables, to embed their migrations, and with
/// sign-in it turns on `auth`.
fn server_manifest(
	name: &str,
	sdk: Option<&Utf8Path>,
	db: Option<&DbConfig>,
	auth: bool,
	native_hosts: bool,
) -> Result<String> {
	// `rpc-ssr` exports the published API: `leptoskit::rpc::spec`.
	let mut features = vec!["server", "rpc-ssr"];

	if let Some(db) = db {
		// The live socket, and `--role` through
		// `leptoskit::rpc::server::Roles`.
		features.extend([database_feature(db), "rpc-live"]);
	}

	if auth {
		features.push("auth");
	}

	let dependency = sdk_dependency("leptoskit", sdk, &features)?;
	let router = sdk_dependency("leptoskit_router", sdk, &[])?;

	let (database_member, database_dependency) = match db {
		Some(_) => (
			format!(", \"{name}_db\""),
			format!("{name}_db = {{ path = \"{name}_db\", features = [\"server\"] }}\n"),
		),
		None => (String::new(), String::new()),
	};
	let native_members = if native_hosts {
		", \"ios\", \"android\", \"macos\", \"windows\", \"linux\", \"tui\""
	} else {
		""
	};

	Ok(format!(
		r#"[package]
name = "{name}"
version = "0.1.0"
edition = "2024"
publish = false

[workspace]
resolver = "2"
members = ["{name}_app", "{name}_backend", "{name}_shared"{database_member}{native_members}]
default-members = ["."]

[features]
default = ["ssr"]
ssr = ["{name}_app/web", "{name}_app/ssr", "leptoskit/ssr", "leptoskit_router/ssr"]

[dependencies]
{name}_app = {{ path = "{name}_app", default-features = false }}
{name}_backend = {{ path = "{name}_backend" }}
{database_dependency}leptoskit = {dependency}
leptoskit_router = {router}

[profile.release]
lto = "thin"
codegen-units = 1

# Keep host proc-macros loadable on macOS 27 (rust-lang/rust#157750).
[profile.release.build-override]
strip = "none"
"#
	))
}

/// One application library supplies SSR, browser Wasm, and native Wasm exports.
///
/// With a database, the app uses the query cache and the RPC client, and a
/// native build keeps its own executor for their tasks. With sign-in it also
/// uses the auth client.
fn app_manifest(name: &str, sdk: Option<&Utf8Path>, auth: bool, database: bool) -> Result<String> {
	let features: &[&str] = match (auth, database) {
		(true, _) => &["auth", "auth-ui", "query", "rpc"],
		(false, true) => &["query", "rpc"],
		(false, false) => &[],
	};

	let dependency = sdk_dependency("leptoskit", sdk, features)?;
	let router = sdk_dependency("leptoskit_router", sdk, &[])?;
	let (native, executor) = if auth || database {
		(
			"\"leptoskit/guest\", \"dep:futures\"",
			"# The native build's executor for query and sign-in requests.\nfutures = { version = \
			 \"0.3\", default-features = false, features = [\"executor\"], optional = true }\n",
		)
	} else {
		("\"leptoskit/guest\"", "")
	};

	let build_dependency = sdk_dependency("leptoskit_build", sdk, &[])?;

	let wasm_bindgen = crate::wasm::embedded_wasm_bindgen();
	Ok(format!(
		r#"[package]
name = "{name}_app"
version = "0.1.0"
edition = "2024"
publish = false

[lib]
crate-type = ["rlib", "cdylib"]

[features]
default = []
web = ["leptoskit/web", "leptoskit_router/web", "dep:wasm-bindgen"]
native = [{native}]
ios = ["native", "leptoskit/ios"]
android = ["native", "leptoskit/android"]
macos = ["native", "leptoskit/macos"]
windows = ["native", "leptoskit/windows"]
linux = ["native", "leptoskit/linux"]
tui = ["native", "leptoskit/tui"]
csr = ["web", "leptoskit/csr"]
hydrate = ["web", "leptoskit/hydrate"]
ssr = ["web", "leptoskit/ssr", "leptoskit_router/ssr"]
# The DevTools agents; `leptoskit dev` turns this on, `leptoskit build` never does.
devtools = ["leptoskit/devtools"]

[dependencies]
{name}_shared = {{ path = "../{name}_shared" }}
leptoskit = {dependency}
leptoskit_router = {router}
# The embedded wasm-bindgen CLI accepts exactly its matching library version.
wasm-bindgen = {{ version = "={wasm_bindgen}", optional = true }}
{executor}
[build-dependencies]
leptoskit_build = {build_dependency}
"#
	))
}

/// Platform folders contain app-owned native integration and host manifests.
#[expect(
	clippy::too_many_lines,
	reason = "one list of platform files reads better than several partial lists"
)]
fn platform_files(
	config: &LeptoskitConfig,
	sdk: Option<&Utf8Path>,
) -> Result<Vec<(String, String)>> {
	let name = &config.app.name;
	let package = &config.native.package_id;
	let expand = |source: &str| {
		source
			.replace("__PACKAGE__", package)
			.replace("__NAME__", name)
			.replace("__VERSION__", "0.1.0")
	};
	let mut files = vec![
		(
			"ios/App.swift".into(),
			include_str!("native/templates/App.swift").into(),
		),
		(
			"ios/Info.plist".into(),
			expand(include_str!("native/templates/Info.plist")),
		),
		(
			"ios/AppUITests.swift".into(),
			include_str!("new_project/templates/AppUITests.swift").into(),
		),
		(
			"macos/App.swift".into(),
			include_str!("native/templates/MacApp.swift").into(),
		),
		(
			"macos/Info.plist".into(),
			expand(include_str!("native/templates/MacInfo.plist")),
		),
		(
			"android/gradlew".into(),
			include_str!("native/templates/gradle/gradlew").into(),
		),
		(
			"android/gradlew.bat".into(),
			include_str!("native/templates/gradle/gradlew.bat").into(),
		),
		(
			"android/gradle/wrapper/gradle-wrapper.properties".into(),
			include_str!("native/templates/gradle/gradle-wrapper.properties").into(),
		),
		(
			"android/gradle/LICENSE".into(),
			include_str!("native/templates/gradle/LICENSE").into(),
		),
		(
			"android/settings.gradle.kts".into(),
			"pluginManagement { repositories { google(); mavenCentral(); gradlePluginPortal() } \
			 }\ndependencyResolutionManagement { \
			 repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS); repositories { \
			 google(); mavenCentral() } }\nrootProject.name = \
			 \"LeptosKitApp\"\ninclude(\":app\")\n"
				.into(),
		),
		(
			"android/build.gradle.kts".into(),
			"plugins {\n    id(\"com.android.application\") version \"9.0.1\" apply false\n    // \
			 Applied by the app module only when leptoskit's generated\n    // configuration \
			 lists it, which happens when [native.android] push\n    // opts the app into push \
			 enrollment.\n    id(\"com.google.gms.google-services\") version \"4.6.0\" apply \
			 false\n}\n"
				.into(),
		),
		(
			"android/gradle.properties".into(),
			"org.gradle.jvmargs=-Xmx2g\norg.gradle.workers.max=2\nandroid.useAndroidX=true\n"
				.into(),
		),
		(
			"android/app/build.gradle.kts".into(),
			expand(include_str!("native/templates/build.gradle.kts"))
				.replace("../../../.leptoskit", "../../.leptoskit")
				.replace(".leptoskit/mobile", ".leptoskit/android/mobile"),
		),
		(
			// App-owned; the rules the JNI library needs are regenerated in
			// .leptoskit/android so they track the bridge version.
			"android/app/proguard-rules.pro".into(),
			"# R8 rules for this app's own code. leptoskit writes the rules its native library \
			 needs\n# to .leptoskit/android/proguard-rules.pro on every build.\n"
				.into(),
		),
		(
			"android/app/src/main/AndroidManifest.xml".into(),
			expand(include_str!("native/templates/AndroidManifest.xml")),
		),
		(
			"android/app/src/main/res/values/styles.xml".into(),
			include_str!("native/templates/styles.xml").into(),
		),
		(
			"android/app/src/main/java/MainActivity.kt".into(),
			include_str!("native/templates/MainActivity.kt")
				.replace("dev.leptoskit.generated", package),
		),
		(
			"android/app/src/androidTest/java/NativeAppTest.kt".into(),
			include_str!("new_project/templates/NativeAppTest.kt")
				.replace("dev.leptoskit.generated", package),
		),
		(
			"windows/src/main.rs".into(),
			expand(include_str!("native/templates/WindowsMain.rs")),
		),
		(
			"linux/src/main.rs".into(),
			expand(include_str!("native/templates/LinuxMain.rs")),
		),
		(
			"windows/src/runtime.rs".into(),
			include_str!("native/templates/DesktopRuntime.rs").into(),
		),
		(
			"linux/src/runtime.rs".into(),
			include_str!("native/templates/DesktopRuntime.rs").into(),
		),
		(
			"tui/src/main.rs".into(),
			expand(include_str!("native/templates/TuiMain.rs")),
		),
		(
			"tui/src/runtime.rs".into(),
			include_str!("native/templates/DesktopRuntime.rs").into(),
		),
		(
			"windows/build.rs".into(),
			include_str!("native/templates/WindowsBuild.rs").into(),
		),
		(
			"windows/app.manifest".into(),
			include_str!("native/templates/WindowsManifest.xml").into(),
		),
	];

	for platform in NATIVE_PLATFORMS {
		files.push((
			format!("{platform}/Cargo.toml"),
			host_manifest(
				name,
				platform,
				sdk,
				config.auth.is_some(),
				config.db.is_some(),
			)?,
		));
		// The terminal runs on every desktop; its gate is the architecture.
		let gate = if platform == "tui" {
			"#[cfg(not(target_arch = \"wasm32\"))]"
		} else {
			&format!("#[cfg(target_os = \"{platform}\")]")
		};

		files.push((
			format!("{platform}/src/lib.rs"),
			format!(
				"//! Platform host registration generated from this runner's \
				 dependencies.\n{gate}\ninclude!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \
				 \"/../.leptoskit/{platform}/registrant.rs\"));\n"
			),
		));
	}

	Ok(files)
}

/// OS dependencies are isolated in runner crates and never enter the Wasm app.
///
/// With sign-in, the hosts that run runtime plugins depend on the ones the
/// client needs, since only a host's direct dependencies can register them.
/// A database app without sign-in needs the HTTP plugin for its operations.
fn host_manifest(
	name: &str,
	platform: &str,
	sdk: Option<&Utf8Path>,
	auth: bool,
	database: bool,
) -> Result<String> {
	let ffi = sdk_dependency("leptoskit_bridge_ffi", sdk, &["app-core"])?;
	// The terminal runner builds wherever cargo does, so its gate is the
	// architecture; the widget runners stay behind their operating systems.
	let gate = if platform == "tui" {
		"not(target_arch = \"wasm32\")".to_owned()
	} else {
		format!("target_os = \"{platform}\"")
	};

	let mut manifest = format!(
		"[package]\nname = \"{name}_{platform}\"\nversion = \"0.1.0\"\nedition = \
		 \"2024\"\npublish = false\n\n[lib]\nname = \"leptoskit_app\"\ncrate-type = \
		 [\"staticlib\"]\n"
	);

	if matches!(platform, "windows" | "linux") {
		manifest.push_str(
			"\n[features]\ncodepush = [\"leptoskit/codepush-http\"]\ndev-reload = \
			 [\"leptoskit/codepush-http\"]\nrive = [\"leptoskit/rive\"]\n",
		);
	}

	writeln!(
		manifest,
		"\n[target.'cfg({gate})'.dependencies]\nleptoskit_bridge_ffi = {ffi}"
	)?;

	if (auth || database) && PLUGIN_PLATFORMS.contains(&platform) {
		let plugins: &[(&str, &str)] = if auth {
			&AUTH_PLUGINS
		} else {
			&AUTH_PLUGINS[..1]
		};

		for (_, package) in plugins {
			writeln!(
				manifest,
				"{package} = {}",
				sdk_dependency(package, sdk, &[])?
			)?;
		}
	}

	if matches!(platform, "windows" | "linux" | "tui") {
		let feature = match platform {
			"linux" => "gtk",
			"tui" => "tui",
			_ => "windows",
		};

		let dependency = sdk_dependency("leptoskit", sdk, &["wasm", feature])?;
		writeln!(manifest, "leptoskit = {dependency}")?;
		writeln!(
			manifest,
			"\n[[bin]]\nname = \"{}-{platform}\"\npath = \"src/main.rs\"\n",
			name.replace('_', "-")
		)?;
	}

	Ok(manifest)
}

/// The CSR document also documents the browser bootstrap for custom web hosts.
pub(crate) fn index_html(name: &str) -> String {
	let lib = format!("{}_app", name.replace('-', "_"));
	format!(
		r#"<!doctype html>
<html lang="en">
  <head>
    <meta charset="utf-8" />
    <meta name="viewport" content="width=device-width, initial-scale=1" />
    <link rel="icon" href="data:," />
    <title>{name}</title>
    <link rel="stylesheet" href="/assets/app.css" />
  </head>
  <body>
    <script type="module">
      import init from "/pkg/{lib}.js";
      await init({{ module_or_path: "/pkg/{lib}_bg.wasm" }});
    </script>
  </body>
</html>
"#
	)
}

/// Explains source ownership, platform overrides, and normal build commands.
fn readme(name: &str) -> String {
	format!(
		r#"# {name}

Write the application once in `{name}_app`. The browser, web SSR server, and native runners render the same screen and behavior. `{name}_backend` implements RPC endpoints; `{name}_shared` holds their serializable contracts. The root server imports the app and backend, while application builds never import backend implementation.

```sh
leptoskit build
leptoskit dev
leptoskit build --platform ios
leptoskit build --platform android
leptoskit build --platform macos
leptoskit build --platform windows
leptoskit build --platform linux
```

All six destinations are enabled in `leptoskit.toml`. Each build activates exactly one platform feature in `{name}_app`; add optional dependencies to that feature when they support the app's actual compilation target. Native app code compiles to Wasm, so UIKit, JNI, and other OS dependencies belong in the corresponding runner's Cargo manifest or a native plugin.

`src/main.rs` starts the SSR server and serves browser files. The backend's `health` server function answers `GET /api/health`, and `#[api]` publishes it: `leptoskit rpc spec` prints the published API, and `leptoskit rpc generate --target typescript` writes a typed client for it. Shared assets live in `assets/`. `web/index.html` supplies the document for CSR mode (`app.render = "csr"`); SSR uses the shared app's `shell` function.

## File routes

Screens live under `{name}_app/src/routes/`. The starter opens on Home, with Kit and Platforms beside it in the tab bar. The `router` plugin regenerates `{name}_app/src/routes.rs` on `leptoskit dev` and `leptoskit build` (or run `leptoskit plugin:router routes`). Edit the files under `routes/`; do not edit the generated module by hand.

For a module that is not a route — a reusable component, for example — `leptoskit::platform_module!` still picks a per-platform file (`thing.ios.rs`, `thing.android.rs`, …) beside the shared one. Per-platform *route* files are not supported yet; use `cfg!(feature = "…")` inside a route when one platform must differ.

`ios/`, `android/`, `macos/`, `windows/`, and `linux/` are app-owned platform runners. Install the matching SDK when building a destination. All generated registrants, SDK integration files, and build intermediates stay under `.leptoskit/<platform>/`, which is ignored by Git. Prepare a native target before opening its generated Xcode project or the app-owned `android/` Gradle project.

`leptoskit dev` resolves `monosecret.toml` through Monosecret before starting. Install Monosecret, then store credentials in its keyring or your team's provider. The manifest declares names; keep secret values out of Git. Use `leptoskit dev --no-secrets` when your host supplies the environment. In production, run `monosecret run -- ./target/release/{name}`. See [secret management](https://leptoskit.dev/docs/guide/secrets.html).

The starter grants no native plugin capabilities unless the app needs them. Add native plugins to the runner's direct Cargo dependencies and grant them explicitly in `native.plugins`.
"#
	)
}

/// Where the release workflow goes.
pub const RELEASE_WORKFLOW: &str = ".github/workflows/release.yml";

/// The GitHub Actions workflow that runs `leptoskit publish` on a version
/// tag, installing this version of the CLI.
#[must_use]
pub fn release_workflow() -> String {
	include_str!("new_project/templates/release.yml")
		.replace("__VERSION__", env!("CARGO_PKG_VERSION"))
}

/// Stable root template files, independent of the chosen application name.
pub fn template_files() -> &'static [&'static str] {
	&[
		leptoskit_config::CONFIG_FILE,
		"monosecret.toml",
		"rust-toolchain.toml",
		".gitignore",
		"Cargo.toml",
		"src/main.rs",
		RELEASE_WORKFLOW,
		"web/index.html",
		"assets/app.css",
		"README.md",
	]
}

/// The `rust-toolchain.toml` every new app gets.
fn rust_toolchain_toml() -> String {
	format!(
		"[toolchain]\nchannel = \"{APP_RUST_TOOLCHAIN_CHANNEL}\"\ntargets = \
		 [\"wasm32-unknown-unknown\"]\n"
	)
}

/// Ensures the workspace contains its shared crates and every platform runner.
///
/// # Errors
///
/// Returns an error naming the first missing source file.
pub fn verify_scaffold(dir: &Path) -> Result<()> {
	for file in template_files() {
		anyhow::ensure!(dir.join(file).is_file(), "scaffold is missing {file}");
	}

	let config = LeptoskitConfig::load_from(dir)?;
	let name = config.app.name;

	for file in [
		format!("{name}_app/src/lib.rs"),
		format!("{name}_app/src/routes.rs"),
		format!("{name}_app/src/routes/index.rs"),
		format!("{name}_app/src/routes/kit.rs"),
		format!("{name}_app/src/routes/platforms.rs"),
		format!("{name}_app/src/routes/_layout.rs"),
		format!("{name}_app/src/routes/+not-found.rs"),
		format!("{name}_backend/src/rpc/mod.rs"),
		format!("{name}_shared/src/lib.rs"),
	] {
		anyhow::ensure!(dir.join(&file).is_file(), "scaffold is missing {file}");
	}

	for platform in NATIVE_PLATFORMS {
		let file = format!("{platform}/Cargo.toml");
		anyhow::ensure!(dir.join(&file).is_file(), "scaffold is missing {file}");
	}

	Ok(())
}

/// A value-free secret contract. SQLite's local URL is a non-secret default.
fn secrets_manifest(config: &LeptoskitConfig) -> Result<String> {
	let mut secrets = toml::Table::new();
	let mut database = toml::Table::new();
	database.insert("description".into(), "Database connection URL".into());
	database.insert("required".into(), false.into());

	if let Some(db) = &config.db {
		// Match the generated server's local SQLite fallback.
		if db.dialect == DbDialect::Sqlite {
			database.insert(
				"default".into(),
				format!("sqlite://{}.sqlite3", config.app.name).into(),
			);
		}
	}

	let database_name = config
		.db
		.as_ref()
		.map_or("DATABASE_URL", |db| db.url_env.as_str());

	secrets.insert(database_name.into(), database.into());

	if let Some(auth) = &config.auth {
		let mut keys = toml::Table::new();
		keys.insert("description".into(), "Sign-in encryption key ring".into());
		keys.insert("required".into(), true.into());
		secrets.insert(auth.keys_env.clone(), keys.into());
	}

	let mut project = toml::Table::new();
	project.insert("name".into(), config.app.name.clone().into());
	project.insert("revision".into(), "1.0".into());
	let mut defaults = toml::Table::new();
	defaults.insert(
		"providers".into(),
		vec![toml::Value::from("env"), toml::Value::from("keyring")].into(),
	);
	let mut profiles = toml::Table::new();
	profiles.insert("default".into(), secrets.into());
	let mut manifest = toml::Table::new();

	manifest.insert("project".into(), project.into());
	manifest.insert("defaults".into(), defaults.into());
	manifest.insert("profiles".into(), profiles.into());
	Ok(format!(
		"# Monosecret resolves these names before leptoskit dev starts.\n# Commit declarations; \
		 store values in a provider, never in this file.\n{}",
		toml::to_string_pretty(&manifest)?
	))
}

#[cfg(test)]
mod tests {
	use quote::ToTokens as _;

	use super::host_manifest;

	#[test]
	fn browser_clients_start_inside_the_mount_owner() {
		for template in [
			include_str!("new_project/templates/app_db.rs"),
			include_str!("new_project/templates/app_auth.rs"),
		] {
			for entry in ["hydrate", "start"] {
				let syntax = syn::parse_file(template).unwrap();
				let body = syntax
					.items
					.into_iter()
					.find_map(|item| match item {
						syn::Item::Fn(function) if function.sig.ident == entry => {
							Some(function.block)
						}

						_ => None,
					})
					.expect("browser entrypoint");
				let directory = tempfile::tempdir().unwrap();
				let source = directory.path().join("entry.rs");
				let binary = directory.path().join("entry-test");
				let fixture = r#"
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
static IN_OWNER: AtomicBool = AtomicBool::new(false);
static CONFIGURES: AtomicUsize = AtomicUsize::new(0);
static RENDERS: AtomicUsize = AtomicUsize::new(0);
static FORGOTTEN: AtomicBool = AtomicBool::new(false);
#[allow(dead_code)]
mod leptoskit {
    pub mod reactive {
        pub struct Owner;
        impl Owner {
            pub fn current_shared_context() -> Option<()> {
                assert!(crate::IN_OWNER.load(crate::Ordering::SeqCst), "shared context requires the mount owner");
                None
            }
            pub fn new_root(_: Option<()>) -> Self { Self }
            pub fn with<T>(&self, f: impl FnOnce() -> T) -> T {
                let previous = crate::IN_OWNER.swap(true, crate::Ordering::SeqCst);
                let out = f();
                crate::IN_OWNER.store(previous, crate::Ordering::SeqCst);
                out
            }
        }
    }
    pub mod web {
        pub struct MountedHandle;
        impl MountedHandle {
            pub fn forget(self) {
                crate::FORGOTTEN.store(true, crate::Ordering::SeqCst);
            }
        }
        pub fn hydrate_html_body(render: impl Fn() + Send + Sync + 'static) -> MountedHandle {
            crate::IN_OWNER.store(true, crate::Ordering::SeqCst);
            render();
            render();
            crate::IN_OWNER.store(false, crate::Ordering::SeqCst);
            MountedHandle
        }
        pub fn mount_html_to_body(render: impl Fn() + Send + Sync + 'static) -> MountedHandle {
            hydrate_html_body(render)
        }
    }
    pub mod rpc {
        pub mod client {
            pub struct ClientConfig;
            impl ClientConfig { pub fn new() -> Self { Self } }
            pub fn configure(_: ClientConfig) {
                assert!(crate::IN_OWNER.load(crate::Ordering::SeqCst), "configure requires the mount's executor and owner");
                crate::CONFIGURES.fetch_add(1, crate::Ordering::SeqCst);
            }
        }
    }
    pub mod auth { pub use super::rpc::client; }
}
#[allow(non_snake_case)]
fn App() {
    assert_eq!(CONFIGURES.load(Ordering::SeqCst), 1);
    RENDERS.fetch_add(1, Ordering::SeqCst);
}
fn entry() __ENTRY_BODY__
#[test]
fn startup() {
    entry();
    assert_eq!(CONFIGURES.load(Ordering::SeqCst), 1);
    assert_eq!(RENDERS.load(Ordering::SeqCst), 2);
    assert!(FORGOTTEN.load(Ordering::SeqCst));
}
"#;
				std::fs::write(
					&source,
					fixture.replace("__ENTRY_BODY__", &body.to_token_stream().to_string()),
				)
				.unwrap();

				let compiled = std::process::Command::new("rustc")
					.args(["--edition=2024", "--test"])
					.arg(&source)
					.arg("-o")
					.arg(&binary)
					.output()
					.unwrap();
				assert!(
					compiled.status.success(),
					"{}",
					String::from_utf8_lossy(&compiled.stderr)
				);
				let ran = std::process::Command::new(binary).output().unwrap();
				assert!(
					ran.status.success(),
					"{entry}: {}",
					String::from_utf8_lossy(&ran.stdout)
				);
			}
		}
	}

	#[test]
	fn the_router_plugin_points_at_the_app_crate_routes() {
		let plugin = super::router_plugin("water");
		assert_eq!(plugin.name, "router");
		assert_eq!(
			plugin.options.get("dir").and_then(toml::Value::as_str),
			Some("water_app/src/routes")
		);
	}

	#[test]
	fn the_starter_routes_generate_a_home_navigation_module() {
		let source = super::generated_routes_module(&[
			("index.rs", include_str!("new_project/templates/index.rs")),
			("kit.rs", include_str!("new_project/templates/kit.rs")),
			(
				"platforms.rs",
				include_str!("new_project/templates/platforms.rs"),
			),
			(
				"_layout.rs",
				include_str!("new_project/templates/layout.rs"),
			),
			(
				"+not-found.rs",
				include_str!("new_project/templates/not_found.rs"),
			),
		])
		.expect("generate starter routes");
		assert!(source.contains("@generated"), "{source}");
		assert!(source.contains("pub type Navigation"), "{source}");
		assert!(source.contains("Route::Home"), "{source}");
		assert!(source.contains("Route::Kit"), "{source}");
		assert!(source.contains("Route::Platforms"), "{source}");
		assert!(source.contains("navigator()"), "{source}");
		assert!(source.contains("NotFound"), "{source}");
	}

	#[test]
	fn the_generated_notes_screen_uses_the_shared_operations() {
		let notes = include_str!("new_project/templates/notes.rs");
		assert!(notes.contains("use __CRATE___shared::AddNote;"), "{notes}");
		assert!(
			notes.contains("use __CRATE___shared::Notes as NotesQuery;"),
			"{notes}"
		);
		assert!(notes.contains("use_live(|| NotesQuery {})"), "{notes}");
		assert!(notes.contains("use_rpc_query(|| NotesQuery {})"), "{notes}");
		assert!(notes.contains("remove_queries"), "{notes}");
		assert!(notes.contains("MAX_BODY"), "{notes}");

		for state in ["Loading notes…", "No notes yet.", "Saved.", "Refresh"] {
			assert!(notes.contains(state), "missing {state:?}: {notes}");
		}

		let auth = include_str!("new_project/templates/app_auth.rs");
		assert!(auth.contains("Notes::new(identity.clone())"), "{auth}");
		assert!(auth.contains("child.cleanup()"), "{auth}");
		assert!(auth.contains("notes.owns(&identity)"), "{auth}");

		let database = include_str!("new_project/templates/app_db.rs");
		assert!(database.contains("Notes::shared()"), "{database}");
		assert!(database.contains("origin(SERVER)"), "{database}");

		let home = include_str!("new_project/templates/index_auth.rs");
		assert!(home.contains("shell.notes()"), "{home}");
		assert!(
			auth.contains("routes::Navigation::") && database.contains("routes::Navigation::"),
			"database and auth scaffolds must render through the file router"
		);
	}

	#[test]
	fn every_server_exports_its_api_before_it_starts_anything() {
		for (template, source) in [
			("server.rs", include_str!("new_project/templates/server.rs")),
			(
				"server_db.rs",
				include_str!("new_project/templates/server_db.rs"),
			),
			(
				"server_auth.rs",
				include_str!("new_project/templates/server_auth.rs"),
			),
		] {
			let export = source
				.find("leptoskit::rpc::spec::export_if_requested();")
				.unwrap_or_else(|| panic!("{template} never exports its API"));

			// Configuration, roles, the database, sign-in's keys, and the
			// listener: none may run before the export, or exporting the spec
			// would need the server's environment.
			for start in [
				"ShellOptions::from_env(",
				"Roles::from_env_and_args(",
				"Db::connect(",
				"sign_in::service",
				"TcpListener::bind(",
			] {
				if let Some(at) = source.find(start) {
					assert!(export < at, "{template} runs `{start}` before exporting");
				}
			}
		}
	}

	#[test]
	fn the_terminal_host_is_gated_on_the_architecture_alone() {
		let manifest = host_manifest("demo", "tui", None, true, true).unwrap();
		assert_eq!(manifest.matches("[target.").count(), 1, "{manifest}");
		assert!(manifest.contains("[target.'cfg(not(target_arch = \"wasm32\"))'.dependencies]"));
		assert!(!manifest.contains("target_os = \"tui\""));
		assert!(manifest.contains("name = \"demo-tui\""));
		assert!(manifest.contains("features = [\"app-core\"]"), "{manifest}");
		assert!(
			manifest.contains("features = [\"wasm\", \"tui\"]"),
			"{manifest}"
		);
		assert!(!manifest.contains("codepush-http"), "{manifest}");

		let linux = host_manifest("demo", "linux", None, true, true).unwrap();
		assert!(linux.contains("[target.'cfg(target_os = \"linux\")'.dependencies]"));
		assert!(linux.contains("features = [\"app-core\"]"), "{linux}");
		assert!(linux.contains("features = [\"wasm\", \"gtk\"]"), "{linux}");
		assert!(
			linux.contains("dev-reload = [\"leptoskit/codepush-http\"]"),
			"{linux}"
		);
		assert!(linux.contains("rive = [\"leptoskit/rive\"]"), "{linux}");

		let windows = host_manifest("demo", "windows", None, true, true).unwrap();
		assert!(windows.contains("features = [\"app-core\"]"), "{windows}");
		assert!(
			windows.contains("features = [\"wasm\", \"windows\"]"),
			"{windows}"
		);
		assert!(
			windows.contains("dev-reload = [\"leptoskit/codepush-http\"]"),
			"{windows}"
		);
		assert!(windows.contains("rive = [\"leptoskit/rive\"]"), "{windows}");
		assert!(windows.contains("leptoskit_plugin_http"), "{windows}");
		assert!(manifest.contains("leptoskit_plugin_http"), "{manifest}");
	}

	#[test]
	fn plugin_hosts_depend_on_the_sign_in_plugins_only_with_sign_in() {
		for platform in ["ios", "android", "macos", "linux", "windows", "tui"] {
			let with = host_manifest("demo", platform, None, true, true).unwrap();
			assert!(
				with.contains("leptoskit_plugin_http = { version = "),
				"{with}"
			);
			assert!(
				with.contains("leptoskit_plugin_secure_store = { version = "),
				"{with}"
			);

			let without = host_manifest("demo", platform, None, false, false).unwrap();
			assert!(!without.contains("leptoskit_plugin_"), "{without}");
		}
	}

	#[test]
	fn database_hosts_depend_on_the_http_plugin() {
		for platform in ["ios", "android", "macos", "linux", "windows", "tui"] {
			let with = host_manifest("demo", platform, None, false, true).unwrap();
			assert!(
				with.contains("leptoskit_plugin_http = { version = "),
				"{with}"
			);
			assert!(!with.contains("leptoskit_plugin_secure_store"), "{with}");
		}
	}

	#[test]
	fn watch_platforms_use_the_experimental_starter() {
		use leptoskit_config::DbDialect;
		use leptoskit_config::Platform;

		for platform in [Platform::Wearos, Platform::Watchos] {
			let root = std::env::temp_dir().join(format!(
				"leptoskit-new-watch-{}-{}",
				platform,
				std::process::id()
			));
			let _ = std::fs::remove_dir_all(&root);
			super::run_with_options(
				root.to_str().unwrap(),
				platform,
				Some("steps"),
				None,
				None,
				false,
				false,
			)
			.unwrap();
			assert!(root.join("leptoskit.toml").is_file());
			let _ = std::fs::remove_dir_all(&root);

			let blocked = std::env::temp_dir().join(format!(
				"leptoskit-new-watch-blocked-{}-{}",
				platform,
				std::process::id()
			));
			let _ = std::fs::remove_dir_all(&blocked);
			let database_error = super::run_with_options(
				blocked.to_str().unwrap(),
				platform,
				Some("steps"),
				None,
				Some(DbDialect::Sqlite),
				false,
				false,
			)
			.unwrap_err()
			.to_string();
			assert!(database_error.contains("no server"), "{database_error}");
			let extension_error = super::run_with_options(
				blocked.to_str().unwrap(),
				platform,
				Some("steps"),
				None,
				None,
				true,
				false,
			)
			.unwrap_err()
			.to_string();
			assert!(
				extension_error.contains("no web client"),
				"{extension_error}"
			);
		}
	}

	#[test]
	fn web_only_and_cloud_options_configure_platforms_cloud_and_postgres() {
		use leptoskit_config::DbDialect;
		use leptoskit_config::LeptoskitConfig;
		use leptoskit_config::Platform;

		let root = tempfile::tempdir().unwrap();
		let dir = root.path().join("cloud_notes");
		super::run_configured(super::NewAppOptions {
			path: dir.to_str().unwrap(),
			platform: Platform::Web,
			name: Some("cloud_notes"),
			sdk: None,
			database: None,
			extension: false,
			auth: true,
			cloud: true,
			platforms: Some(vec![Platform::Web]),
			serve_port: None,
			quiet: true,
		})
		.unwrap();

		let config = LeptoskitConfig::load_from(&dir).unwrap();
		assert_eq!(config.app.platforms, [Platform::Web]);
		assert!(!dir.join("ios").exists());
		assert!(!dir.join("android").exists());
		assert!(config.cloud.is_some());
		assert_eq!(
			config.db.as_ref().map(|db| db.dialect),
			Some(DbDialect::Postgres),
			"--cloud with --auth and no --db must default to Postgres"
		);
	}
}
