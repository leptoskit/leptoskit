//! <!-- {=configSummary|trim|linePrefix:"//! ":true} -->
//!
//! The CLI, build pipeline, dev server, and native hosts all parse the same configuration,
//! so they agree on what the app is. Unknown keys and invalid combinations fail with the
//! file and field before a build starts.
//!
//! <!-- {/configSummary} -->
#![doc(
	html_logo_url = "https://raw.githubusercontent.com/leptoskit/leptoskit/main/docs/src/assets/icon.svg"
)]
#![doc(
	html_favicon_url = "https://raw.githubusercontent.com/leptoskit/leptoskit/main/docs/src/assets/mark.svg"
)]

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::fmt;
use std::path::Path;
use std::path::PathBuf;

use serde::Deserialize;
use serde::Serialize;

pub mod application;
pub mod assets;
pub mod cli;
pub mod cloud;
pub mod cms;
pub mod deployment;
pub mod extension;
pub mod flavor;
pub mod graph;

pub mod infra;

pub mod mcp;
pub mod migration;
pub mod publish;
#[cfg(feature = "schema")]
pub mod schema;

pub mod services;
pub mod updater;
pub mod verify;
pub mod widgets;
pub mod workspace;

pub use assets::AndroidIcons;
pub use assets::AppleIcons;
pub use assets::AssetExtensions;
pub use assets::IconPlatform;
pub use assets::IconsConfig;
pub use assets::PlatformIcons;
pub use assets::WebIcons;
pub use cli::CliConfig;
pub use cloud::CloudConfig;
pub use cloud::CloudVerificationMode;
pub use cloud::CloudVerifyConfig;
pub use cms::CmsCacheConfig;
pub use cms::CmsConfig;
pub use cms::CmsEnvironmentBinding;
pub use cms::CmsEnvironmentsConfig;
pub use cms::CmsFreshnessPolicy;
pub use cms::CmsImageFormat;
pub use cms::CmsMediaConfig;
pub use cms::CmsMode;
pub use cms::CmsSiteConfig;
pub use cms::CmsSiteTheme;
pub use cms::CmsWorkflowConfig;
pub use extension::Browser;
pub use extension::ContentScript;
pub use extension::ExtensionConfig;
pub use flavor::APP_TARGET_ENV;
pub use flavor::FLAVOR_ENV;
pub use flavor::SelectedFlavor;
pub use mcp::CustomMcpPluginConfig;
pub use mcp::GoogleMcpConfig;
pub use mcp::McpAuthMode;
pub use mcp::McpConfig;
pub use mcp::McpExpose;
pub use mcp::McpPluginsConfig;
pub use mcp::McpProvidersConfig;
pub use mcp::McpScopeVisibility;
pub use mcp::OpenAiMcpConfig;
pub use mcp::ProviderExtras;
pub use publish::PublishConfig;
pub use services::ResolvedService;
pub use services::ServiceConfig;
pub use services::ServiceManifest;
pub use services::ServiceSource;
pub use services::ServiceTrust;
pub use updater::UpdaterConfig;
pub use updater::UpdaterMode;
pub use updater::UpdaterProvider;
pub use updater::UpdaterSigningConfig;
pub use updater::UpdaterSigningPolicy;
pub use verify::AuditabilityProfile;
pub use verify::CapabilitiesConfig;
pub use verify::TrackingPolicy;
pub use verify::TransparencyLogConfig;
pub use verify::VerifyConfig;

/// The file leptoskit looks for at a project root.
pub const CONFIG_FILE: &str = "leptoskit.toml";

/// The configuration contract version, independent of the crate version.
/// Version 0 is unstable; version 1 will establish the first stable contract.
pub const SCHEMA_VERSION: u32 = 0;

/// Public editor schema pinned to the current configuration contract.
pub fn schema_url() -> String {
	format!("https://leptoskit.dev/schemas/leptoskit.v{SCHEMA_VERSION}.schema.json")
}

const fn default_schema_version() -> u32 {
	SCHEMA_VERSION
}

/// Everything leptoskit needs to build, serve, and ship a project.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct LeptoskitConfig {
	/// Frontends built from packages in this application's Cargo workspace.
	#[serde(skip_serializing_if = "BTreeMap::is_empty")]
	pub frontends: BTreeMap<String, application::FrontendConfig>,
	/// Named combinations of frontend, platform, server, and sidecars.
	#[serde(skip_serializing_if = "BTreeMap::is_empty")]
	pub targets: BTreeMap<String, application::TargetConfig>,
	/// The target resolved by the loader; never written into configuration.
	#[serde(skip)]
	pub selected_target: Option<String>,
	/// Build-time public environment variables compiled into the app (read with
	/// `env!`). Never put secrets here.
	#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
	pub env: BTreeMap<String, String>,
	/// Named app flavors that override keys above them (for example
	/// `[flavors.staging]`). The file without a flavor is production.
	#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
	#[cfg_attr(feature = "schema", schemars(schema_with = "schema::flavors"))]
	pub flavors: BTreeMap<String, toml::Table>,
	/// The flavor resolved by the loader; never written into configuration.
	#[serde(skip)]
	pub selected_flavor: Option<SelectedFlavor>,
	/// Unflavored effective package IDs per target, used to preserve each
	/// target's base namespace when resolving a target on a flavored config.
	#[serde(skip)]
	pub target_base_package_ids: BTreeMap<String, String>,
	/// Configuration contract version. Version 0 is unstable; breaking changes
	/// are expected until version 1. Omitted versions are accepted for existing
	/// projects; `leptoskit migrate` writes the current version.
	#[serde(default = "default_schema_version")]
	#[cfg_attr(feature = "schema", schemars(schema_with = "schema::version"))]
	pub schema_version: u32,
	/// The application identity and platform defaults.
	pub app: AppConfig,
	/// Development and production server settings.
	pub serve: ServeConfig,
	/// Build pipeline settings.
	pub build: BuildConfig,
	/// What release builds ship: optimization, compression, and the size
	/// budget.
	pub bundle: BundleConfig,
	/// Native app settings.
	pub native: NativeConfig,
	/// Over-the-air update settings.
	pub codepush: CodePushConfig,
	/// Native desktop automatic update settings (`[updater]`). Omitted from
	/// serialized configuration while it holds the defaults.
	#[serde(skip_serializing_if = "UpdaterConfig::is_default")]
	pub updater: UpdaterConfig,
	/// The published RPC: what `leptoskit rpc` describes and generates
	/// clients for.
	pub rpc: RpcConfig,
	/// App-specific CLI binaries and signed releases.
	#[serde(skip_serializing_if = "CliConfig::is_default")]
	pub cli: CliConfig,
	/// Model Context Protocol server and AI provider plugin generation.
	/// Present when the app sets `[mcp]`.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub mcp: Option<McpConfig>,
	/// File routes. The router is on when the table is present, even empty.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub router: Option<RouterConfig>,
	/// Translations. Message generation is on when the table is present,
	/// even empty.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub l10n: Option<L10nConfig>,
	/// The database. `leptoskit db` is on when the table is present, even
	/// empty.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub db: Option<DbConfig>,
	/// Managed infrastructure and container release settings.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub infra: Option<infra::InfraConfig>,
	/// Sign-in. Present when the app uses `leptoskit::auth`.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub auth: Option<AuthConfig>,
	/// The browser extension. Present when `extension` is one of the app's
	/// platforms.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub extension: Option<ExtensionConfig>,
	/// The stores `leptoskit publish` uploads to. Credentials never go
	/// here.
	#[serde(skip_serializing_if = "PublishConfig::is_empty")]
	pub publish: PublishConfig,
	/// `LeptosKit` Cloud: where the cloud runs the app, and how big. Present
	/// once `lk cloud launch` has run, or when written by hand.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub cloud: Option<CloudConfig>,
	/// Database-backed dynamic content, Canvist collaborative editing, attached
	/// blogs/sub-sites, media optimization, and agent CMS workflows (`[cms]`).
	#[serde(skip_serializing_if = "Option::is_none")]
	pub cms: Option<CmsConfig>,
	/// The leptos and leptoskit plugins activated for this project.
	pub plugins: Vec<PluginSpec>,
	/// Services: other processes the app runs beside its server, each with
	/// its own port, data, and operations.
	#[serde(skip_serializing_if = "BTreeMap::is_empty")]
	pub services: BTreeMap<String, ServiceConfig>,
	/// Named, trusted build recipes for independently published outputs.
	#[serde(skip_serializing_if = "BTreeMap::is_empty")]
	pub artifacts: BTreeMap<String, deployment::Artifact>,
	/// How `leptoskit format` lays out markup. Omitted from serialized
	/// configuration while it holds the defaults.
	#[serde(skip_serializing_if = "FormatConfig::is_default")]
	pub format: FormatConfig,
	/// What `leptoskit lint` checks. Omitted from serialized configuration
	/// while it holds the defaults.
	#[serde(skip_serializing_if = "LintConfig::is_default")]
	pub lint: LintConfig,
	/// Design tokens for Tailwind `var(--name)` utilities. Present when the
	/// app sets `[theme]`; install at startup with
	/// `Theme::install_maps`.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub theme: Option<ThemeConfig>,
	/// Full-stack release verification, transparency log, and behavioral
	/// capabilities (`[verify]`).
	#[serde(skip_serializing_if = "Option::is_none")]
	pub verify: Option<VerifyConfig>,
}

impl Default for LeptoskitConfig {
	fn default() -> Self {
		Self {
			frontends: BTreeMap::new(),
			targets: BTreeMap::new(),
			selected_target: None,
			env: BTreeMap::new(),
			flavors: BTreeMap::new(),
			selected_flavor: None,
			target_base_package_ids: BTreeMap::new(),
			schema_version: SCHEMA_VERSION,
			app: AppConfig::default(),
			serve: ServeConfig::default(),
			build: BuildConfig::default(),
			bundle: BundleConfig::default(),
			native: NativeConfig::default(),
			codepush: CodePushConfig::default(),
			updater: UpdaterConfig::default(),
			rpc: RpcConfig::default(),
			cli: CliConfig::default(),
			mcp: None,
			router: None,
			l10n: None,
			db: None,
			infra: None,
			auth: None,
			extension: None,
			publish: PublishConfig::default(),
			cloud: None,
			cms: None,
			plugins: Vec::new(),
			services: BTreeMap::new(),
			artifacts: BTreeMap::new(),
			format: FormatConfig::default(),
			lint: LintConfig::default(),
			theme: None,
			verify: None,
		}
	}
}

/// Design tokens from the `[theme]` table, matching CSS custom properties
/// that Tailwind `var(--name)` utilities and the process-wide `Theme` map
/// resolve.
///
/// ```toml
/// [theme.colors]
/// brand = "#3b82f6"
/// ink = "black"
///
/// [theme.lengths]
/// gap = "1rem"
/// pad = "16px"
///
/// [theme.fonts.hand]
/// family = "Skribble Noto Sketch"
/// faces = [{ file = "fonts/NotoSketch-Regular.ttf" }]
/// ```
///
/// Call `Theme::install_maps(&theme.colors, &theme.lengths)` once at app
/// startup so native paint and the web `:root` sheet see the same names.
/// Fonts need no call: the build bundles them and every host registers them
/// before its first layout.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct ThemeConfig {
	/// Color tokens as hex (`#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`),
	/// `rgb(...)`, `rgba(...)`, `black`, `white`, or `transparent`. Keys may
	/// omit the leading `--`.
	#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
	pub colors: BTreeMap<String, String>,
	/// Length tokens as `px`, `rem`, `%`, `vw`, or `vh`. Keys may omit the
	/// leading `--`.
	#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
	pub lengths: BTreeMap<String, String>,
	/// Typefaces the app bundles, by custom property name: `[theme.fonts.hand]`
	/// is chosen with `font-[var(--hand)]` on every platform. Keys may omit
	/// the leading `--`, and may not also name a color or length.
	#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
	pub fonts: BTreeMap<String, FontConfig>,
	/// External CSS class names or trailing-`*` prefix patterns (such as
	/// `"bg-brand-*"` or `"text-mute"`) allowed to pass through the Tailwind
	/// validator verbatim when styled by an app-supplied stylesheet.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub allow_classes: Vec<String>,
	/// When `true`, unrecognized class tokens pass through verbatim into web
	/// `class` attributes instead of returning a Tailwind validation error.
	#[serde(default, skip_serializing_if = "is_default_value")]
	pub allow_unknown_classes: bool,
}

impl ThemeConfig {
	/// The most font faces an app may declare, across every family.
	pub const MAX_FONT_FACES: usize = 256;

	/// Whether every map is empty.
	#[must_use]
	pub fn is_empty(&self) -> bool {
		self.colors.is_empty()
			&& self.lengths.is_empty()
			&& self.fonts.is_empty()
			&& self.allow_classes.is_empty()
			&& !self.allow_unknown_classes
	}

	/// A human-readable problem with a color, length, or font entry, if any.
	#[must_use]
	pub fn problem(&self) -> Option<String> {
		for (name, value) in &self.colors {
			if let Err(reason) = validate_theme_color_name(name) {
				return Some(format!("colors.{name}: {reason}"));
			}

			if let Err(reason) = validate_theme_color_value(value) {
				return Some(format!("colors.{name}: {reason}"));
			}
		}

		for (name, value) in &self.lengths {
			if let Err(reason) = validate_theme_color_name(name) {
				return Some(format!("lengths.{name}: {reason}"));
			}

			if let Err(reason) = validate_theme_length_value(value) {
				return Some(format!("lengths.{name}: {reason}"));
			}
		}

		for (index, pattern) in self.allow_classes.iter().enumerate() {
			let trimmed = pattern.trim();

			if trimmed.is_empty() || trimmed.chars().any(char::is_whitespace) {
				return Some(format!(
					"allow_classes[{index}]: class pattern must be a single non-empty token"
				));
			}
		}

		let faces: usize = self.fonts.values().map(|font| font.faces.len()).sum();

		if faces > Self::MAX_FONT_FACES {
			return Some(format!(
				"fonts: declare at most {} faces in all; found {faces}",
				Self::MAX_FONT_FACES
			));
		}

		let mut seen_fonts = BTreeSet::new();

		for (name, font) in &self.fonts {
			if let Err(reason) = validate_theme_color_name(name) {
				return Some(format!("fonts.{name}: {reason}"));
			}

			let bare = theme_name(name);

			if !seen_fonts.insert(bare) {
				return Some(format!(
					"fonts.{name}: `--{bare}` is already declared under [theme.fonts]; declare \
					 each font family once"
				));
			}

			let shadowed = self
				.colors
				.keys()
				.chain(self.lengths.keys())
				.any(|other| theme_name(other) == bare);

			if shadowed {
				return Some(format!(
					"fonts.{name}: `--{bare}` already names a color or length; give the font its \
					 own name"
				));
			}

			if let Err(reason) = font.validate() {
				return Some(format!("fonts.{name}: {reason}"));
			}
		}

		None
	}

	/// The custom property name of a theme key, without its leading `--`:
	/// `hand` for both `hand` and `--hand`.
	#[must_use]
	pub fn property_name(key: &str) -> &str {
		theme_name(key)
	}
}

fn theme_name(key: &str) -> &str {
	key.trim().trim_start_matches('-')
}

/// A typeface the app bundles, from one `[theme.fonts.<name>]` table.
///
/// ```toml
/// [theme.fonts.hand]
/// family = "Skribble Noto Sketch"
/// faces = [
///   { file = "fonts/NotoSketch-Regular.ttf" },
///   { file = "fonts/NotoSketch-Bold.ttf", weight = 700 },
///   { file = "fonts/NotoSketch-Italic.ttf", style = "italic" },
/// ]
///
/// [theme.fonts.display]
/// faces = [{ file = "fonts/Recursive.ttf", weight = [300, 1000] }]
/// ```
///
/// Each face is one TrueType (`.ttf`) or OpenType (`.otf`) file inside the
/// app's `assets` folder. A face declares the weight it draws, or the
/// `[min, max]` range of a variable font's `wght` axis.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FontConfig {
	/// The family name the web stylesheet declares. Defaults to the table's
	/// key.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub family: Option<String>,
	/// The family's files, at least one.
	pub faces: Vec<FontFaceConfig>,
	/// How web pages load the family before they first draw. When it isn't
	/// set, a page carries the Latin letters of the family's body and bold
	/// faces, so the first frame is drawn in them, and fetches a file only for
	/// text that needs more of it. Set `true` for pages in another script, to
	/// fetch the body face's whole file along with the page too. Set `false`
	/// for a family that only some pages use, to do neither.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub preload: Option<bool>,
}

impl FontConfig {
	/// The longest family name accepted.
	pub const MAX_FAMILY_LEN: usize = 128;

	/// Checks the family name and every face.
	///
	/// # Errors
	///
	/// Returns a human-readable reason naming the first problem.
	pub fn validate(&self) -> Result<(), String> {
		if let Some(family) = &self.family {
			let family = family.trim();

			if family.is_empty() || family.len() > Self::MAX_FAMILY_LEN {
				return Err(format!(
					"family must be 1 to {} characters",
					Self::MAX_FAMILY_LEN
				));
			}

			if family
				.chars()
				.any(|ch| ch.is_control() || matches!(ch, '"' | '\\' | ';' | '{' | '}' | '<' | '>'))
			{
				return Err(format!(
					"family `{family}` may not contain quotes, backslashes, `;`, braces, or angle \
					 brackets"
				));
			}
		}

		if self.faces.is_empty() {
			return Err("declare at least one face, such as `faces = [{ file = \
			            \"fonts/Body.ttf\" }]`"
				.to_owned());
		}

		for (index, face) in self.faces.iter().enumerate() {
			face.validate()
				.map_err(|reason| format!("faces[{index}]: {reason}"))?;
		}

		Ok(())
	}
}

/// One file of a [`FontConfig`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FontFaceConfig {
	/// The file's path inside the app's `assets` folder, written as
	/// `asset://` paths are: `fonts/Body.ttf` for `assets/fonts/Body.ttf`.
	/// TrueType (`.ttf`) or OpenType (`.otf`).
	pub file: String,
	/// The weight the file draws, from 1 to 1000, or `[min, max]` for a
	/// variable font's `wght` axis. Defaults to 400.
	#[serde(default, skip_serializing_if = "is_default_value")]
	pub weight: FontWeightConfig,
	/// Whether the file is upright (`normal`, the default) or `italic`.
	#[serde(default, skip_serializing_if = "is_default_value")]
	pub style: FontStyleConfig,
}

impl FontFaceConfig {
	/// The file's format, from its extension: `truetype` or `opentype`.
	#[must_use]
	pub fn format(&self) -> Option<&'static str> {
		let (_, extension) = self.file.rsplit_once('.')?;

		if extension.eq_ignore_ascii_case("ttf") {
			Some("truetype")
		} else if extension.eq_ignore_ascii_case("otf") {
			Some("opentype")
		} else {
			None
		}
	}

	fn validate(&self) -> Result<(), String> {
		let file = self.file.as_str();
		let unsafe_segment = file
			.split('/')
			.any(|segment| segment.is_empty() || segment == "." || segment == "..");

		if file.is_empty()
			|| file.starts_with('/')
			|| file.contains(['\\', '\0', '"', '\''])
			|| file.chars().any(char::is_control)
			|| unsafe_segment
		{
			return Err(format!(
				"file `{file}` must be a relative path inside the assets folder, such as \
				 `fonts/Body.ttf`"
			));
		}

		if self.format().is_none() {
			return Err(format!(
				"file `{file}` must be TrueType (.ttf) or OpenType (.otf); WOFF and WOFF2 load \
				 only in browsers"
			));
		}

		let [min, max] = self.weight.range();

		if !(1..=1000).contains(&min) || !(1..=1000).contains(&max) || min > max {
			return Err(format!(
				"weight must be from 1 to 1000, or a range [min, max] with min no greater than \
				 max; found {}",
				self.weight
			));
		}

		Ok(())
	}
}

/// The weight a [`FontFaceConfig`] draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged)]
pub enum FontWeightConfig {
	/// A static face's one weight.
	Fixed(u16),
	/// A variable face's `wght` axis, `[min, max]`.
	Range([u16; 2]),
}

impl FontWeightConfig {
	/// The weights drawn, as `[min, max]`; equal for a static face.
	#[must_use]
	pub const fn range(self) -> [u16; 2] {
		match self {
			Self::Fixed(weight) => [weight, weight],
			Self::Range(range) => range,
		}
	}
}

impl Default for FontWeightConfig {
	fn default() -> Self {
		Self::Fixed(400)
	}
}

impl fmt::Display for FontWeightConfig {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::Fixed(weight) => write!(formatter, "{weight}"),
			Self::Range([min, max]) => write!(formatter, "[{min}, {max}]"),
		}
	}
}

/// Whether a [`FontFaceConfig`] is upright or italic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum FontStyleConfig {
	/// Upright.
	#[default]
	Normal,
	/// Italic.
	Italic,
}

/// Whether `value` is its type's default: a predicate for serde's
/// `skip_serializing_if`, which passes the field by reference.
fn is_default_value<T: Default + PartialEq>(value: &T) -> bool {
	*value == T::default()
}

fn validate_theme_color_name(name: &str) -> Result<(), String> {
	let name = name.trim().trim_start_matches('-');

	if name.is_empty() {
		return Err("name a custom property such as `brand` or `--brand`".to_owned());
	}

	if name
		.chars()
		.any(|ch| !(ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_')))
	{
		return Err(format!("unsupported custom property name `{name}`"));
	}
	Ok(())
}

fn validate_theme_color_value(value: &str) -> Result<(), String> {
	let value = value.trim();

	match value {
		"transparent" | "black" | "white" => Ok(()),

		value if value.starts_with('#') => {
			let digits = &value[1..];
			let hex = matches!(digits.len(), 3 | 4 | 6 | 8)
				&& digits.chars().all(|ch| ch.is_ascii_hexdigit());
			if hex {
				Ok(())
			} else {
				Err(format!(
					"unsupported color `{value}`; use hex, rgb()/rgba(), black, white, or \
					 transparent"
				))
			}
		}

		value if is_rgb_color_function(value) => validate_rgb_color(value),

		value => Err(format!(
			"unsupported color `{value}`; use hex, rgb()/rgba(), black, white, or transparent"
		)),
	}
}

fn is_rgb_color_function(value: &str) -> bool {
	let bytes = value.as_bytes();
	(bytes.len() >= 5 && bytes[..4].eq_ignore_ascii_case(b"rgb("))
		|| (bytes.len() >= 6 && bytes[..5].eq_ignore_ascii_case(b"rgba("))
}

fn validate_rgb_color(value: &str) -> Result<(), String> {
	let inner = if value.len() >= 5 && value.as_bytes()[..4].eq_ignore_ascii_case(b"rgb(") {
		value[4..].strip_suffix(')')
	} else if value.len() >= 6 && value.as_bytes()[..5].eq_ignore_ascii_case(b"rgba(") {
		value[5..].strip_suffix(')')
	} else {
		None
	}
	.ok_or_else(|| format!("invalid rgb/rgba color `{value}`"))?
	.trim();

	let (channels, alpha) = if inner.contains(',') {
		if inner.contains('/') {
			return Err(format!(
				"invalid rgb/rgba color `{value}`: do not mix `,` and `/`"
			));
		}

		let parts: Vec<&str> = inner.split(',').map(str::trim).collect();

		match parts.as_slice() {
			[r, g, b] => ([*r, *g, *b], None),
			[r, g, b, a] => ([*r, *g, *b], Some(*a)),
			_ => {
				return Err(format!(
					"invalid rgb/rgba color `{value}`: expected 3 or 4 components"
				));
			}
		}
	} else if let Some((rgb_part, alpha_part)) = inner.split_once('/') {
		if alpha_part.contains('/') {
			return Err(format!("invalid rgb/rgba color `{value}`: extra `/`"));
		}

		let parts: Vec<&str> = rgb_part.split_whitespace().collect();
		let alpha_part = alpha_part.trim();

		if alpha_part.is_empty() {
			return Err(format!("invalid rgb/rgba color `{value}`: missing alpha"));
		}

		match parts.as_slice() {
			[r, g, b] => ([*r, *g, *b], Some(alpha_part)),
			_ => {
				return Err(format!(
					"invalid rgb/rgba color `{value}`: expected 3 channels before `/`"
				));
			}
		}
	} else {
		let parts: Vec<&str> = inner.split_whitespace().collect();

		match parts.as_slice() {
			[r, g, b] => ([*r, *g, *b], None),
			_ => {
				return Err(format!(
					"invalid rgb/rgba color `{value}`: expected 3 channels or comma-separated values"
				));
			}
		}
	};

	for channel in channels {
		if let Some(percent) = channel.strip_suffix('%') {
			let n: f32 = percent
				.parse()
				.map_err(|_| format!("invalid channel `{channel}` in `{value}`"))?;

			if !n.is_finite() || !(0.0..=100.0).contains(&n) {
				return Err(format!(
					"channel `{channel}` in `{value}` must be between 0% and 100%"
				));
			}
		} else {
			let n: f32 = channel
				.parse()
				.map_err(|_| format!("invalid channel `{channel}` in `{value}`"))?;

			if !n.is_finite() || !(0.0..=255.0).contains(&n) {
				return Err(format!(
					"channel `{channel}` in `{value}` must be between 0 and 255"
				));
			}
		}
	}

	if let Some(alpha) = alpha {
		if let Some(percent) = alpha.strip_suffix('%') {
			let n: f32 = percent
				.parse()
				.map_err(|_| format!("invalid alpha `{alpha}` in `{value}`"))?;

			if !n.is_finite() || !(0.0..=100.0).contains(&n) {
				return Err(format!(
					"alpha `{alpha}` in `{value}` must be between 0% and 100%"
				));
			}
		} else {
			let n: f32 = alpha
				.parse()
				.map_err(|_| format!("invalid alpha `{alpha}` in `{value}`"))?;

			if !n.is_finite() || !(0.0..=1.0).contains(&n) {
				return Err(format!(
					"alpha `{alpha}` in `{value}` must be between 0 and 1"
				));
			}
		}
	}

	Ok(())
}

fn validate_theme_length_value(value: &str) -> Result<(), String> {
	let value = value.trim();
	let Some((number, unit)) = ["rem", "px", "%", "vw", "vh"]
		.into_iter()
		.find_map(|unit| value.strip_suffix(unit).map(|number| (number, unit)))
	else {
		return Err(format!(
			"unsupported length `{value}`; use px, rem, %, vw, or vh"
		));
	};
	let number: f32 = number
		.trim()
		.parse()
		.map_err(|_| format!("invalid number in length `{value}`"))?;

	if !number.is_finite() || number.abs() > 1_000_000.0 {
		return Err(format!(
			"length `{value}` must be finite with magnitude at most 1000000"
		));
	}

	let _ = unit;

	Ok(())
}

/// The application identity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct AppConfig {
	/// Named target selected when no `--app-target` is supplied.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub default_target: Option<String>,
	/// The package name; defaults to the directory name.
	pub name: String,
	/// The human-readable name shown under the app icon and in window titles.
	/// Defaults to `app.name` when omitted.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub display_name: Option<String>,
	/// The semantic version of the app.
	pub version: semver::Version,
	/// The platform `leptoskit build` targets by default. `leptoskit dev` runs
	/// every enabled platform this machine can run.
	pub default_platform: Platform,
	/// Enabled application destinations. Each build selects one platform;
	/// `leptoskit dev` runs all of them that this machine can run.
	pub platforms: Vec<Platform>,
	/// How the web build renders: in the browser only, on the server with
	/// full hydration, or on the server with interactive islands.
	pub render: RenderMode,
	/// The app's icon: one square PNG or SVG, 1024×1024 or larger, relative
	/// to this file. Every platform's icon sizes are made from it: the iOS
	/// app icon, Android's launcher icons, the macOS `.icns`, and the
	/// extension's 16 to 128 pixel icons. Prefer `[app.icons]` when you need
	/// per-platform images, notification icons, or extension metadata.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub icon: Option<PathBuf>,
	/// Flutter-shaped icon declaration. When set, its `image` (or a
	/// platform override) is used instead of [`Self::icon`] for that
	/// platform. See [`IconsConfig`].
	#[serde(skip_serializing_if = "Option::is_none")]
	pub icons: Option<IconsConfig>,
	/// What iOS, Android, and the web show while the app starts: a background
	/// colour and, centered on it, an image. Also accepted as `[app.splash]`.
	#[serde(alias = "splash", skip_serializing_if = "Option::is_none")]
	pub launch_screen: Option<LaunchScreen>,
}

impl Default for AppConfig {
	fn default() -> Self {
		Self {
			default_target: None,
			name: String::new(),
			display_name: None,
			version: semver::Version::new(0, 1, 0),
			default_platform: Platform::Web,
			platforms: Platform::APPLICATION.to_vec(),
			render: RenderMode::Csr,
			icon: None,
			icons: None,
			launch_screen: None,
		}
	}
}

impl AppConfig {
	/// The icon image path for `platform`: `[app.icons]` override, then
	/// `[app.icons].image`, then `app.icon`.
	#[must_use]
	pub fn icon_image(&self, platform: IconPlatform) -> Option<PathBuf> {
		if let Some(icons) = &self.icons {
			if !icons.enabled(platform) {
				return None;
			}

			if let Some(path) = icons.image_for(platform) {
				return Some(path.clone());
			}
		}

		self.icon.clone()
	}
}

/// The screen iOS, Android, and the web show from the moment the app is
/// opened until its first screen is drawn: the iOS `UILaunchScreen`,
/// Android's splash screen (Android 12 and later) or starting window
/// (before), and an HTML overlay on the web. Also configured as
/// `[app.splash]`.
///
/// ```toml
/// [app.launch_screen]
/// background = "#0b0c10"
/// image = "assets/branding/mark.svg"
///
/// [app.launch_screen.animated]
/// rive = "assets/splash.riv"
/// until = "manual"
///
/// [app.launch_screen.extensions.my_tool]
/// campaign = "winter"
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[allow(
	clippy::struct_excessive_bools,
	reason = "platform enable flags mirror Flutter's splash toggles"
)]
pub struct LaunchScreen {
	/// The background colour, as `#rrggbb` or `#rgb`. Required unless
	/// `background_image` is set.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub background: Option<String>,
	/// The background colour while the system is dark, as `#rrggbb` or
	/// `#rgb`; `background` when left out.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub background_dark: Option<String>,
	/// Full-bleed background image instead of `background` (mutually
	/// exclusive).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub background_image: Option<PathBuf>,
	/// One square PNG or SVG, 1024×1024 or larger, relative to this file,
	/// drawn in the middle of the screen. Android 12 and later show it inside
	/// a circle, so keep what matters in the middle two thirds. A GIF is kept
	/// as a GIF on the web splash.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub image: Option<PathBuf>,
	/// Dark-mode centre image.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub image_dark: Option<PathBuf>,
	/// The image's width and height: in points on iOS, and in dp on Android
	/// before 12. Android 12 and later size it themselves.
	#[serde(default = "LaunchScreen::default_image_size")]
	pub image_size: u32,
	/// Branding image shown near the bottom of the splash (Flutter-style).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub branding: Option<PathBuf>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub branding_dark: Option<PathBuf>,
	/// Hide the status bar on Android while the splash shows.
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub fullscreen: bool,
	/// Generate the Android splash. Default true.
	#[serde(default = "default_true")]
	pub android: bool,
	/// Generate the iOS splash. Default true.
	#[serde(default = "default_true")]
	pub ios: bool,
	/// Generate the web splash. Default true.
	#[serde(default = "default_true")]
	pub web: bool,
	/// Android 12+ splash overrides (colour, icon, icon background).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub android_12: Option<Android12Splash>,
	/// Animated overlay after the native splash ends.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub animated: Option<AnimatedSplash>,
	/// Named free-form tables for asset tooling extensions.
	#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
	#[cfg_attr(
		feature = "schema",
		schemars(with = "serde_json::Map<String, serde_json::Value>")
	)]
	pub extensions: AssetExtensions,
}

/// Android 12 and later splash attributes.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct Android12Splash {
	#[serde(skip_serializing_if = "Option::is_none")]
	pub background: Option<String>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub image: Option<PathBuf>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub icon_background: Option<String>,
}

/// Cross-platform motion after the OS launch screen ends.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct AnimatedSplash {
	/// A Rive `.riv` asset path relative to the project (preferred).
	#[serde(skip_serializing_if = "Option::is_none")]
	pub rive: Option<PathBuf>,
	/// A GIF used on the web splash and as a fallback image source.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub gif: Option<PathBuf>,
	/// When to dismiss the animated overlay.
	#[serde(default, skip_serializing_if = "splash_until_is_first_frame")]
	pub until: SplashUntil,
}

/// When the animated splash overlay is removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SplashUntil {
	/// Remove when the first frame of the app is drawn (default).
	#[default]
	FirstFrame,
	/// Keep until `leptoskit::splash::dismiss()` runs.
	Manual,
}

#[allow(
	clippy::trivially_copy_pass_by_ref,
	reason = "serde skip_serializing_if passes a reference"
)]
const fn splash_until_is_first_frame(until: &SplashUntil) -> bool {
	matches!(until, SplashUntil::FirstFrame)
}

const fn default_true() -> bool {
	true
}

impl Default for LaunchScreen {
	fn default() -> Self {
		Self {
			background: None,
			background_dark: None,
			background_image: None,
			image: None,
			image_dark: None,
			image_size: Self::DEFAULT_IMAGE_SIZE,
			branding: None,
			branding_dark: None,
			fullscreen: false,
			android: true,
			ios: true,
			web: true,
			android_12: None,
			animated: None,
			extensions: BTreeMap::new(),
		}
	}
}

impl LaunchScreen {
	/// The image's side when `image_size` is left out.
	pub const DEFAULT_IMAGE_SIZE: u32 = 160;

	const fn default_image_size() -> u32 {
		Self::DEFAULT_IMAGE_SIZE
	}

	/// The opaque background colour used when no `background_image` is set.
	#[must_use]
	pub fn background_colour(&self) -> Option<&str> {
		self.background.as_deref()
	}

	/// A human-readable problem with the launch screen, if any.
	#[must_use]
	pub fn problem(&self) -> Option<String> {
		match (&self.background, &self.background_image) {
			(None, None) => {
				return Some(
					"set background to an opaque hex colour, or background_image to a picture"
						.into(),
				);
			}
			(Some(_), Some(_)) => {
				return Some("background and background_image can't both be set".into());
			}
			_ => {}
		}

		for (key, colour) in [
			("background", self.background.as_ref()),
			("background_dark", self.background_dark.as_ref()),
		] {
			if let Some(colour) = colour
				&& launch_colour(colour).is_none()
			{
				return Some(format!(
					"{key} `{colour}` must be an opaque hex colour such as \"#0b0c10\" or \"#fff\""
				));
			}
		}

		if let Some(android_12) = &self.android_12 {
			for (key, colour) in [
				("android_12.background", android_12.background.as_ref()),
				(
					"android_12.icon_background",
					android_12.icon_background.as_ref(),
				),
			] {
				if let Some(colour) = colour
					&& launch_colour(colour).is_none()
				{
					return Some(format!(
						"{key} `{colour}` must be an opaque hex colour such as \"#0b0c10\""
					));
				}
			}
		}

		if !(16..=512).contains(&self.image_size) {
			return Some(format!(
				"image_size {} must be between 16 and 512",
				self.image_size
			));
		}

		if let Some(animated) = &self.animated
			&& animated.rive.is_none()
			&& animated.gif.is_none()
		{
			return Some("animated needs rive or gif".into());
		}

		None
	}
}

/// The red, green, and blue of an opaque `#rrggbb` or `#rgb` colour.
#[must_use]
pub fn launch_colour(colour: &str) -> Option<[u8; 3]> {
	let digits = colour.trim().strip_prefix('#')?;

	if !digits.chars().all(|digit| digit.is_ascii_hexdigit()) {
		return None;
	}

	let channel = |text: &str| u8::from_str_radix(text, 16).ok();

	match digits.len() {
		6 => Some([
			channel(&digits[0..2])?,
			channel(&digits[2..4])?,
			channel(&digits[4..6])?,
		]),
		3 => {
			let mut rgb = [0; 3];

			for (index, digit) in digits.chars().enumerate() {
				rgb[index] = channel(&format!("{digit}{digit}"))?;
			}

			Some(rgb)
		}
		_ => None,
	}
}

/// How a web build renders its interface.
///
/// The mode decides which cargo features each side of the build gets, which
/// follows the leptos convention: the server package is built with its `ssr`
/// feature and the wasm client with its `hydrate` feature.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum RenderMode {
	/// Client-side rendering: the server only serves files, and the wasm
	/// client renders the whole page. Neither side gets a mode feature. The
	/// default, so a project opts into server rendering explicitly.
	#[default]
	Csr,
	/// Server-side rendering with full hydration: the server renders every
	/// page, and the client hydrates all of it.
	Ssr,
	/// Server-side rendering with islands: the server renders every page,
	/// and the client hydrates only the `#[island]` components. Both sides
	/// also get `leptos/islands`, so the wasm bundle carries nothing but the
	/// islands.
	Islands,
}

impl RenderMode {
	/// Whether this mode renders HTML on the server, which makes the server
	/// binary the thing that serves the app.
	#[must_use]
	pub fn renders_on_server(self) -> bool {
		matches!(self, Self::Ssr | Self::Islands)
	}
}

impl fmt::Display for RenderMode {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::Csr => f.write_str("csr"),
			Self::Ssr => f.write_str("ssr"),
			Self::Islands => f.write_str("islands"),
		}
	}
}

/// The platforms leptoskit builds for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum Platform {
	/// The browser build: wasm + SSR server.
	#[default]
	Web,
	/// An iOS application.
	Ios,
	/// An Android application.
	Android,
	/// A macOS application.
	Macos,
	/// A Windows application.
	Windows,
	/// A Linux application.
	Linux,
	/// A HarmonyOS application.
	Harmonyos,
	/// An Android Wear OS watch application (experimental).
	Wearos,
	/// An Apple watchOS application (experimental).
	Watchos,
	/// A Meta Quest (Horizon OS) application: the Android app, packaged for
	/// the headset and configured in `[native.quest]`.
	Quest,
	/// A terminal application: the shared tree in an interactive cell grid.
	Tui,
	/// A browser extension for Chromium, Firefox, and Safari, built from the
	/// web client and configured in `[extension]`.
	Extension,
	/// Native apps: wasm UI bundle on platform shells.
	Native,
	/// The server binary only.
	Server,
}

impl Platform {
	/// Destinations generated by default, in their stable display order.
	pub const APPLICATION: [Self; 6] = [
		Self::Web,
		Self::Ios,
		Self::Android,
		Self::Macos,
		Self::Windows,
		Self::Linux,
	];

	/// The Cargo feature selecting this destination in a portable app crate.
	#[must_use]
	pub fn feature(self) -> Option<&'static str> {
		match self {
			Self::Web => Some("web"),
			Self::Ios => Some("ios"),
			// Horizon OS is Android: the app's Android code runs there as is.
			Self::Android | Self::Quest => Some("android"),
			Self::Macos => Some("macos"),
			Self::Windows => Some("windows"),
			Self::Linux => Some("linux"),
			Self::Harmonyos => Some("harmonyos"),
			Self::Wearos => Some("wearos"),
			Self::Watchos => Some("watchos"),
			Self::Tui => Some("tui"),
			Self::Extension => Some("extension"),
			Self::Native | Self::Server => None,
		}
	}

	/// Whether this is a concrete native application destination.
	#[must_use]
	pub fn is_native(self) -> bool {
		matches!(
			self,
			Self::Ios
				| Self::Android
				| Self::Macos
				| Self::Windows
				| Self::Linux
				| Self::Harmonyos
				| Self::Wearos
				| Self::Watchos
				| Self::Quest
				| Self::Tui
		)
	}
}

impl fmt::Display for Platform {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::Web => f.write_str("web"),
			Self::Ios => f.write_str("ios"),
			Self::Android => f.write_str("android"),
			Self::Macos => f.write_str("macos"),
			Self::Windows => f.write_str("windows"),
			Self::Linux => f.write_str("linux"),
			Self::Harmonyos => f.write_str("harmonyos"),
			Self::Wearos => f.write_str("wearos"),
			Self::Watchos => f.write_str("watchos"),
			Self::Quest => f.write_str("quest"),
			Self::Tui => f.write_str("tui"),
			Self::Extension => f.write_str("extension"),
			Self::Native => f.write_str("native"),
			Self::Server => f.write_str("server"),
		}
	}
}

impl std::str::FromStr for Platform {
	type Err = ConfigError;

	fn from_str(value: &str) -> Result<Self, Self::Err> {
		match value {
			"web" => Ok(Self::Web),
			"ios" => Ok(Self::Ios),
			"android" => Ok(Self::Android),
			"macos" => Ok(Self::Macos),
			"windows" => Ok(Self::Windows),
			"linux" => Ok(Self::Linux),
			"harmonyos" => Ok(Self::Harmonyos),
			"wearos" => Ok(Self::Wearos),
			"watchos" => Ok(Self::Watchos),
			"quest" => Ok(Self::Quest),
			"tui" => Ok(Self::Tui),
			"extension" => Ok(Self::Extension),
			"native" => Ok(Self::Native),
			"server" => Ok(Self::Server),
			other => Err(ConfigError::UnknownPlatform(other.to_owned())),
		}
	}
}

/// How `leptoskit format` lays out the markup inside `view!` macros.
///
/// Width and indentation are not set here: they come from the project's
/// `rustfmt.toml`, so markup and the Rust around it always agree.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct FormatConfig {
	/// The macros whose markup is formatted, matched against the path written
	/// at the call site: `view` matches `view! {}` but not `leptos::view! {}`.
	pub macros: Vec<String>,
	/// Whether braces around attribute values are kept or removed.
	pub attribute_braces: AttributeBraces,
	/// How elements without children are closed.
	pub closing_tags: ClosingTags,
	/// The rustfmt toolchain that formats the Rust around and inside markup:
	/// `stable` by default, or any installed rustup toolchain name.
	pub rustfmt_toolchain: String,
}

impl Default for FormatConfig {
	fn default() -> Self {
		Self {
			macros: [
				"view",
				"leptos::view",
				"leptos::prelude::view",
				"leptoskit::view",
				"leptoskit::prelude::view",
				"leptoskit_macros::view",
			]
			.map(String::from)
			.to_vec(),
			attribute_braces: AttributeBraces::default(),
			closing_tags: ClosingTags::default(),
			rustfmt_toolchain: "stable".to_owned(),
		}
	}
}

impl FormatConfig {
	/// Whether every setting holds its default.
	#[must_use]
	pub fn is_default(&self) -> bool {
		*self == Self::default()
	}

	/// Reads the `[format]` table of a `leptoskit.toml`, ignoring the other
	/// tables so formatting works while the rest of the file is being edited.
	///
	/// # Errors
	///
	/// Returns an error when the file cannot be read, is not valid TOML, or
	/// its `[format]` table holds an unknown key or value.
	pub fn load_from_file(path: &Path) -> Result<Self, ConfigError> {
		#[derive(Deserialize)]
		struct Document {
			#[serde(default)]
			format: FormatConfig,
		}

		let raw = std::fs::read_to_string(path).map_err(|source| ConfigError::Read {
			path: path.to_owned(),
			source,
		})?;
		toml::from_str::<Document>(&raw)
			.map(|document| document.format)
			.map_err(|source| ConfigError::Parse {
				path: path.to_owned(),
				source,
			})
	}
}

/// Whether the formatter keeps the braces around attribute values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum AttributeBraces {
	/// Remove braces the parser does not need: `class={name}` becomes
	/// `class=name`, while `value={a > b}` keeps them.
	#[default]
	WhenRequired,
	/// Brace every value: `class=name` becomes `class={name}`.
	Always,
	/// Brace every value except literals: `id="a"` stays unbraced.
	AlwaysUnlessLiteral,
	/// Keep each value as written.
	Preserve,
}

/// How the formatter closes elements that have no children.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ClosingTags {
	/// `<div></div>` becomes `<div />`. Void elements such as `<br />` are
	/// always self-closing.
	#[default]
	SelfClosing,
	/// `<div />` becomes `<div></div>`, except for void elements.
	Explicit,
	/// Keep each element as written.
	Preserve,
}

/// What `leptoskit lint` checks, from the `[lint]` table.
///
/// ```toml
/// [lint]
/// markup = "builder"
/// exclude = ["tests/fixtures/**"]
///
/// [lint.rules]
/// component_attribute = "deny"
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct LintConfig {
	/// How the project writes component trees.
	pub markup: MarkupStyle,
	/// Whether `leptoskit lint` runs `cargo clippy` beside its own rules.
	pub clippy: bool,
	/// Paths the leptoskit rules skip, as globs relative to the directory of
	/// this `leptoskit.toml`, such as `tests/fixtures/**`.
	pub exclude: Vec<String>,
	/// Optional anti-obfuscation preset (`standard` warns, `strict` denies).
	#[serde(skip_serializing_if = "Option::is_none")]
	pub auditability: Option<AuditabilityProfile>,
	/// The level each rule reports at.
	pub rules: LintRules,
}

impl Default for LintConfig {
	fn default() -> Self {
		Self {
			markup: MarkupStyle::default(),
			clippy: true,
			exclude: Vec::new(),
			auditability: None,
			rules: LintRules::default(),
		}
	}
}

impl LintConfig {
	/// Whether every setting holds its default.
	#[must_use]
	pub fn is_default(&self) -> bool {
		*self == Self::default()
	}

	/// Effective [`LintRules`] after applying the optional `auditability` preset.
	#[must_use]
	pub fn effective_rules(&self) -> LintRules {
		let mut rules = self.rules.clone();

		if let Some(profile) = self.auditability {
			let floor = match profile {
				AuditabilityProfile::Standard => LintLevel::Warn,
				AuditabilityProfile::Strict => LintLevel::Deny,
			};

			rules.apply_auditability_floor(floor);
		}

		rules
	}

	/// Reads lint settings for `LEPTOSKIT_APP_TARGET` or `app.default_target`,
	/// using its frontend's table when supplied. Unrelated application
	/// settings are ignored so linting works while they are being edited.
	///
	/// # Errors
	///
	/// Returns an error when the file cannot be read, is not valid TOML, or
	/// its `[lint]` table holds an unknown key or value.
	pub fn load_from_file(path: &Path) -> Result<Self, ConfigError> {
		let raw = std::fs::read_to_string(path).map_err(|source| ConfigError::Read {
			path: path.to_owned(),
			source,
		})?;
		let target = std::env::var("LEPTOSKIT_APP_TARGET").ok();
		application::lint_config(&raw, path, target.as_deref())
	}
}

/// How a project writes its component trees.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum MarkupStyle {
	/// Legacy markup in `view!` (kept for backwards-compatible config parsing).
	View,
	/// Builder calls: `Text("Hi").class("p-4")`.
	#[default]
	Builder,
	/// Either, mixed freely.
	Any,
}

/// The level of each leptoskit lint rule.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct LintRules {
	/// A capitalized function that returns a view is a component, so it
	/// carries `#[component]`.
	pub component_attribute: LintLevel,
	/// Component trees are written the way `markup` says.
	pub markup_style: LintLevel,
	/// A `View` with no classes, props, or handlers does not wrap a single
	/// child.
	pub redundant_view: LintLevel,
	/// Space between siblings comes from `gap-*` or `Spacer()`, not an empty
	/// sized `View`.
	pub spacer_view: LintLevel,
	/// Builder trees set their properties before their children.
	pub children_last: LintLevel,
	/// Every `Image` has an accessible name or is marked decorative.
	pub image_label: LintLevel,
	/// Colors come from the theme rather than hand-written values. Off by
	/// default.
	pub color_literal: LintLevel,
	/// Disallow dynamic JavaScript evaluation (`eval`, `js_sys::Function`).
	pub no_dynamic_eval: LintLevel,
	/// Disallow opaque inline JavaScript or raw `<script>` injection.
	pub no_opaque_inline_js: LintLevel,
	/// Disallow external `<script>` / `<link>` assets lacking integrity pins.
	pub no_unpinned_external_assets: LintLevel,
	/// Disallow reading undeclared environment variables as secrets.
	pub no_raw_env_secret: LintLevel,
	/// Disallow branching HTML/JS responses on User-Agent or verifier headers.
	pub no_response_cloaking: LintLevel,
	/// Disallow `build.rs` invoking shells, network tools, or opaque codegen.
	pub no_opaque_build_script: LintLevel,
	/// Disallow raw magic-string slot keys passed to CMS components (`cms::Slot`,
	/// `cms::ImageSlot`, `cms::Region`, `cms::Zone`); prefer `#[derive(cms::Slots)]`
	/// enums implementing `CmsSlotKey`.
	pub cms_no_raw_key: LintLevel,
	/// Flag `#[derive(cms::Slots)]` enum variants that are never referenced in
	/// the project.
	pub cms_unused_slot: LintLevel,
	/// Flag references to `#[derive(cms::Slots)]` variants marked deprecated.
	pub cms_deprecated_slot: LintLevel,
	/// Require `.fallback(...)` or `.empty_if_unpublished()` on CMS slot,
	/// image, region, and document components unless the slot variant defines a
	/// default fallback.
	pub cms_missing_fallback: LintLevel,
}

impl Default for LintRules {
	fn default() -> Self {
		Self {
			component_attribute: LintLevel::Warn,
			markup_style: LintLevel::Warn,
			redundant_view: LintLevel::Warn,
			spacer_view: LintLevel::Warn,
			children_last: LintLevel::Warn,
			image_label: LintLevel::Warn,
			color_literal: LintLevel::Allow,
			no_dynamic_eval: LintLevel::Allow,
			no_opaque_inline_js: LintLevel::Allow,
			no_unpinned_external_assets: LintLevel::Allow,
			no_raw_env_secret: LintLevel::Allow,
			no_response_cloaking: LintLevel::Allow,
			no_opaque_build_script: LintLevel::Allow,
			cms_no_raw_key: LintLevel::Warn,
			cms_unused_slot: LintLevel::Warn,
			cms_deprecated_slot: LintLevel::Warn,
			cms_missing_fallback: LintLevel::Warn,
		}
	}
}

impl LintRules {
	/// Raises every auditability rule to at least `floor`.
	pub fn apply_auditability_floor(&mut self, floor: LintLevel) {
		for rule in [
			&mut self.no_dynamic_eval,
			&mut self.no_opaque_inline_js,
			&mut self.no_unpinned_external_assets,
			&mut self.no_raw_env_secret,
			&mut self.no_response_cloaking,
			&mut self.no_opaque_build_script,
		] {
			if *rule < floor {
				*rule = floor;
			}
		}
	}
}

/// How a lint rule reports what it finds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum LintLevel {
	/// Not checked.
	Allow,
	/// Reported without failing the run, unless warnings are denied.
	Warn,
	/// Reported, and fails the run.
	Deny,
}

/// Server settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct ServeConfig {
	/// Environment variable through which graph releases supply a complete
	/// loopback socket address. The backend must actually consume it.
	#[serde(rename = "address-env", skip_serializing_if = "Option::is_none")]
	pub address_env: Option<String>,
	/// The bind address.
	pub address: String,
	/// The bind port.
	pub port: u16,
	/// The backend implements `/healthz` and `/readyz` using the readiness
	/// lifecycle. Deployment generation trusts this declaration; it does
	/// not inspect Rust source or prove the running server is healthy.
	pub probes: bool,
}

impl Default for ServeConfig {
	fn default() -> Self {
		Self {
			address_env: None,
			address: "127.0.0.1".to_owned(),
			port: 3000,
			probes: false,
		}
	}
}

/// Build pipeline settings.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct BuildConfig {
	/// Backend Cargo package, independent of application identity.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub server_package: Option<String>,
	/// Frontend inputs, relative to the application root.
	#[serde(skip_serializing_if = "application::FrontendInputs::is_default")]
	pub inputs: application::FrontendInputs,
	/// Whether `app.name` supplies the backend binary, independently of
	/// browser rendering. Unset detects a binary in that Cargo package;
	/// false selects a static client even if the package has other binaries.
	pub backend: Option<bool>,
	/// The wasm client crate's package name. When unset, leptoskit detects
	/// the workspace member producing a `cdylib` target.
	pub client_package: Option<String>,
	/// Cargo features activated for app builds.
	pub features: Vec<String>,
	/// Extra rustc flags for the wasm client build. They merge with any
	/// `target.wasm32-unknown-unknown.rustflags` in `.cargo/config.toml`. When
	/// set, cargo ignores a `[build] rustflags` table for the wasm build, and
	/// it ignores all of them when the `RUSTFLAGS` environment variable is set.
	pub rustflags: Vec<String>,
}

/// What a release build ships to the browser: how hard the client is
/// optimized, how its files are compressed, and how much it may weigh.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
#[expect(
	clippy::struct_excessive_bools,
	reason = "each is a switch of its own in leptoskit.toml"
)]
pub struct BundleConfig {
	/// How hard release builds optimize the wasm client for size. A native
	/// app's guest compiles for speed whatever this says, because the
	/// interpreter that runs it executes size-optimized code far slower.
	pub optimize: Optimize,
	/// The cargo profile release builds compile the wasm client with, in
	/// place of the one [`optimize`](Self::optimize) picks: the escape hatch
	/// for full control from your `Cargo.toml`.
	pub cargo_profile: Option<String>,
	/// Whether the client is split with wasm-split: every `#[lazy]` function,
	/// lazy route, and `#[island(lazy)]` moves into its own wasm chunk that
	/// loads the first time it is needed, instead of with the page. Enabled
	/// by default; clients without lazy code skip the splitting phase.
	pub split: bool,
	/// Whether release builds run `wasm-opt -Oz` over the wasm bundle.
	/// Release builds fail with an install hint when this is on and
	/// `wasm-opt` is not on the `PATH`.
	pub wasm_opt: bool,
	/// Whether release builds write brotli (`.br`) and gzip (`.gz`) copies
	/// next to every compressible file in the output, for servers to send
	/// as-is.
	pub precompress: bool,
	/// Whether release builds write the names of the client's functions to
	/// `dist/function-names`, which crash reports use to say where a crash
	/// was. Browsers are never sent it: it's beside `pkg/` and `assets/`, and
	/// `leptoskit_axum` refuses it. The client grows by about 30 bytes, for
	/// its build's id. Needs `wasm_opt`, and a server to send the file.
	pub function_names: bool,
	/// The most the initial load may weigh, in KiB, brotli-compressed: every
	/// script and wasm module the page fetches before any lazy chunk. Release
	/// builds over it fail.
	pub budget_kib: Option<u32>,
}

impl Default for BundleConfig {
	fn default() -> Self {
		Self {
			optimize: Optimize::Fast,
			cargo_profile: None,
			split: true,
			wasm_opt: true,
			precompress: true,
			function_names: false,
			budget_kib: None,
		}
	}
}

/// How hard a release build optimizes the wasm client for size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum Optimize {
	/// Your `release` profile, then `wasm-opt -Oz`: small, and quick to
	/// rebuild.
	#[default]
	Fast,
	/// Also fat LTO, one codegen unit, `opt-level = "z"`, and
	/// `panic = "abort"`, so the optimizer sees and prunes the whole program.
	/// On leptoskit's benchmark app: 14% less wasm, brotli-compressed, for
	/// release rebuilds about three times slower.
	Smallest,
}

impl fmt::Display for Optimize {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::Fast => f.write_str("fast"),
			Self::Smallest => f.write_str("smallest"),
		}
	}
}

impl std::str::FromStr for Optimize {
	type Err = ConfigError;

	fn from_str(value: &str) -> Result<Self, Self::Err> {
		match value {
			"fast" => Ok(Self::Fast),
			"smallest" => Ok(Self::Smallest),
			other => Err(ConfigError::UnknownOptimize(other.to_owned())),
		}
	}
}

/// The interface orientation declared by a native mobile host at launch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum NativeOrientation {
	/// Upright portrait.
	Portrait,
}

/// Native app settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct NativeConfig {
	/// Desktop launch behavior. Menu-bar mode creates no initial window.
	#[serde(skip_serializing_if = "application::NativeMode::is_default")]
	pub mode: application::NativeMode,
	/// The launch orientation for iOS and Android. Unset, the generated
	/// host keeps the app-owned orientation declarations and platform defaults.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub orientation: Option<NativeOrientation>,
	/// The app-owned native capability contract. Change this when a store
	/// release changes plugin grants or native behavior incompatibly.
	pub update_contract: String,
	/// Runtime plugins explicitly granted to the generated native app.
	/// Each name must match metadata on a direct Cargo dependency.
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub plugins: Vec<String>,
	/// Granted plugins this app cannot run without. A destination that cannot
	/// register one fails before packaging, whatever `missing-plugins` says.
	#[serde(rename = "required-plugins", skip_serializing_if = "Vec::is_empty")]
	pub required_plugins: Vec<String>,
	/// Granted plugins this app can run without. A destination that cannot
	/// register one leaves it out with an actionable warning. An unlisted
	/// grant keeps following `missing-plugins`, so existing projects are
	/// unchanged.
	#[serde(rename = "optional-plugins", skip_serializing_if = "Vec::is_empty")]
	pub optional_plugins: Vec<String>,
	/// Stable capability identifiers this app cannot run without, such as
	/// `host.plugin.rust.async` or `plugin.http`. An unknown or unsupported
	/// identifier fails the native build before packaging.
	#[serde(
		rename = "required-capabilities",
		skip_serializing_if = "Vec::is_empty"
	)]
	pub required_capabilities: Vec<String>,
	/// Capability identifiers the app can run without. A missing one produces
	/// a warning instead of failing the build.
	#[serde(
		rename = "optional-capabilities",
		skip_serializing_if = "Vec::is_empty"
	)]
	pub optional_capabilities: Vec<String>,
	/// Host-owned options for explicitly selected runtime plugins. These values
	/// are embedded in native registration, never read from guest requests.
	#[serde(rename = "plugin-options", skip_serializing_if = "BTreeMap::is_empty")]
	#[cfg_attr(feature = "schema", schemars(schema_with = "schema::plugin_options"))]
	pub plugin_options: BTreeMap<String, toml::Table>,
	/// What a build does when a selected plugin has no implementation the
	/// platform's host can run. `warn` (the default) leaves it out with a
	/// warning, so its calls fail with `Unavailable`; `error` stops the build.
	#[serde(
		rename = "missing-plugins",
		skip_serializing_if = "MissingPlugins::is_default"
	)]
	pub missing_plugins: MissingPlugins,
	/// Enables experimental pure-Rust native plugin backends (`objc2` on
	/// iOS/macOS and `jni` on Android) for plugins that declare an
	/// experimental Rust implementation. Off by default.
	#[serde(
		rename = "experimental-rust-plugins",
		skip_serializing_if = "std::ops::Not::not"
	)]
	pub experimental_rust_plugins: bool,
	/// The most detailed records the runtime writes to the platform's log
	/// (logcat, the unified log, standard error, or the browser console).
	/// Unset, a debug build logs `info` and above and a release build `warn`
	/// and above. Records never leave the device.
	#[serde(rename = "log-level", skip_serializing_if = "Option::is_none")]
	pub log_level: Option<LogLevel>,
	/// The reverse-domain application id used by platform shells, such as
	/// `com.example.counter`.
	///
	/// It must have at least two dot-separated segments, each an ASCII letter
	/// followed by ASCII letters or digits: the only form both iOS bundle ids
	/// (no `_`) and Android package names (no `-`) accept. When unset it
	/// defaults to [`default_package_id`] of the app name.
	#[cfg_attr(
		feature = "schema",
		schemars(regex(pattern = r"^(?:$|[A-Za-z][A-Za-z0-9]*(?:\.[A-Za-z][A-Za-z0-9]*)+)$"))
	)]
	pub package_id: String,
	/// The Apple Developer team that signs the iOS and macOS apps, such as
	/// `ABCDE12345`. With it, `leptoskit::server` publishes
	/// `/.well-known/apple-app-site-association`, which lets the apps use
	/// the site's passkeys and its sign-in return address.
	#[serde(skip_serializing_if = "Option::is_none")]
	#[cfg_attr(feature = "schema", schemars(regex(pattern = r"^[A-Z0-9]{10}$")))]
	pub apple_team_id: Option<String>,
	/// The SHA-256 fingerprints of the certificates that sign the Android
	/// app, as `keytool -list` prints them (`AB:CD:…`, 32 bytes). With them,
	/// `leptoskit::server` publishes `/.well-known/assetlinks.json`, and the
	/// app's passkeys are accepted. List the upload key and the Play app
	/// signing key when Google signs the release.
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub android_certificates: Vec<String>,
	/// Legacy native target selection. New projects use `app.platforms`.
	#[serde(skip_serializing_if = "NativeConfig::legacy_default_targets")]
	pub targets: Vec<NativeTarget>,
	/// The Meta Quest build's settings.
	#[serde(skip_serializing_if = "QuestConfig::is_default")]
	pub quest: QuestConfig,
	/// How a release iOS build is signed and exported.
	#[serde(skip_serializing_if = "IosConfig::is_default")]
	pub ios: IosConfig,
	/// What opts the macOS app into push, such as APNs enrollment.
	#[serde(skip_serializing_if = "MacosConfig::is_default")]
	pub macos: MacosConfig,
	/// What opts the Android app into push, such as FCM enrollment.
	#[serde(skip_serializing_if = "AndroidConfig::is_default")]
	pub android: AndroidConfig,
	/// How the Wear OS build (`--platform wearos`) packages the Android app
	/// for Wear OS watches (Pixel Watch, Samsung Galaxy Watch, etc.).
	#[serde(skip_serializing_if = "WearosConfig::is_default")]
	pub wearos: WearosConfig,
	/// How the watchOS build (`--platform watchos`) packages the Apple Watch
	/// host.
	#[serde(skip_serializing_if = "WatchosConfig::is_default")]
	pub watchos: WatchosConfig,
	/// How the HarmonyOS build (`--platform harmonyos`) configures device
	/// types (including Huawei Watch wearables) and permissions.
	#[serde(skip_serializing_if = "HarmonyosConfig::is_default")]
	pub harmonyos: HarmonyosConfig,
	/// Desktop window defaults (always-on-top overlays, frameless/transparent
	/// chrome, vibrancy/Mica backdrop, and close-to-tray behavior).
	#[serde(skip_serializing_if = "DesktopWindowConfig::is_default")]
	pub window: DesktopWindowConfig,
	/// Widgets people can add to their home screen, desktop, or Lock Screen
	/// on macOS, iOS, and Android. The app needs the `home-widgets` plugin.
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub widgets: Vec<widgets::WidgetConfig>,
	/// With `mode = "menu-bar"` on macOS, show the app in a panel that drops
	/// down from its menu-bar item instead of in a window.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub panel: Option<PanelConfig>,
	/// The initial viewport width for the headless layout pass.
	pub viewport_width: f32,
	/// The initial viewport height for the headless layout pass.
	pub viewport_height: f32,
}

impl Default for NativeConfig {
	fn default() -> Self {
		Self {
			mode: application::NativeMode::default(),
			orientation: None,
			update_contract: "mobile-v1".into(),
			plugins: Vec::new(),
			required_plugins: Vec::new(),
			optional_plugins: Vec::new(),
			required_capabilities: Vec::new(),
			optional_capabilities: Vec::new(),
			plugin_options: BTreeMap::new(),
			missing_plugins: MissingPlugins::default(),
			experimental_rust_plugins: false,
			log_level: None,
			package_id: String::new(),
			apple_team_id: None,
			android_certificates: Vec::new(),
			targets: vec![
				NativeTarget::Macos,
				NativeTarget::Ios,
				NativeTarget::Android,
			],
			quest: QuestConfig::default(),
			ios: IosConfig::default(),
			macos: MacosConfig::default(),
			android: AndroidConfig::default(),
			wearos: WearosConfig::default(),
			watchos: WatchosConfig::default(),
			harmonyos: HarmonyosConfig::default(),
			window: DesktopWindowConfig::default(),
			widgets: Vec::new(),
			panel: None,
			viewport_width: 390.0,
			viewport_height: 844.0,
		}
	}
}

/// Declarative desktop window chrome and overlay settings under
/// `[native.window]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
#[allow(clippy::struct_excessive_bools)]
pub struct DesktopWindowConfig {
	/// Optional window title override; defaults to `app.name`.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub title: Option<String>,
	/// Initial logical window width.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub width: Option<f64>,
	/// Initial logical window height.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub height: Option<f64>,
	/// Minimum logical window width.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub min_width: Option<f64>,
	/// Minimum logical window height.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub min_height: Option<f64>,
	/// Keep the desktop window drawn above other apps (`HWND_TOPMOST` /
	/// `NSFloatingWindowLevel`).
	#[serde(skip_serializing_if = "std::ops::Not::not")]
	pub always_on_top: bool,
	/// Omit the native titlebar and window frame.
	#[serde(skip_serializing_if = "std::ops::Not::not")]
	pub frameless: bool,
	/// Allow transparent backgrounds for floating overlays and HUDs.
	#[serde(skip_serializing_if = "std::ops::Not::not")]
	pub transparent: bool,
	/// Pass pointer clicks through to applications underneath the window.
	#[serde(skip_serializing_if = "std::ops::Not::not")]
	pub click_through: bool,
	/// Pin the window across every virtual desktop / macOS Space.
	#[serde(skip_serializing_if = "std::ops::Not::not")]
	pub visible_on_all_workspaces: bool,
	/// Hide the window from the OS taskbar / window switcher.
	#[serde(skip_serializing_if = "std::ops::Not::not")]
	pub skip_taskbar: bool,
	/// Keep the process running in the system tray / background when the window
	/// closes instead of exiting.
	#[serde(skip_serializing_if = "std::ops::Not::not")]
	pub close_to_tray: bool,
	/// Allow user window resizing (defaults to `true`).
	#[serde(skip_serializing_if = "DesktopWindowConfig::is_default_resizable")]
	pub resizable: bool,
}

impl Default for DesktopWindowConfig {
	fn default() -> Self {
		Self {
			title: None,
			width: None,
			height: None,
			min_width: None,
			min_height: None,
			always_on_top: false,
			frameless: false,
			transparent: false,
			click_through: false,
			visible_on_all_workspaces: false,
			skip_taskbar: false,
			close_to_tray: false,
			resizable: true,
		}
	}
}

impl DesktopWindowConfig {
	/// Whether every window option matches its default.
	#[must_use]
	pub fn is_default(&self) -> bool {
		*self == Self::default()
	}

	#[allow(
		clippy::trivially_copy_pass_by_ref,
		reason = "serde skip_serializing_if passes the field by reference"
	)]
	fn is_default_resizable(resizable: &bool) -> bool {
		*resizable
	}
}

/// The panel under a menu-bar app's item, under `[native.panel]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct PanelConfig {
	/// The panel's width in points.
	#[cfg_attr(feature = "schema", schemars(range(min = 120, max = 2000)))]
	pub width: u16,
	/// The panel's height in points. A screen too short for it gets a
	/// shorter panel.
	#[cfg_attr(feature = "schema", schemars(range(min = 120, max = 2000)))]
	pub height: u16,
	/// The SF Symbol shown in the menu bar, such as `waveform`. Unset, or
	/// when this macOS has no such symbol, the item shows the app's name.
	#[serde(skip_serializing_if = "Option::is_none")]
	#[cfg_attr(
		feature = "schema",
		schemars(regex(pattern = r"^[a-z0-9]+(?:\.[a-z0-9]+)*$"))
	)]
	pub symbol: Option<String>,
}

impl Default for PanelConfig {
	fn default() -> Self {
		Self {
			width: 360,
			height: 480,
			symbol: None,
		}
	}
}

impl PanelConfig {
	const POINTS: std::ops::RangeInclusive<u16> = 120..=2000;

	/// What is wrong with these settings, if anything.
	fn problem(&self) -> Option<&'static str> {
		if !Self::POINTS.contains(&self.width) || !Self::POINTS.contains(&self.height) {
			return Some("width and height must be from 120 to 2000 points");
		}

		// The name ends up in Swift source.
		let symbol = self.symbol.as_deref()?;
		let part = |part: &str| {
			!part.is_empty()
				&& part
					.bytes()
					.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
		};
		(!symbol.split('.').all(part))
			.then_some("symbol must be an SF Symbol name, such as `waveform` or `circle.fill`")
	}
}

/// How `leptoskit build --release --platform ios` signs the app and exports
/// its `.ipa`. Only settings that aren't secret live here: the team, the
/// signing identity, the provisioning profile, and the App Store Connect key
/// come from the environment.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default, rename_all = "kebab-case")]
pub struct IosConfig {
	/// Whether Xcode manages the certificate and provisioning profile
	/// (`automatic`), or the build names them (`manual`).
	/// `LEPTOSKIT_IOS_SIGNING_STYLE` overrides it for one build.
	pub signing_style: SigningStyle,
	/// Who the `.ipa` is for: `app-store-connect` (the default), `ad-hoc`
	/// for registered devices, or `development`. `--export-method`
	/// overrides it for one build.
	pub export_method: ExportMethod,
	/// The APNs environment written into the iOS app's entitlements.
	/// Setting it opts the iOS app into push: generation writes the matching
	/// `aps-environment` entitlement, the generated app delegate forwards
	/// APNs device tokens to the notifications plugin, and
	/// `leptoskit_notifications`' `native` module can enroll them. It must
	/// match the provisioning profile the build is signed with. Under
	/// automatic signing that is a development profile, so keep
	/// `development` for TestFlight and store builds too: exporting re-signs
	/// the app with the distribution profile, which carries the production
	/// environment. Use `production` when manual signing builds with a
	/// distribution profile. The notifications service's
	/// `LEPTOSKIT_NOTIFICATIONS_APNS_ENVIRONMENT` must name the environment
	/// of the build people install. Leave this unset for apps that only
	/// post local notifications; they generate exactly as before, with no
	/// push entitlement.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub aps_environment: Option<ApsEnvironment>,
	/// The App Group the app shares with its widgets, such as
	/// `group.com.example.notes`: iOS gives the two separate storage, and this
	/// is the part both can reach. An app with `[[native.widgets]]` needs
	/// one. Automatic signing registers it with Apple; for manual signing,
	/// add it to the provisioning profile.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub app_group: Option<String>,
}

/// Which APNs environment an Apple app's entitlement names — `aps-environment`
/// on iOS, `com.apple.developer.aps-environment` on macOS. The entitlement is
/// a string, not a boolean, so Apple's own values are kept exactly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum ApsEnvironment {
	/// The sandbox environment a development-signed build registers with.
	Development,
	/// The environment TestFlight and store-signed builds register with.
	Production,
}

impl ApsEnvironment {
	/// The entitlement string, exactly as Apple's `aps-environment` takes it.
	#[must_use]
	pub fn as_str(self) -> &'static str {
		match self {
			Self::Development => "development",
			Self::Production => "production",
		}
	}
}

impl IosConfig {
	fn is_default(&self) -> bool {
		*self == Self::default()
	}
}

/// What opts the Android app into push. Leave it unset for apps that only
/// post local notifications; they generate exactly as before, with nothing
/// for push in them.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default, rename_all = "kebab-case")]
pub struct AndroidConfig {
	/// Opts the Android app into push enrollment, which the notifications
	/// plugin's `native` module does. Requires the `notifications` plugin in
	/// `[native] plugins`.
	///
	/// An app with Firebase settings takes its pushes through Firebase:
	/// either `[native.android.firebase]`, or the app author's
	/// `google-services.json` in `hosts/android/app/`, an app-owned file
	/// leptoskit never generates. Generation adds Google's
	/// `firebase-messaging` library and the messaging service that forwards
	/// its registration tokens to the plugin.
	///
	/// An app with neither needs no Firebase project: Google Play services
	/// gives it a Web Push address, as it does Chrome, and generation
	/// declares the receiver its pushes arrive at.
	///
	/// Leave it unset for apps that only post local notifications.
	#[serde(skip_serializing_if = "std::ops::Not::not")]
	pub push: bool,
	/// The Firebase app a push-enabled Android build starts with, in place
	/// of a `google-services.json`. Unused while `push` is off.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub firebase: Option<FirebaseConfig>,
}

/// The Firebase settings an Android app starts with: the three values
/// Firebase needs, as `google-services.json` and the Firebase console's
/// project settings show them. None is a secret. Each one ships inside every
/// copy of the app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct FirebaseConfig {
	/// The Firebase project's id, such as `my-app-1a2b3`:
	/// `project_info.project_id` in `google-services.json`.
	pub project_id: String,
	/// The Android app's id in that project, such as
	/// `1:123456789012:android:0a1b2c3d4e5f`: `mobilesdk_app_id` in
	/// `google-services.json`. It belongs to one package ID, so a flavor
	/// with its own package ID sets its own.
	pub app_id: String,
	/// The project's Android API key: `current_key` in
	/// `google-services.json`.
	pub api_key: String,
}

impl FirebaseConfig {
	/// The number of the Firebase project that sends to this app, which the
	/// app id carries as its second part.
	#[must_use]
	pub fn sender_id(&self) -> Option<&str> {
		let mut parts = self.app_id.split(':');
		let version = parts.next()?;
		let sender = parts.next()?;
		let platform = parts.next()?;
		let app = parts.next()?;
		let digits =
			|part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());

		(parts.next().is_none()
			&& digits(version)
			&& digits(sender)
			&& platform == "android"
			&& !app.is_empty()
			&& app.bytes().all(|byte| byte.is_ascii_hexdigit()))
		.then_some(sender)
	}

	/// What is wrong with the first value that cannot be the one Firebase
	/// issued. The values become Android string resources, where a stray
	/// quote or `@` would change their meaning.
	fn problem(&self) -> Option<&'static str> {
		let made_of = |value: &str, extra: &[u8]| {
			!value.is_empty()
				&& value
					.bytes()
					.all(|byte| byte.is_ascii_alphanumeric() || extra.contains(&byte))
		};

		if !made_of(&self.project_id, b"-.:") {
			return Some("`project-id` must be the Firebase project's id, such as `my-app-1a2b3`");
		}

		if self.sender_id().is_none() {
			return Some(
				"`app-id` must be the Firebase id of the Android app, such as \
				 `1:123456789012:android:0a1b2c3d4e5f`",
			);
		}

		if !made_of(&self.api_key, b"-_") {
			return Some(
				"`api-key` must be the project's Android API key, `current_key` in \
				 google-services.json; it is never a service account or a server key",
			);
		}

		None
	}
}

impl AndroidConfig {
	fn is_default(&self) -> bool {
		*self == Self::default()
	}
}

/// What opts the macOS app into push. Leave it unset for apps that only post
/// local notifications; they generate exactly as before, with no push
/// entitlement.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default, rename_all = "kebab-case")]
pub struct MacosConfig {
	/// The APNs environment the macOS app is signed for: `development` while
	/// building and running locally, `production` for notarized Developer ID
	/// distributions. Setting it opts the macOS app into push: generation
	/// writes the matching `com.apple.developer.aps-environment` entitlement,
	/// the generated app delegate forwards APNs device tokens to the
	/// notifications plugin, and `leptoskit_notifications`' `native` module
	/// can enroll them. It must match the notifications service's
	/// `LEPTOSKIT_NOTIFICATIONS_APNS_ENVIRONMENT`. Leave it unset for apps
	/// that only post local notifications; they generate exactly as before,
	/// with no push entitlement. A push-enabled Mac app also needs
	/// `provisioning-profile`.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub aps_environment: Option<ApsEnvironment>,
	/// The provisioning profile a push-enabled macOS app embeds, as a path
	/// under the project: Apple's push entitlement is a restricted one, and
	/// macOS refuses to launch an app that claims it without a matching
	/// profile inside the bundle. Required when `aps-environment` is set,
	/// and unused otherwise. Download it from your Apple developer account
	/// for this app's bundle id with the Push Notifications capability: a
	/// macOS development profile for `development`, a Developer ID profile
	/// for `production`. The build copies it to
	/// `Contents/embedded.provisionprofile` before signing.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub provisioning_profile: Option<String>,
}

impl MacosConfig {
	fn is_default(&self) -> bool {
		*self == Self::default()
	}
}

/// How Xcode signs a release iOS build.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum SigningStyle {
	/// Xcode picks the certificate and makes the provisioning profile,
	/// signed in with an App Store Connect API key or the account in Xcode.
	#[default]
	Automatic,
	/// The build names the signing identity and the provisioning profile,
	/// which must already be installed on the machine.
	Manual,
}

impl fmt::Display for SigningStyle {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(match self {
			Self::Automatic => "automatic",
			Self::Manual => "manual",
		})
	}
}

impl std::str::FromStr for SigningStyle {
	type Err = ConfigError;

	fn from_str(value: &str) -> Result<Self, Self::Err> {
		match value {
			"automatic" => Ok(Self::Automatic),
			"manual" => Ok(Self::Manual),
			other => Err(ConfigError::UnknownSigningStyle(other.to_owned())),
		}
	}
}

/// Who a release iOS build's `.ipa` is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum ExportMethod {
	/// TestFlight and the App Store.
	#[default]
	AppStoreConnect,
	/// The devices registered in the provisioning profile.
	AdHoc,
	/// Development devices, signed with a development certificate.
	Development,
}

impl ExportMethod {
	/// The `method` Xcode's `ExportOptions.plist` takes for it, in the names
	/// Xcode 15.3 and later use.
	#[must_use]
	pub fn xcode_method(self) -> &'static str {
		match self {
			Self::AppStoreConnect => "app-store-connect",
			Self::AdHoc => "release-testing",
			Self::Development => "debugging",
		}
	}
}

impl fmt::Display for ExportMethod {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(match self {
			Self::AppStoreConnect => "app-store-connect",
			Self::AdHoc => "ad-hoc",
			Self::Development => "development",
		})
	}
}

impl std::str::FromStr for ExportMethod {
	type Err = ConfigError;

	fn from_str(value: &str) -> Result<Self, Self::Err> {
		match value {
			"app-store-connect" => Ok(Self::AppStoreConnect),
			"ad-hoc" => Ok(Self::AdHoc),
			"development" => Ok(Self::Development),
			other => Err(ConfigError::UnknownExportMethod(other.to_owned())),
		}
	}
}

/// How the Meta Quest build (`--platform quest`) packages the Android app
/// for Horizon OS.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default, rename_all = "kebab-case")]
pub struct QuestConfig {
	/// Launches straight into the headset's immersive mode, where only what
	/// the app draws through OpenXR is shown. With `false`, the app opens as
	/// a 2D panel showing its ordinary interface, which can still open an
	/// immersive session: the `xr` plugin draws it from an immersive activity
	/// and returns to the panel when it ends.
	pub immersive: bool,
	/// The headsets the Horizon Store offers the app on.
	pub supported_devices: Vec<QuestDevice>,
	/// Whether the app uses hand tracking, and whether it needs it.
	pub hand_tracking: Requirement,
	/// Whether the app shows the room through the headset's cameras
	/// (passthrough).
	pub passthrough: bool,
}

impl Default for QuestConfig {
	fn default() -> Self {
		Self {
			immersive: true,
			supported_devices: vec![
				QuestDevice::Quest2,
				QuestDevice::Questpro,
				QuestDevice::Quest3,
				QuestDevice::Quest3s,
			],
			hand_tracking: Requirement::Optional,
			passthrough: true,
		}
	}
}

impl QuestConfig {
	fn is_default(&self) -> bool {
		*self == Self::default()
	}
}

/// How the Wear OS build (`--platform wearos`) packages an Android host for
/// Wear OS smartwatches (Pixel Watch, Samsung Galaxy Watch, etc.).
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default, rename_all = "kebab-case")]
pub struct WearosConfig {
	/// Whether the Wear OS app can run independently without a paired phone app
	/// (`com.google.android.wearable.standalone`).
	pub standalone: bool,
	/// Declares a Wear OS Tile service in the transformed manifest.
	pub tile: bool,
	/// Declares a watch-face complication data source service in the manifest.
	pub complication: bool,
	/// Enables the optional Samsung Health Sensor SDK runtime hook on Galaxy
	/// Watch devices.
	pub samsung_health_sensor: bool,
}

impl Default for WearosConfig {
	fn default() -> Self {
		Self {
			standalone: true,
			tile: true,
			complication: true,
			samsung_health_sensor: true,
		}
	}
}

impl WearosConfig {
	fn is_default(&self) -> bool {
		*self == Self::default()
	}
}

/// How the watchOS build (`--platform watchos`) packages the Apple Watch host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default, rename_all = "kebab-case")]
pub struct WatchosConfig {
	/// Whether the watchOS app runs independently of an iPhone companion app
	/// (`WKRunsIndependentlyOfCompanionApp`).
	pub standalone: bool,
	/// Optional paired iOS companion bundle identifier
	/// (`WKCompanionAppBundleIdentifier`).
	#[serde(skip_serializing_if = "Option::is_none")]
	pub companion_bundle_id: Option<String>,
	/// Minimum watchOS deployment target (e.g. `"10.0"`).
	pub deployment_target: String,
	/// Enables `workout-processing` in `WKBackgroundModes` for live wrist
	/// biometric sessions.
	pub workout_background: bool,
	/// Enables `WidgetKit` watch-face complications and Smart Stack glances.
	pub complications: bool,
}

impl Default for WatchosConfig {
	fn default() -> Self {
		Self {
			standalone: true,
			companion_bundle_id: None,
			deployment_target: "10.0".into(),
			workout_background: true,
			complications: true,
		}
	}
}

impl WatchosConfig {
	fn is_default(&self) -> bool {
		*self == Self::default()
	}
}

/// HarmonyOS `module.json5` device type entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum HarmonyDeviceType {
	/// HarmonyOS phone.
	Phone,
	/// HarmonyOS tablet.
	Tablet,
	/// Huawei Watch / HarmonyOS wearable.
	Wearable,
}

impl HarmonyDeviceType {
	/// The string written to `module.json5`'s `deviceTypes` array.
	#[must_use]
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::Phone => "phone",
			Self::Tablet => "tablet",
			Self::Wearable => "wearable",
		}
	}
}

/// How the HarmonyOS build (`--platform harmonyos`) configures `module.json5`
/// device types (including Huawei Watch wearables) and permissions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default, rename_all = "kebab-case")]
pub struct HarmonyosConfig {
	/// `deviceTypes` written into `entry/src/main/module.json5`. Include
	/// `"wearable"` to target Huawei Watch devices.
	pub device_types: Vec<HarmonyDeviceType>,
	/// Extra `ohos.permission.*` names declared in `requestPermissions`.
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub permissions: Vec<String>,
}

impl Default for HarmonyosConfig {
	fn default() -> Self {
		Self {
			device_types: vec![HarmonyDeviceType::Phone, HarmonyDeviceType::Tablet],
			permissions: Vec::new(),
		}
	}
}

impl HarmonyosConfig {
	fn is_default(&self) -> bool {
		*self == Self::default()
	}
}

/// A Meta Quest headset model, as `com.oculus.supportedDevices` names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum QuestDevice {
	/// Meta Quest 2.
	Quest2,
	/// Meta Quest Pro.
	Questpro,
	/// Meta Quest 3.
	Quest3,
	/// Meta Quest 3S.
	Quest3s,
}

impl fmt::Display for QuestDevice {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(match self {
			Self::Quest2 => "quest2",
			Self::Questpro => "questpro",
			Self::Quest3 => "quest3",
			Self::Quest3s => "quest3s",
		})
	}
}

/// Whether an app uses a feature, and whether it can run without it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum Requirement {
	/// Not used.
	Off,
	/// Used where the device has it.
	#[default]
	Optional,
	/// The app needs it; stores hide the app from devices without it.
	Required,
}

/// The path on the server a native app's system-browser sign-in returns to.
/// The well-known association files claim it for the apps, and the sign-in
/// server accepts it as a native app's return address.
pub const NATIVE_AUTH_RETURN_PATH: &str = "/auth/native/return";

impl NativeConfig {
	/// The Android signing certificates' SHA-256 digests, skipping any that
	/// aren't valid; [`LeptoskitConfig::validate`] refuses those.
	pub fn android_certificate_digests(&self) -> Vec<[u8; 32]> {
		self.android_certificates
			.iter()
			.filter_map(|fingerprint| certificate_digest(fingerprint))
			.collect()
	}

	fn legacy_default_targets(targets: &[NativeTarget]) -> bool {
		targets
			== [
				NativeTarget::Macos,
				NativeTarget::Ios,
				NativeTarget::Android,
			]
	}

	/// Required and optional capability/plugin declarations must be unique,
	/// not both required and optional, and refer only to granted plugins.
	fn validate_requirements(&self) -> Result<(), ConfigError> {
		unique_requirements("required-plugins", &self.required_plugins)?;
		unique_requirements("optional-plugins", &self.optional_plugins)?;
		unique_requirements("required-capabilities", &self.required_capabilities)?;
		unique_requirements("optional-capabilities", &self.optional_capabilities)?;

		granted_requirements("required-plugins", &self.required_plugins, &self.plugins)?;
		granted_requirements("optional-plugins", &self.optional_plugins, &self.plugins)?;

		disjoint_requirements(&self.required_plugins, &self.optional_plugins)?;
		disjoint_requirements(&self.required_capabilities, &self.optional_capabilities)?;

		for name in self
			.required_capabilities
			.iter()
			.chain(&self.optional_capabilities)
		{
			stable_capability_identifier(name)?;
		}

		Ok(())
	}
}

fn unique_requirements(kind: &str, names: &[String]) -> Result<(), ConfigError> {
	let mut seen = BTreeSet::new();

	for name in names {
		if !seen.insert(name.as_str()) {
			return Err(ConfigError::InvalidNativeRequirement(format!(
				"native.{kind} names `{name}` more than once"
			)));
		}

		if name.trim().is_empty() {
			return Err(ConfigError::InvalidNativeRequirement(format!(
				"native.{kind} contains an empty entry"
			)));
		}
	}

	Ok(())
}

fn granted_requirements(
	kind: &str,
	names: &[String],
	granted: &[String],
) -> Result<(), ConfigError> {
	for name in names {
		if !granted.contains(name) {
			return Err(ConfigError::InvalidNativeRequirement(format!(
				"native.{kind} names `{name}`, which is not granted in native.plugins"
			)));
		}
	}

	Ok(())
}

fn disjoint_requirements(left: &[String], right: &[String]) -> Result<(), ConfigError> {
	if let Some(name) = left.iter().find(|name| right.contains(name)) {
		return Err(ConfigError::InvalidNativeRequirement(format!(
			"`{name}` is both required and optional; list it in one place"
		)));
	}

	Ok(())
}

fn stable_capability_identifier(name: &str) -> Result<(), ConfigError> {
	if capability_identifier(name) {
		return Ok(());
	}

	Err(ConfigError::InvalidNativeRequirement(format!(
		"`{name}` is not a stable capability identifier: use lowercase ASCII letters, digits, \
		 `-`, `_`, and `.`, starting with a letter or digit"
	)))
}

/// Stable capability identifiers are dot-separated words. Plugin names may
/// carry `_`, so the character set allows it inside a segment.
fn capability_identifier(value: &str) -> bool {
	let mut chars = value.chars();
	chars
		.next()
		.is_some_and(|character| character.is_ascii_lowercase() || character.is_ascii_digit())
		&& chars.all(|character| {
			character.is_ascii_lowercase()
				|| character.is_ascii_digit()
				|| matches!(character, '-' | '_' | '.')
		}) && !value.split('.').any(str::is_empty)
}

/// What a native build does with a selected plugin that has no
/// implementation on the platform being built.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum MissingPlugins {
	/// Leave the plugin out and print a warning. Its calls fail with
	/// `Unavailable`.
	#[default]
	Warn,
	/// Stop the build.
	Error,
}

impl MissingPlugins {
	#[allow(clippy::trivially_copy_pass_by_ref)]
	fn is_default(&self) -> bool {
		*self == Self::default()
	}
}

/// The most detailed level of record the runtime writes to the platform's
/// log, from `[native] log-level`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
	/// Nothing.
	Off,
	/// Failures only.
	Error,
	/// Failures, and what the runtime worked around.
	Warn,
	/// Also the app's lifecycle: creation, plugins, the first commit, pause
	/// and resume.
	Info,
	/// Also routine detail, such as surface resizes and cancelled calls.
	Debug,
	/// Everything.
	Trace,
}

impl LogLevel {
	/// The compile-time variable `leptoskit_log` reads the level from, which
	/// the CLI sets on every build of the runtime.
	pub const VARIABLE: &str = "LEPTOSKIT_LOG_LEVEL";

	/// The level's name, as `leptoskit.toml` and the `log` crate spell it.
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::Off => "off",
			Self::Error => "error",
			Self::Warn => "warn",
			Self::Info => "info",
			Self::Debug => "debug",
			Self::Trace => "trace",
		}
	}
}

/// A native platform shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum NativeTarget {
	/// macOS.
	Macos,
	/// iOS.
	Ios,
	/// Android.
	Android,
	/// HarmonyOS (ArkUI, packaged as a HAP).
	Harmonyos,
	/// Android Wear OS (experimental watch host).
	Wearos,
	/// Apple watchOS (experimental watch host).
	Watchos,
	/// Meta Quest (Horizon OS), from the Android host.
	Quest,
	/// Windows.
	Windows,
	/// Linux.
	Linux,
}

impl fmt::Display for NativeTarget {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::Macos => f.write_str("macos"),
			Self::Ios => f.write_str("ios"),
			Self::Android => f.write_str("android"),
			Self::Harmonyos => f.write_str("harmonyos"),
			Self::Wearos => f.write_str("wearos"),
			Self::Watchos => f.write_str("watchos"),
			Self::Quest => f.write_str("quest"),
			Self::Windows => f.write_str("windows"),
			Self::Linux => f.write_str("linux"),
		}
	}
}

impl std::str::FromStr for NativeTarget {
	type Err = ConfigError;

	fn from_str(value: &str) -> Result<Self, Self::Err> {
		match value {
			"macos" => Ok(Self::Macos),
			"ios" => Ok(Self::Ios),
			"android" => Ok(Self::Android),
			"harmonyos" => Ok(Self::Harmonyos),
			"wearos" => Ok(Self::Wearos),
			"watchos" => Ok(Self::Watchos),
			"quest" => Ok(Self::Quest),
			"windows" => Ok(Self::Windows),
			"linux" => Ok(Self::Linux),
			other => Err(ConfigError::UnknownPlatform(other.to_owned())),
		}
	}
}

/// How a downloaded `CodePush` Wasm release is activated by the host.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum CodePushActivation {
	/// Refresh the Wasm guest in place without restarting the native process.
	#[default]
	InApp,
	/// Stage the release and activate it on the next launch.
	NextLaunch,
	/// Immediately replace the guest / restart once downloaded.
	ForceRestart,
}

/// Over-the-air update settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct CodePushConfig {
	/// Whether code push is enabled for this project.
	pub enabled: bool,
	/// Allows plaintext HTTP for an explicitly configured local development
	/// registry. Native release builds always require HTTPS.
	pub allow_http: bool,
	/// The release registry base URL.
	pub server: String,
	/// The release channel to track.
	pub channel: String,
	/// Whether updates install without asking.
	pub mandatory: bool,
	/// How downloaded `CodePush` updates activate (`in-app` hot refresh without
	/// restarting, `next-launch`, or `force-restart`).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub activation: Option<CodePushActivation>,
	/// Number of previous verified `CodePush` releases to retain on disk for
	/// automatic rollback before older versions are cleaned up.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub retain_previous_versions: Option<usize>,
	/// The local staging directory, relative to the app data directory.
	pub staging_dir: String,
	/// The ed25519 public keys, hex encoded, whose signed releases the app
	/// installs. List the next key alongside the current one to rotate.
	#[cfg_attr(feature = "schema", schemars(schema_with = "schema::public_keys"))]
	pub public_keys: Vec<String>,
	/// Independent source approvals every code push release must carry
	/// before the native app installs it. Without this table, the publisher
	/// signature is enough.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub provenance: Option<CodePushProvenance>,
	/// Isolate native updates by distribution, native build and host runtime.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub native_track: Option<NativeTrackConfig>,
}

/// Opt in to one update channel per eligible native build.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct NativeTrackConfig {
	/// `internal` for iOS, Android, macOS, Linux, or Windows; or `direct` for
	/// Android, macOS, Linux, or Windows.
	pub distribution: String,
	/// Path from the project root to the shipped host's archived
	/// `codepush.json`. Required for native code push commands only.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub baseline: Option<String>,
}

/// Who must approve a code push release as rebuilt from public source before
/// the native app installs it.
///
/// An approver checks out a commit of `repository`, rebuilds the release,
/// checks that every file is byte-identical, and signs an approval naming
/// that commit. The app ships this policy, so a download cannot change it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct CodePushProvenance {
	/// The public GitHub repository releases are built from, written as
	/// `https://github.com/<owner>/<repo>`.
	#[cfg_attr(
		feature = "schema",
		schemars(regex(pattern = r"^https://github\.com/[A-Za-z0-9._-]+/[A-Za-z0-9._-]+$"))
	)]
	pub repository: String,
	/// The approvers' ed25519 public keys, hex encoded, as `leptoskit
	/// codepush keygen --approver` prints them. None may also be in
	/// `public_keys`.
	#[cfg_attr(feature = "schema", schemars(schema_with = "schema::approvers"))]
	pub approvers: Vec<String>,
	/// How many different approvers must approve each release: at least 1,
	/// and at most the number of approvers.
	#[cfg_attr(feature = "schema", schemars(range(min = 1)))]
	pub threshold: u32,
}

impl CodePushProvenance {
	/// What is wrong with the policy, or `None` when it can work:
	/// `publishers` are the publisher keys, which no approver may share.
	pub fn problem(&self, publishers: &[String]) -> Option<String> {
		if !is_github_repository(&self.repository) {
			return Some(
				"repository must be a GitHub HTTPS URL, https://github.com/<owner>/<repo>, \
				 without credentials, a query, a fragment, a trailing slash, or .git"
					.to_owned(),
			);
		}

		if self.approvers.is_empty() {
			return Some("approvers must list at least one public key".to_owned());
		}

		for (index, key) in self.approvers.iter().enumerate() {
			if !is_public_key(key) {
				return Some(format!("approvers entry `{key}` is not 64 hex characters"));
			}

			if self.approvers[..index]
				.iter()
				.any(|other| other.eq_ignore_ascii_case(key))
			{
				return Some(format!("approver `{key}` is listed more than once"));
			}

			if publishers
				.iter()
				.any(|publisher| publisher.eq_ignore_ascii_case(key))
			{
				return Some(format!(
					"approver `{key}` is also in codepush.public_keys; approvers must be \
					 independent of the publisher"
				));
			}
		}

		let approvers = self.approvers.len();

		if self.threshold == 0 || self.threshold as usize > approvers {
			return Some(format!(
				"threshold {} must be between 1 and the number of approvers, {approvers}",
				self.threshold
			));
		}

		None
	}
}

/// Whether a repository name ends in `.git`, in any case: GitHub drops it, so
/// the canonical URL never has it.
fn is_git_suffixed(name: &str) -> bool {
	name.rsplit_once('.')
		.is_some_and(|(_, extension)| extension.eq_ignore_ascii_case("git"))
}

/// Whether `key` is 64 hex characters, an encoded ed25519 public key.
fn is_public_key(key: &str) -> bool {
	key.len() == 64 && key.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Whether `repository` is exactly `https://github.com/<owner>/<repo>`.
fn is_github_repository(repository: &str) -> bool {
	let segment = |segment: &str| {
		!segment.is_empty()
			&& segment != "."
			&& segment != ".."
			&& segment
				.bytes()
				.all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
	};
	repository
		.strip_prefix("https://github.com/")
		.and_then(|path| path.split_once('/'))
		.is_some_and(|(owner, name)| segment(owner) && segment(name) && !is_git_suffixed(name))
}

/// The operation route prefix `[rpc].path` defaults to.
const DEFAULT_RPC_PATH: &str = "/rpc";

/// Where the live socket serves while `[rpc]` stays at its defaults: the
/// mount every leptoskit app has served.
const DEFAULT_RPC_LIVE_PATH: &str = "/live";

fn default_rpc_path() -> String {
	DEFAULT_RPC_PATH.into()
}

fn default_transports() -> Vec<String> {
	vec!["json".into()]
}

fn default_transport_name() -> String {
	"json".into()
}

/// The wire encodings operation routes may speak.
const RPC_TRANSPORTS: &[&str] = &["json", "wire"];

/// The published RPC, as `leptoskit rpc` describes it and generates clients
/// for it.
///
/// Which functions are published is decided in code, with
/// `#[leptoskit_rpc::api]`; this section names the RPC, excludes functions by
/// pattern, and says where generated clients go.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct RpcConfig {
	/// HTTP prefix for `#[rpc::query]` and `#[rpc::mutation]` routes, before
	/// `/<name>`; defaults to `/rpc`. The JSON routes also stay mounted on
	/// the legacy `/api` prefix. Moving it moves the live socket to
	/// `{path}/live` unless `live_path` names another mount.
	#[serde(default = "default_rpc_path")]
	pub path: String,
	/// Live WebSocket or SSE mount. Unset, the socket stays at `/live` while
	/// `path` is the default `/rpc`, and follows the operations at
	/// `{path}/live` once `path` moves; set it to mount the socket anywhere.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub live_path: Option<String>,
	/// Which wire encodings the server accepts on operation routes: `json`
	/// (serde JSON, default) and/or `wire` (LKW v1 binary columnar wire).
	#[serde(default = "default_transports")]
	pub transports: Vec<String>,
	/// The encoding generated SDKs prefer: `json` (default) or `wire`.
	#[serde(default = "default_transport_name")]
	pub default_transport: String,
	/// The RPC title; defaults to `<app.name> RPC`.
	pub title: Option<String>,
	/// A longer description for the OpenAPI document.
	pub description: Option<String>,
	/// The origins the RPC is served from. The first one is the default the
	/// generated clients point at; none means the page's own origin.
	pub servers: Vec<String>,
	/// Function-name globs (`*` and `?`) to leave out of everything generated,
	/// in addition to `#[api(internal)]`.
	pub exclude: Vec<String>,
	/// Whether `#[api(internal)]` functions are generated too. Off for a
	/// public package; on for an internal one.
	pub include_internal: bool,
	/// What `leptoskit rpc generate` writes when no `--target` is given. Empty
	/// means every target, into its default directory.
	pub targets: Vec<RpcTarget>,
	/// The background job workers.
	pub jobs: RpcJobsConfig,
	/// Live queries across several servers.
	#[serde(skip_serializing_if = "RpcLiveConfig::is_default")]
	pub live: RpcLiveConfig,
}

impl Default for RpcConfig {
	fn default() -> Self {
		Self {
			path: default_rpc_path(),
			live_path: None,
			transports: default_transports(),
			default_transport: default_transport_name(),
			title: None,
			description: None,
			servers: Vec::new(),
			exclude: Vec::new(),
			include_internal: false,
			targets: Vec::new(),
			jobs: RpcJobsConfig::default(),
			live: RpcLiveConfig::default(),
		}
	}
}

impl RpcConfig {
	/// The live mount path: [`live_path`](Self::live_path) when it is set.
	/// Otherwise `/live` while [`path`](Self::path) is the default `/rpc` —
	/// the mount every app has served — and `{path}/live` once `path` moves,
	/// so the socket follows the operations.
	#[must_use]
	pub fn resolved_live_path(&self) -> String {
		if let Some(live_path) = &self.live_path {
			return live_path.clone();
		}

		if self.path == DEFAULT_RPC_PATH {
			return DEFAULT_RPC_LIVE_PATH.to_owned();
		}

		format!("{}/live", self.path.trim_end_matches('/'))
	}

	/// Whether JSON bodies are accepted on the operation routes.
	#[must_use]
	pub fn serves_json(&self) -> bool {
		self.transports.iter().any(|transport| transport == "json")
	}

	/// Whether LKW v1 binary wire bodies are accepted on the operation routes.
	#[must_use]
	pub fn serves_wire(&self) -> bool {
		self.transports.iter().any(|transport| transport == "wire")
	}
}

/// Live queries across several servers: `[rpc.live]`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct RpcLiveConfig {
	/// The environment variable holding the NATS URL of the live relay,
	/// such as `NATS_URL`. When it's set, one server publishes the change
	/// log to NATS `JetStream` and every server reads it from there, rather
	/// than each reading the database, and channel signals and presence
	/// cross between servers. Unset, or empty, every server reads the
	/// database itself.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub relay_url_env: Option<String>,
}

impl RpcLiveConfig {
	fn is_default(&self) -> bool {
		*self == Self::default()
	}

	/// The relay's URL, when `relay_url_env` names a variable that's set.
	pub fn relay_url(&self) -> Option<String> {
		let name = self.relay_url_env.as_deref()?;
		std::env::var(name)
			.ok()
			.map(|url| url.trim().to_owned())
			.filter(|url| !url.is_empty())
	}
}

/// The background job workers: `[rpc.jobs]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct RpcJobsConfig {
	/// How many jobs each instance runs at once.
	pub workers: u32,
	/// How often idle workers look for jobs that are due, in seconds, besides
	/// being woken whenever a job is enqueued.
	pub poll_seconds: u32,
	/// How many days finished and cancelled jobs are kept; 0 keeps them.
	/// Failed jobs stay until someone retries them.
	pub retention_days: u32,
	/// Queues with their own concurrency, by name, such as
	/// `[rpc.jobs.queues.mail]`.
	pub queues: BTreeMap<String, RpcQueueConfig>,
}

impl Default for RpcJobsConfig {
	fn default() -> Self {
		Self {
			workers: 4,
			poll_seconds: 5,
			retention_days: 7,
			queues: BTreeMap::new(),
		}
	}
}

/// One job queue: `[rpc.jobs.queues.<name>]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct RpcQueueConfig {
	/// How many of its jobs run at once, across every instance, so a
	/// rate-limited service never sees more.
	pub concurrency: u32,
}

impl Default for RpcQueueConfig {
	fn default() -> Self {
		Self { concurrency: 1 }
	}
}

/// One client `leptoskit rpc generate` writes.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct RpcTarget {
	/// The target: `typescript`, `python`, `go`, `rust`, `dart`, `cli`, or
	/// `openapi`.
	pub language: String,
	/// The output directory, relative to the project root; each target has a
	/// default under `clients/`.
	pub out: Option<String>,
	/// The package name: the npm package, the PyPI distribution, the Go
	/// module, the cargo crate, or the Dart package.
	pub package: Option<String>,
	/// The origin this client points at by default; overrides `rpc.servers`.
	pub server_url: Option<String>,
	/// How much regeneration writes: `create` (code always, scaffolding such
	/// as manifests and READMEs only when missing — the default), `full`
	/// (everything, overwriting), or `files` (code only; the package is the
	/// user's to define).
	pub scaffold: Option<String>,
}

/// The targets `rpc.targets[].language` accepts.
pub const RPC_TARGETS: &[&str] = &[
	"typescript",
	"python",
	"go",
	"rust",
	"dart",
	"cli",
	"openapi",
];

/// The modes `rpc.targets[].scaffold` accepts.
pub const RPC_SCAFFOLDS: &[&str] = &["create", "full", "files"];

impl Default for CodePushConfig {
	fn default() -> Self {
		Self {
			enabled: false,
			allow_http: false,
			server: String::new(),
			channel: "production".to_owned(),
			mandatory: false,
			activation: None,
			retain_previous_versions: None,
			staging_dir: "codepush".to_owned(),
			public_keys: Vec::new(),
			provenance: None,
			native_track: None,
		}
	}
}

/// File routes (legacy table; the router plugin is preferred): `leptoskit
/// plugin:router routes`, `dev` and `build` read the routes
/// directory and write the typed `Route` module beside it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct RouterConfig {
	/// The routes directory, relative to the project root. The generated
	/// module sits beside it with the same name, so `src/routes/` gets
	/// `src/routes.rs`, which `mod routes;` finds.
	pub dir: PathBuf,
}

impl Default for RouterConfig {
	fn default() -> Self {
		Self {
			dir: PathBuf::from("src/routes"),
		}
	}
}

impl RouterConfig {
	/// The generated module's path for this routes directory, relative to
	/// the project root.
	pub fn output(&self) -> PathBuf {
		self.dir.with_extension("rs")
	}
}

/// Translations: `leptoskit l10n`, `dev` and `build` read the ARB files in
/// the locales directory and write the typed translations module.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct L10nConfig {
	/// The directory of ARB files, relative to the project root: one per
	/// locale, named after its language tag, such as `en.arb` and
	/// `pt-BR.arb`.
	pub dir: PathBuf,
	/// The generated module, relative to the project root. Declare it where
	/// it sits, such as `mod l10n;` in `src/lib.rs`.
	pub output: PathBuf,
	/// The locale whose file defines every message and the types of its
	/// placeholders; the other files translate it.
	pub template: String,
}

impl Default for L10nConfig {
	fn default() -> Self {
		Self {
			dir: PathBuf::from("locales"),
			output: PathBuf::from("src/l10n.rs"),
			template: "en".to_owned(),
		}
	}
}

/// The database: `leptoskit db` exports the tables declared in `crate`,
/// diffs them with the latest migration's snapshot, and writes new
/// migrations to `migrations`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct DbConfig {
	/// The SQL dialect every migration is written for.
	pub dialect: DbDialect,
	/// The package whose `#[db::table]` structs are the schema. Defaults to
	/// the app's name followed by `_db`, such as `my_app_db`.
	#[serde(rename = "crate", skip_serializing_if = "Option::is_none")]
	pub package: Option<String>,
	/// The package features that compile its server side, so that its tables
	/// export.
	pub features: Vec<String>,
	/// The migrations directory, relative to the project root.
	pub migrations: PathBuf,
	/// The environment variable holding the database URL for `leptoskit db
	/// migrate` and `leptoskit db status`.
	pub url_env: String,
	/// Where `leptoskit dev` and `leptoskit db` find a Postgres database
	/// when `url_env` isn't set.
	#[serde(skip_serializing_if = "DbDevServer::is_default")]
	pub dev_server: DbDevServer,
	/// What `leptoskit dev` does when the tables change.
	#[serde(skip_serializing_if = "DbWatch::is_default")]
	pub watch: DbWatch,
	/// How `leptoskit db migration create` treats the drafts since the
	/// latest release marker.
	#[serde(skip_serializing_if = "DbDraft::is_default")]
	pub draft: DbDraft,
	/// Whether each git branch gets its own database on the development
	/// Postgres, copied from the main branch's the first time it's used, so
	/// switching branches never mixes their tables or rows. Off, every branch
	/// shares the app's database.
	#[serde(skip_serializing_if = "is_true")]
	pub branch_databases: bool,
	/// Who enforces the tables' access policies.
	#[serde(skip_serializing_if = "DbPolicies::is_default")]
	pub policies: DbPolicies,
	/// How writes to live tables reach the change log that live queries
	/// follow.
	#[serde(skip_serializing_if = "DbLiveCapture::is_default")]
	pub live_capture: DbLiveCapture,
	/// How many minutes of the change log the servers keep, so a client that
	/// reconnects within them catches up rather than refetching everything;
	/// 0 keeps all of it. Pruning runs with the job workers, or wherever the
	/// server starts `Db::live_maintenance`.
	#[serde(skip_serializing_if = "is_default_live_retention")]
	pub live_retention_minutes: u32,
	/// Environment variables holding the URLs of Postgres read replicas,
	/// such as `["DATABASE_REPLICA_URL"]`. Live queries re-run on a replica
	/// once it has replayed the commit that caused the re-run, and on the
	/// primary until then; other reads stay on the primary unless the app
	/// asks. A variable that isn't set is skipped.
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub replica_url_envs: Vec<String>,
	/// Geospatial columns' options.
	#[serde(skip_serializing_if = "DbGeoConfig::is_default")]
	pub geo: DbGeoConfig,
	/// Vector columns' options.
	#[serde(skip_serializing_if = "DbVectorConfig::is_default")]
	pub vector: DbVectorConfig,
}

/// Vector columns' options: `[db.vector]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct DbVectorConfig {
	/// SQLite only: how many rows a table with a searched vector column may
	/// have before `leptoskit db check` warns that its searches, which
	/// measure every row, are getting slow, and that Postgres's indexes
	/// would suit it better.
	pub exact_search_rows: u64,
}

impl Default for DbVectorConfig {
	fn default() -> Self {
		Self {
			exact_search_rows: 100_000,
		}
	}
}

impl DbVectorConfig {
	#[allow(
		clippy::trivially_copy_pass_by_ref,
		reason = "serde's `skip_serializing_if` passes a reference"
	)]
	fn is_default(&self) -> bool {
		*self == Self::default()
	}
}

/// Geospatial columns' options: `[db.geo]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct DbGeoConfig {
	/// SQLite only: also keep GeoPackage's metadata tables, registering
	/// each table's geometry column, so GIS tools such as QGIS open the
	/// database file as layers. GeoPackage allows one geometry column per
	/// table.
	#[serde(skip_serializing_if = "std::ops::Not::not")]
	pub geopackage: bool,
}

impl DbGeoConfig {
	#[expect(
		clippy::trivially_copy_pass_by_ref,
		reason = "serde's `skip_serializing_if` passes a reference"
	)]
	fn is_default(&self) -> bool {
		*self == Self::default()
	}
}

#[expect(
	clippy::trivially_copy_pass_by_ref,
	reason = "serde's `skip_serializing_if` passes a reference"
)]
fn is_true(value: &bool) -> bool {
	*value
}

impl Default for DbConfig {
	fn default() -> Self {
		Self {
			dialect: DbDialect::Postgres,
			package: None,
			features: vec!["server".to_owned()],
			migrations: PathBuf::from("migrations"),
			url_env: "DATABASE_URL".to_owned(),
			dev_server: DbDevServer::default(),
			watch: DbWatch::default(),
			draft: DbDraft::default(),
			branch_databases: true,
			policies: DbPolicies::default(),
			live_capture: DbLiveCapture::default(),
			live_retention_minutes: DEFAULT_LIVE_RETENTION_MINUTES,
			replica_url_envs: Vec::new(),
			geo: DbGeoConfig::default(),
			vector: DbVectorConfig::default(),
		}
	}
}

/// The Postgres database development uses when `db.url_env` isn't set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum DbDevServer {
	/// devenv's `services.postgres` when `devenv.nix` enables it, and the
	/// embedded server otherwise.
	#[default]
	Auto,
	/// devenv's `services.postgres`: run `leptoskit dev` inside `devenv
	/// shell` while `devenv up` runs.
	Devenv,
	/// A Postgres that `leptoskit dev` runs itself, with its data in
	/// `.leptoskit/db/postgres`. The first run downloads it once into
	/// `~/.cache/leptoskit/postgresql`.
	Embedded,
	/// None: set `db.url_env` yourself.
	Off,
}

impl DbDevServer {
	#[expect(
		clippy::trivially_copy_pass_by_ref,
		reason = "serde's `skip_serializing_if` passes a reference"
	)]
	fn is_default(&self) -> bool {
		*self == Self::default()
	}
}

/// What `leptoskit dev` does when the tables change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum DbWatch {
	/// Writes a migration for changes that keep every row and applies it to
	/// the development database. Changes that would delete data write
	/// nothing and say which command to run.
	#[default]
	Migrate,
	/// Applies changes straight to the development database, without
	/// writing migrations, so the tables can change many times while an
	/// idea takes shape. `leptoskit db migration create` then writes one
	/// migration for all of them. Changes that would delete data are applied
	/// only by `leptoskit db push --allow-destructive`.
	Push,
	/// Only prints what changed since the latest migration.
	Report,
	/// Ignores the tables.
	Off,
}

/// How `leptoskit db migration create` treats the migrations since the
/// latest release marker: one per change, or one draft that keeps up with
/// the tables until the next release consolidates it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum DbDraft {
	/// Writes a new migration for every change.
	#[default]
	Stack,
	/// Rewrites the newest unreleased migration from the snapshot before it,
	/// so between releases there is one draft rather than a stack. A
	/// development database that applied the earlier draft needs `db reset
	/// --yes`, or push mode, to come back in line.
	Amend,
}

impl DbDraft {
	#[expect(
		clippy::trivially_copy_pass_by_ref,
		reason = "serde's `skip_serializing_if` passes a reference"
	)]
	fn is_default(&self) -> bool {
		matches!(self, Self::Stack)
	}
}

/// How long the change log is kept unless `[db] live_retention_minutes`
/// says otherwise.
pub const DEFAULT_LIVE_RETENTION_MINUTES: u32 = 15;

#[expect(
	clippy::trivially_copy_pass_by_ref,
	reason = "serde's `skip_serializing_if` passes a reference"
)]
fn is_default_live_retention(minutes: &u32) -> bool {
	*minutes == DEFAULT_LIVE_RETENTION_MINUTES
}

/// How writes to live tables reach the change log.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum DbLiveCapture {
	/// Triggers that migrations add to every live table record each write
	/// in the writing transaction. Works on both databases, and suits most
	/// apps.
	#[default]
	Triggers,
	/// Postgres's logical replication: migrations publish the live tables
	/// instead, and one server reads each commit from the write-ahead log
	/// after it commits, so writers pay nothing extra. Needs `wal_level =
	/// logical` and a role allowed to replicate. Postgres only.
	Replication,
}

impl DbLiveCapture {
	#[expect(
		clippy::trivially_copy_pass_by_ref,
		reason = "serde's `skip_serializing_if` passes a reference"
	)]
	fn is_default(&self) -> bool {
		*self == Self::default()
	}

	/// The value `export_schema!` reads from `LEPTOSKIT_DB_LIVE_CAPTURE`.
	pub fn as_str(self) -> &'static str {
		match self {
			Self::Triggers => "triggers",
			Self::Replication => "replication",
		}
	}
}

impl DbConfig {
	/// How long the servers keep the change log: `None` keeps all of it.
	pub fn live_retention(&self) -> Option<std::time::Duration> {
		(self.live_retention_minutes > 0)
			.then(|| std::time::Duration::from_secs(u64::from(self.live_retention_minutes) * 60))
	}
}

/// Who enforces the tables' access policies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum DbPolicies {
	/// The database layer adds each policy to every query it writes. Raw
	/// SQL isn't filtered.
	#[default]
	Orm,
	/// Postgres enforces them too, as row-level security that migrations
	/// create from the same rules, so raw SQL is filtered as well. Rules read
	/// the request through settings (`cx.setting::<G>()`), and the server
	/// connects with `Db::with_row_security`. Postgres only.
	Rls,
}

impl DbPolicies {
	#[expect(
		clippy::trivially_copy_pass_by_ref,
		reason = "serde's `skip_serializing_if` passes a reference"
	)]
	fn is_default(&self) -> bool {
		*self == Self::default()
	}

	/// The value `export_schema!` reads from `LEPTOSKIT_DB_POLICIES`.
	pub fn as_str(self) -> &'static str {
		match self {
			Self::Orm => "orm",
			Self::Rls => "rls",
		}
	}
}

impl DbWatch {
	#[expect(
		clippy::trivially_copy_pass_by_ref,
		reason = "serde's `skip_serializing_if` passes a reference"
	)]
	fn is_default(&self) -> bool {
		*self == Self::default()
	}
}

impl DbConfig {
	/// The package that declares the tables.
	pub fn package(&self, app: &AppConfig) -> String {
		self.package
			.clone()
			.unwrap_or_else(|| format!("{}_db", app.name.replace('-', "_")))
	}
}

/// Sign-in, through `leptoskit::auth`. Secrets are never written here:
/// each one is named by the environment variable that holds it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct AuthConfig {
	/// The app's name, as emails say it. Defaults to `app.name`.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub app_name: Option<String>,
	/// The site's origin, such as `https://myapp.com`. State-changing
	/// requests from anywhere else are refused. Only `localhost` may use
	/// plain `http`.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub origin: Option<String>,
	/// The environment variable holding the server's keys.
	pub keys_env: String,
	/// The header a proxy in front of the server puts the client's IP
	/// address in, such as `fly-client-ip`.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub client_ip_header: Option<String>,
	/// The edge network in front of the server whose headers say roughly
	/// where each request came from, for the list of devices. Only name one
	/// that always sets them.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub location_headers: Option<AuthLocationHeaders>,
	/// Whether a sign-in from a device the account hasn't used, on a
	/// network it hasn't used, emails the account. On by default.
	pub new_sign_in_email: bool,
	/// Whether people may delete their own account, from the account
	/// page. On by default, as app stores require; administrators can
	/// delete accounts either way.
	pub account_deletion: bool,
	/// Whether a password manager may save a passkey on its own, right
	/// after someone signs in with a password it filled in. On by default.
	pub automatic_passkeys: bool,
	/// Days a session lasts unused.
	pub idle_days: u32,
	/// Days a session lasts however often it's used.
	pub absolute_days: u32,
	/// Minutes a native app's access token works before it refreshes.
	pub access_minutes: u32,
	/// Who must use two-step verification: `optional` lets people choose,
	/// and `required` asks everyone.
	#[serde(skip_serializing_if = "AuthMfa::is_optional")]
	pub mfa: AuthMfa,
	/// Roles that must use two-step verification even when `mfa` is
	/// `optional`, such as `["Admin"]`. The app says who has which role.
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub required_for: Vec<String>,
	/// Roles whose holders are operators, who may look people's accounts up
	/// and disable, enable, unlock, reset two-step verification, or delete
	/// them, as the admin's Users area does. The app says who has which
	/// role; empty, no one is.
	#[serde(skip_serializing_if = "default_operator_roles")]
	pub operator_roles: Vec<String>,
	/// How email is sent.
	#[serde(skip_serializing_if = "AuthMailConfig::is_default")]
	pub mail: AuthMailConfig,
	/// Third-party sign-in providers, by ID: one of
	/// [`AUTH_PROVIDER_KINDS`], such as `google` or `github`, or your own
	/// name for any OpenID Connect issuer.
	#[serde(skip_serializing_if = "BTreeMap::is_empty")]
	pub providers: BTreeMap<String, AuthProviderConfig>,
	/// Solana wallets, which people link to their account with a signed
	/// message. Needs `leptoskit_auth`'s `solana` feature and an `origin`.
	#[serde(skip_serializing_if = "AuthSolanaConfig::is_default")]
	pub solana: AuthSolanaConfig,
	/// "Sign in with your app": other apps signing people in through this
	/// one, with `leptoskit::idp`.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub idp: Option<AuthIdpConfig>,
	/// Passwords: off unless turned on here. Needs `leptoskit_auth`'s
	/// `password` feature.
	#[serde(skip_serializing_if = "AuthPasswordsConfig::is_default")]
	pub passwords: AuthPasswordsConfig,
	/// A bot check before emailing a code or checking a password, such as
	/// Cloudflare Turnstile. None by default. Needs `leptoskit_auth`'s
	/// `turnstile` feature.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub human_check: Option<AuthHumanCheckConfig>,
	/// Which email addresses may be used: only some domains, never some
	/// others, no throwaway domains, no `+tag` subaddresses. Everything is
	/// allowed by default.
	#[serde(skip_serializing_if = "AuthAddressesConfig::is_default")]
	pub addresses: AuthAddressesConfig,
	/// Organizations: people make them, invite others by email, and give
	/// each member a role. Off unless this table is here. Needs
	/// `leptoskit_auth`'s `organizations` feature.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub organizations: Option<AuthOrganizationsConfig>,
	/// The ways people may sign in, when you'd rather they didn't have all
	/// of them: `email` (emailed codes), `password`, `passkey`, `wallet`,
	/// or a provider as `<kind>:<id>` or just `<id>`, such as
	/// `["oidc:main"]`. Every other way is off: its routes answer 404, and
	/// the sign-in pages see none of it. Leave it out to allow everything.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub methods: Option<Vec<String>>,
}

/// Passwords, as a way to sign in with the account's email address. Off by
/// default: passkeys and emailed codes do the same with less to steal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct AuthPasswordsConfig {
	/// Whether people may set a password and sign in with it.
	#[serde(skip_serializing_if = "std::ops::Not::not")]
	pub enabled: bool,
	/// The fewest characters a password may have: at least 8, at most 64.
	/// The default, 15, is NIST SP 800-63B's for a password that's the only
	/// factor; 8 is enough only where everyone has two-step verification.
	pub min_length: u32,
	/// Whether new passwords are checked against Have I Been Pwned's list
	/// of breached passwords. Off by default, since it's a request to
	/// another service; only the first 5 characters of the password's
	/// SHA-1 hash are sent, never the password.
	#[serde(skip_serializing_if = "std::ops::Not::not")]
	pub breach_check: bool,
	/// Whether a password on a device that hasn't signed in to the account
	/// before also asks for a code emailed to the address, when the account
	/// has no second step. On by default, so a password stolen or reused
	/// elsewhere signs in on no one else's device.
	pub confirm_new_devices: bool,
}

impl Default for AuthPasswordsConfig {
	fn default() -> Self {
		Self {
			enabled: false,
			min_length: 15,
			breach_check: false,
			confirm_new_devices: true,
		}
	}
}

impl AuthPasswordsConfig {
	fn is_default(&self) -> bool {
		*self == Self::default()
	}

	fn problem(&self) -> Option<String> {
		(!(8..=64).contains(&self.min_length))
			.then(|| "auth.passwords.min_length must be between 8 and 64".to_owned())
	}
}

/// Solana wallets. Linking a wallet is always on with the `solana`
/// feature; signing in with one is opt-in, here and for each wallet.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct AuthSolanaConfig {
	/// Whether a wallet may sign in, once its owner turns that on for it.
	/// A wallet signature is one factor, so two-step verification still
	/// applies.
	#[serde(skip_serializing_if = "std::ops::Not::not")]
	pub sign_in: bool,
	/// The cluster messages name, such as `mainnet` (the default),
	/// `devnet`, or `testnet`.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub chain_id: Option<String>,
}

impl AuthSolanaConfig {
	fn is_default(&self) -> bool {
		*self == Self::default()
	}

	fn problem(&self) -> Option<String> {
		let valid = self.chain_id.as_deref().is_none_or(|chain| {
			!chain.is_empty()
				&& chain.len() <= 64
				&& chain
					.bytes()
					.all(|byte| byte.is_ascii_alphanumeric() || b":-_".contains(&byte))
		});

		(!valid).then(|| {
			"auth.solana.chain_id is a cluster name, such as \"mainnet\" or \"devnet\"".to_owned()
		})
	}
}

/// Who must use two-step verification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum AuthMfa {
	/// People choose, and sensitive actions ask for step-up.
	#[default]
	Optional,
	/// Everyone: until they set it up, a session may only do that.
	Required,
}

impl AuthMfa {
	#[allow(
		clippy::trivially_copy_pass_by_ref,
		reason = "serde's skip_serializing_if passes a reference"
	)]
	fn is_optional(&self) -> bool {
		*self == Self::Optional
	}
}

/// The third-party sign-in providers leptoskit has built-in definitions
/// for. Any other provider ID is an OpenID Connect issuer, unless its
/// `kind` names one of these.
pub const AUTH_PROVIDER_KINDS: &[&str] = &[
	"google",
	"apple",
	"microsoft",
	"github",
	"facebook",
	"x",
	"discord",
	"linkedin",
	"gitlab",
	"slack",
	"twitch",
	"spotify",
	"reddit",
	"amazon",
	"dropbox",
	"bitbucket",
	"notion",
	"zoom",
	"tiktok",
	"yahoo",
];

/// A third-party sign-in provider. Its secrets are named by the
/// environment variables that hold them.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct AuthProviderConfig {
	/// What it is: one of [`AUTH_PROVIDER_KINDS`], such as `google`;
	/// `oidc`; or `leptoskit`, another leptoskit app, by its `issuer` alone.
	/// Defaults to the provider's ID when that's a built-in one, and to
	/// `oidc` otherwise.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub kind: Option<String>,
	/// What people see on its button, such as "Company SSO".
	#[serde(skip_serializing_if = "Option::is_none")]
	pub name: Option<String>,
	/// The environment variable holding the OAuth client ID, or Apple's
	/// Services ID.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub client_id_env: Option<String>,
	/// The environment variable holding the client secret. An OpenID Connect
	/// provider without one is a public client. A `leptoskit` provider
	/// takes neither: it names this app by the URL of the metadata document
	/// it serves, which the provider reads (it needs `client_documents` on
	/// there). Register the app there and sign in as `oidc` to use a client
	/// ID instead.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub client_secret_env: Option<String>,
	/// For `oidc` and `leptoskit`: the issuer, whose discovery document
	/// names the endpoints, such as `https://sso.example.com`. For
	/// `gitlab`: a self-managed GitLab's address; defaults to
	/// `https://gitlab.com`.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub issuer: Option<String>,
	/// For `microsoft`: `common`, `organizations`, `consumers`, or a tenant
	/// ID. Defaults to `common`.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub tenant: Option<String>,
	/// For `apple`: the environment variable holding the team ID.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub team_id_env: Option<String>,
	/// For `apple`: the environment variable holding the Sign in with Apple
	/// key's ID.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub key_id_env: Option<String>,
	/// For `apple`: the environment variable holding the key's `.p8`
	/// contents.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub private_key_env: Option<String>,
	/// For `facebook`: the Graph API version, such as `v26.0`. Defaults to
	/// the version leptoskit's definition was last checked against.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub api_version: Option<String>,
	/// The scopes to ask for, instead of the provider's defaults.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub scopes: Option<Vec<String>>,
	/// Keeps the provider's access and refresh tokens, encrypted with the
	/// server's keys, so the app can call its API on the person's behalf.
	/// Off by default: signing in doesn't need them.
	#[serde(skip_serializing_if = "std::ops::Not::not")]
	pub store_tokens: bool,
	/// Fetches `/userinfo` with the access token after the code exchange,
	/// checks its `sub` against the ID token's, and merges its claims with
	/// the ID token's, with `/userinfo` winning. For a provider that
	/// releases roles or other claims only there, such as signing in
	/// through your own site for an admin app. Off by default.
	#[serde(skip_serializing_if = "std::ops::Not::not")]
	pub userinfo: bool,
	/// Which of its addresses count as the person's own, joining a new
	/// account already confirmed; any other is confirmed with a code first.
	/// Defaults to `authoritative` for Google and Apple, and `never` for
	/// every other provider.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub email_trust: Option<AuthEmailTrust>,
}

/// A bot check, `[auth.human_check]`: proof a person, not a bot, asked
/// for an emailed code or tried a password.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AuthHumanCheckConfig {
	/// Which check: `turnstile`, Cloudflare Turnstile.
	pub kind: AuthHumanCheckKind,
	/// The widget's site key, from the Cloudflare dashboard. It's public:
	/// the browser runs the widget with it.
	pub site_key: String,
	/// The environment variable holding the secret key, which only the
	/// server sees. Defaults to `TURNSTILE_SECRET_KEY`.
	#[serde(default = "AuthHumanCheckConfig::default_secret_env")]
	pub secret_env: String,
	/// Whether requests that say they come from a native app go through
	/// without the check, since native apps can't run the widget. Anyone
	/// can say so, so it lets every client that does through. Off by
	/// default: native apps' emailed codes and passwords then answer
	/// `human_check`, and only the web signs in that way.
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub native_apps: bool,
}

impl AuthHumanCheckConfig {
	fn default_secret_env() -> String {
		"TURNSTILE_SECRET_KEY".to_owned()
	}

	fn problem(&self) -> Option<String> {
		if self.site_key.trim().is_empty() {
			return Some("auth.human_check.site_key must be the widget's site key".to_owned());
		}

		self.secret_env
			.trim()
			.is_empty()
			.then(|| "auth.human_check.secret_env must name an environment variable".to_owned())
	}
}

/// Organizations, `[auth.organizations]`: groups of people sharing the
/// app's things, such as a company's workspace. Every member has a role:
/// `owner` may do everything, `admin` may change the organization and its
/// members, `member` may see who else is there, and `roles` adds the app's
/// own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct AuthOrganizationsConfig {
	/// Whether people may make organizations themselves. Off, only the
	/// app's code makes them.
	pub self_serve: bool,
	/// The most organizations one person may make and own.
	pub max_owned: u32,
	/// Days an invitation's link works.
	pub invitation_days: u32,
	/// The app's page an invitation's link opens, with its token as the
	/// `invitation` parameter. The drop-in screens serve `/join`.
	pub invitation_page: String,
	/// The app's page a setup link for an organization's IT admin opens,
	/// with its token as the `setup` parameter. The drop-in screens serve
	/// `/setup`.
	pub setup_page: String,
	/// The role an invitation gives unless it names another.
	pub default_role: String,
	/// The app's own roles and the permissions each has, such as
	/// `billing = ["billing:manage", "members:read"]`. Naming `admin` or
	/// `member` adds permissions to the built-in role; `owner` already has
	/// every permission.
	#[serde(skip_serializing_if = "BTreeMap::is_empty")]
	pub roles: BTreeMap<String, Vec<String>>,
	/// The DNS-over-HTTPS resolver (RFC 8484) that reads a domain's `TXT`
	/// record when an organization proves it controls the domain:
	/// Cloudflare's by default.
	#[serde(skip_serializing_if = "is_default_resolver")]
	pub dns_resolver: String,
}

impl Default for AuthOrganizationsConfig {
	fn default() -> Self {
		Self {
			self_serve: true,
			max_owned: 10,
			invitation_days: 7,
			invitation_page: "/join".to_owned(),
			setup_page: "/setup".to_owned(),
			default_role: "member".to_owned(),
			roles: BTreeMap::new(),
			dns_resolver: DEFAULT_DNS_RESOLVER.to_owned(),
		}
	}
}

/// The longest an invitation's link may work.
const MAX_INVITATION_DAYS: u32 = 30;

/// Cloudflare's DNS-over-HTTPS resolver.
const DEFAULT_DNS_RESOLVER: &str = "https://cloudflare-dns.com/dns-query";

/// Whether `resolver` is the default one, which needn't be written out.
fn is_default_resolver(resolver: &str) -> bool {
	resolver == DEFAULT_DNS_RESOLVER
}

impl AuthOrganizationsConfig {
	fn problem(&self) -> Option<String> {
		if !(1..=MAX_INVITATION_DAYS).contains(&self.invitation_days) {
			return Some(format!(
				"auth.organizations.invitation_days must be between 1 and {MAX_INVITATION_DAYS}"
			));
		}

		if !self.invitation_page.starts_with('/') || self.invitation_page.starts_with("//") {
			return Some(
				"auth.organizations.invitation_page must be a path on the site, such as \"/join\""
					.to_owned(),
			);
		}

		if !self.setup_page.starts_with('/') || self.setup_page.starts_with("//") {
			return Some(
				"auth.organizations.setup_page must be a path on the site, such as \"/setup\""
					.to_owned(),
			);
		}

		if self.roles.contains_key("setup") {
			return Some(
				"auth.organizations.roles can't name `setup`, which stands for an IT admin with a \
				 setup link"
					.to_owned(),
			);
		}

		if self.roles.contains_key("owner") {
			return Some(
				"auth.organizations.roles can't name `owner`, which has every permission"
					.to_owned(),
			);
		}

		if !self.dns_resolver.starts_with("https://") {
			return Some(
				"auth.organizations.dns_resolver must be a DNS-over-HTTPS address, such as \
				 \"https://cloudflare-dns.com/dns-query\""
					.to_owned(),
			);
		}

		let known =
			|role: &str| matches!(role, "admin" | "member") || self.roles.contains_key(role);

		if !known(&self.default_role) {
			return Some(format!(
				"auth.organizations.default_role `{}` must be admin, member, or one of \
				 auth.organizations.roles",
				self.default_role
			));
		}

		None
	}
}

/// Which email addresses may sign up, be sent codes, and be added to
/// accounts, `[auth.addresses]`. Each entry of `allow` and `block` is a
/// domain such as `example.com`, every domain under one as
/// `*.example.com`, or one address.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct AuthAddressesConfig {
	/// Only these may be used, when any are named.
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub allow: Vec<String>,
	/// These may never be used, even when `allow` names them.
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub block: Vec<String>,
	/// Refuses the throwaway domains of the bundled
	/// disposable-email-domains list.
	#[serde(skip_serializing_if = "std::ops::Not::not")]
	pub block_disposable: bool,
	/// Refuses addresses with a `+tag`, such as `ada+trial2@example.com`.
	#[serde(skip_serializing_if = "std::ops::Not::not")]
	pub block_subaddresses: bool,
}

impl AuthAddressesConfig {
	fn is_default(&self) -> bool {
		*self == Self::default()
	}

	fn problem(&self) -> Option<String> {
		self.allow
			.iter()
			.chain(&self.block)
			.find(|entry| !address_rule(entry))
			.map(|entry| {
				format!(
					"auth.addresses entry `{entry}` must be a domain such as \"example.com\", \
					 \"*.example.com\", or one address"
				)
			})
	}
}

/// Whether `entry` is a domain, `*.` and a domain, or an address.
fn address_rule(entry: &str) -> bool {
	let domain = |text: &str| {
		text.contains('.')
			&& !text.starts_with('.')
			&& !text.ends_with('.')
			&& text
				.chars()
				.all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
	};
	let entry = entry.trim();

	match entry.split_once('@') {
		Some((local, host)) => {
			!local.is_empty() && !local.contains(char::is_whitespace) && domain(host)
		}
		None => domain(entry.strip_prefix("*.").unwrap_or(entry)),
	}
}

/// A bot check leptoskit knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum AuthHumanCheckKind {
	/// [Cloudflare Turnstile](https://developers.cloudflare.com/turnstile/).
	Turnstile,
}

/// An edge network whose headers say roughly where a request came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum AuthLocationHeaders {
	/// Cloudflare's `cf-ipcity` (from its "Add visitor location headers"
	/// managed transform) and `cf-ipcountry`.
	Cloudflare,
	/// Vercel's `x-vercel-ip-city` and `x-vercel-ip-country`.
	Vercel,
	/// Amazon's `cloudfront-viewer-city` and
	/// `cloudfront-viewer-country`, once an origin request policy includes
	/// them.
	Cloudfront,
}

/// Which of a sign-in provider's addresses count as the person's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum AuthEmailTrust {
	/// Only addresses it hosts itself and says it checked: Gmail and Google
	/// Workspace addresses at Google, iCloud and Hide My Email addresses at
	/// Apple. Only `google` and `apple` have this.
	Authoritative,
	/// Any address it says it checked, with its `email_verified` flag (or
	/// Microsoft's `xms_edov`), even one it checked only when the account
	/// was made.
	Verified,
	/// None.
	Never,
}

impl AuthProviderConfig {
	/// What the provider `id` is.
	pub fn kind(&self, id: &str) -> String {
		self.kind.clone().unwrap_or_else(|| {
			if AUTH_PROVIDER_KINDS.contains(&id) {
				id.to_owned()
			} else {
				"oidc".to_owned()
			}
		})
	}

	/// The environment variables it reads, by setting name.
	pub fn env_names(&self) -> Vec<(&'static str, &str)> {
		[
			("client_id_env", &self.client_id_env),
			("client_secret_env", &self.client_secret_env),
			("team_id_env", &self.team_id_env),
			("key_id_env", &self.key_id_env),
			("private_key_env", &self.private_key_env),
		]
		.into_iter()
		.filter_map(|(setting, name)| name.as_deref().map(|name| (setting, name)))
		.collect()
	}

	/// Why the provider `id` can't work, if it can't.
	fn problem(&self, id: &str) -> Option<String> {
		let valid_id = !id.is_empty()
			&& id.len() <= 64
			&& id
				.bytes()
				.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');

		if !valid_id {
			return Some(format!(
				"auth.providers.{id}: provider IDs are lowercase letters, digits, and dashes"
			));
		}

		if self.env_names().iter().any(|(_, name)| name.is_empty()) {
			return Some(format!(
				"auth.providers.{id}'s `_env` settings must name environment variables"
			));
		}

		let kind = self.kind(id);
		let missing = |settings: &[(&str, &Option<String>)]| {
			settings
				.iter()
				.find(|(_, value)| value.is_none())
				.map(|(setting, _)| format!("auth.providers.{id} needs `{setting}`"))
		};

		let issuer = self.issuer.as_deref().unwrap_or_default();
		let secure = issuer.starts_with("https://")
			|| ["http://localhost", "http://127.0.0.1"]
				.iter()
				.any(|prefix| issuer.starts_with(prefix));

		if self.issuer.is_some() && !matches!(kind.as_str(), "oidc" | "gitlab" | "leptoskit") {
			return Some(format!(
				"auth.providers.{id}.issuer is only for OpenID Connect providers; add kind = \
				 \"oidc\" to sign in through that issuer instead of the built-in {kind} definition"
			));
		}

		if self.email_trust == Some(AuthEmailTrust::Authoritative)
			&& !matches!(kind.as_str(), "google" | "apple")
		{
			return Some(format!(
				"auth.providers.{id}.email_trust = \"authoritative\" is only for google and \
				 apple, which host the addresses they vouch for; use \"verified\" to believe \
				 {kind}'s flag"
			));
		}

		if self.api_version.is_some() && kind != "facebook" {
			return Some(format!(
				"auth.providers.{id}.api_version is only for facebook"
			));
		}

		if let Some(problem) = match kind.as_str() {
			"apple" => missing(&[
				("client_id_env", &self.client_id_env),
				("team_id_env", &self.team_id_env),
				("key_id_env", &self.key_id_env),
				("private_key_env", &self.private_key_env),
			]),
			"leptoskit" => {
				if !secure {
					return Some(format!(
						"auth.providers.{id}.issuer must be the other app's `https://` address, \
						 such as \"https://myapp.com\""
					));
				}

				[
					("client_id_env", &self.client_id_env),
					("client_secret_env", &self.client_secret_env),
				]
				.iter()
				.find(|(_, value)| value.is_some())
				.map(|(setting, _)| {
					format!(
						"auth.providers.{id} is a `leptoskit` provider, which needs no `{setting}`: \
						 the other app reads this one's metadata document. To sign in as an app \
						 registered there, use kind = \"oidc\""
					)
				})
			}
			"oidc" | "gitlab" => {
				if (kind == "oidc" || self.issuer.is_some()) && !secure {
					return Some(format!(
						"auth.providers.{id}.issuer must be an `https://` URL, such as \
						 \"https://sso.example.com\""
					));
				}

				missing(&[("client_id_env", &self.client_id_env)])
			}
			"facebook" => {
				let version = self.api_version.as_deref().unwrap_or("v1.0");
				let valid = version.strip_prefix('v').is_some_and(|number| {
					number.split_once('.').is_some_and(|(major, minor)| {
						[major, minor].iter().all(|part| {
							!part.is_empty()
								&& part.len() <= 3 && part.bytes().all(|byte| byte.is_ascii_digit())
						})
					})
				});

				if !valid {
					return Some(format!(
						"auth.providers.{id}.api_version is a Graph API version, such as \"v26.0\""
					));
				}

				missing(&[
					("client_id_env", &self.client_id_env),
					("client_secret_env", &self.client_secret_env),
				])
			}

			kind if AUTH_PROVIDER_KINDS.contains(&kind) => missing(&[
				("client_id_env", &self.client_id_env),
				("client_secret_env", &self.client_secret_env),
			]),

			kind => Some(format!(
				"auth.providers.{id}.kind `{kind}` isn't oidc, leptoskit, or a built-in \
				 provider: {}",
				AUTH_PROVIDER_KINDS.join(", ")
			)),
		} {
			return Some(problem);
		}

		if self.userinfo && !matches!(kind.as_str(), "oidc" | "leptoskit") {
			return Some(format!(
				"auth.providers.{id}.userinfo is for OpenID Connect providers: only `oidc` and \
				 `leptoskit` discover a userinfo endpoint here"
			));
		}

		None
	}
}

/// Whether `roles` are the operator roles `[auth]` has by default.
fn default_operator_roles(roles: &[String]) -> bool {
	roles == ["admin"]
}

impl Default for AuthConfig {
	fn default() -> Self {
		Self {
			app_name: None,
			origin: None,
			keys_env: "AUTH_ENCRYPTION_KEYS".to_owned(),
			client_ip_header: None,
			location_headers: None,
			new_sign_in_email: true,
			account_deletion: true,
			automatic_passkeys: true,
			idle_days: 14,
			absolute_days: 90,
			access_minutes: 15,
			mfa: AuthMfa::Optional,
			required_for: Vec::new(),
			operator_roles: vec!["admin".to_owned()],
			mail: AuthMailConfig::default(),
			providers: BTreeMap::new(),
			solana: AuthSolanaConfig::default(),
			idp: None,
			passwords: AuthPasswordsConfig::default(),
			human_check: None,
			addresses: AuthAddressesConfig::default(),
			organizations: None,
			methods: None,
		}
	}
}

/// The longest a native app's access token may last. It's checked on every
/// request, so revoking it is immediate either way; a short life limits what
/// a copy caught in a log or a proxy is worth.
const MAX_ACCESS_MINUTES: u32 = 60;

impl AuthConfig {
	/// Why the configuration can't work, if it can't.
	fn problem(&self) -> Option<String> {
		if let Some(origin) = &self.origin {
			let trimmed = origin.trim_end_matches('/');
			let local = |authority: &&str| {
				let host = authority.split(':').next().unwrap_or_default();
				host == "localhost" || host == "127.0.0.1"
			};
			let authority = trimmed
				.strip_prefix("https://")
				.or_else(|| trimmed.strip_prefix("http://").filter(local));
			let valid = authority.is_some_and(|authority| {
				!authority.is_empty() && !authority.contains(['/', '?', '#'])
			});

			if !valid {
				return Some(format!(
					"auth.origin `{origin}` must be `https://` and a host, such as \
					 \"https://myapp.com\"; only localhost may use `http://`"
				));
			}
		}

		if self.keys_env.is_empty() {
			return Some("auth.keys_env must name an environment variable".to_owned());
		}

		if self.idle_days == 0 || self.idle_days > self.absolute_days {
			return Some(
				"auth.idle_days must be at least 1 and at most auth.absolute_days".to_owned(),
			);
		}

		if !(1..=MAX_ACCESS_MINUTES).contains(&self.access_minutes) {
			return Some(format!(
				"auth.access_minutes must be between 1 and {MAX_ACCESS_MINUTES}"
			));
		}

		if self.required_for.iter().any(String::is_empty) {
			return Some("auth.required_for names roles, which can't be empty".to_owned());
		}

		if self
			.operator_roles
			.iter()
			.any(|role| role.trim().is_empty())
		{
			return Some("auth.operator_roles names roles, which can't be empty".to_owned());
		}

		if let Some(problem) = self
			.providers
			.iter()
			.find_map(|(id, provider)| provider.problem(id))
		{
			return Some(problem);
		}

		if let Some(problem) = self.methods_problem() {
			return Some(problem);
		}

		if let Some(problem) = self.solana.problem() {
			return Some(problem);
		}

		if let Some(problem) = self.passwords.problem() {
			return Some(problem);
		}

		if let Some(problem) = self
			.human_check
			.as_ref()
			.and_then(AuthHumanCheckConfig::problem)
		{
			return Some(problem);
		}

		if let Some(problem) = self.addresses.problem() {
			return Some(problem);
		}

		if let Some(problem) = self
			.organizations
			.as_ref()
			.and_then(AuthOrganizationsConfig::problem)
		{
			return Some(problem);
		}

		self.mail
			.problem()
			.or_else(|| self.idp.as_ref().and_then(AuthIdpConfig::problem))
	}

	/// Why `auth.methods` can't work, if it can't.
	fn methods_problem(&self) -> Option<String> {
		let Some(methods) = &self.methods else {
			return None;
		};

		if methods.is_empty() {
			return Some("auth.methods names at least one way to sign in".to_owned());
		}

		for method in methods {
			let (asked, id) = match method.split_once(':') {
				None if matches!(method.as_str(), "email" | "password" | "passkey" | "wallet") => {
					continue;
				}

				None => (None, method.as_str()),
				Some((asked, id)) => (Some(asked), id),
			};

			let Some(provider) = self.providers.get(id) else {
				return Some(format!(
					"auth.methods names `{method}`, which isn't a way to sign in here: name \
					 email, password, passkey, or wallet, or a provider from auth.providers"
				));
			};
			let kind = provider.kind(id);

			if asked.is_some_and(|asked| asked != kind) {
				return Some(format!(
					"auth.providers.{id} is a `{kind}` provider: name it `{kind}:{id}` or `{id}` \
					 in auth.methods"
				));
			}
		}

		None
	}
}

/// "Sign in with your app", through `leptoskit::idp`: an OAuth 2.1 and
/// OpenID Connect provider, so other apps sign people in with yours. The
/// scopes and claims it offers come from the app's code; this table holds
/// where its pages are and how long its tokens last.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
#[allow(clippy::struct_excessive_bools)]
pub struct AuthIdpConfig {
	/// The issuer other apps discover the provider at, such as
	/// `https://myapp.com`. Defaults to `auth.origin`.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub issuer: Option<String>,
	/// What access tokens name as their audience: your API. Defaults to the
	/// issuer.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub audience: Option<String>,
	/// Other servers it issues tokens for, such as an MCP server: a path on
	/// the issuer's origin, such as `/mcp`, or an https URL. An app that names
	/// one as its `resource` (RFC 8707) gets tokens only that server takes.
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub resources: Vec<String>,
	/// The page signed-out people sign in on before an app may sign them in.
	pub sign_in_page: String,
	/// The page that asks people whether an app may sign them in.
	pub consent_page: String,
	/// Where people go after an app signs them out, when it names nowhere.
	pub signed_out_page: String,
	/// The page where people enter the code a CLI or a TV shows them.
	pub device_page: String,
	/// The environment variable holding an RSA private key, as PEM, for apps
	/// that need RS256 ID tokens. Without it every token is ES256.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub rsa_key_env: Option<String>,
	/// Minutes an access token lasts: revoking one reaches servers that only
	/// check its signature after this long.
	pub access_minutes: u32,
	/// Minutes an ID token lasts.
	pub id_token_minutes: u32,
	/// Days an app stays signed in, however often it refreshes.
	pub refresh_days: u32,
	/// Days a signing key signs before the next one takes over.
	pub signing_key_days: u32,
	/// Lets signed-in people register apps of their own, for third-party
	/// developers.
	pub developer_portal: bool,
	/// The most apps one person may register in the developer portal.
	pub apps_per_person: u32,
	/// Takes DPoP proofs (RFC 9449), so apps can bind their tokens to a key
	/// they hold, and a stolen token is useless without it.
	pub dpop: bool,
	/// Lets apps register themselves at `/oauth/register` (RFC 7591), and
	/// manage their registration with the token they get (RFC 7592).
	pub dynamic_registration: bool,
	/// The environment variable holding the initial access token apps must
	/// send to register, at least 32 characters. Without it, anyone may
	/// register, at most 10 apps an hour from one address.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub registration_token_env: Option<String>,
	/// Lets apps name themselves by the URL of a metadata document that
	/// describes them, as MCP clients do, instead of registering first
	/// (Client ID Metadata Documents).
	pub client_documents: bool,
	/// The hosts those documents may be on, such as `claude.ai`, or
	/// `*.example.com` for every host under a domain. Any host when empty.
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub client_document_hosts: Vec<String>,
	/// Additional custom URL schemes allowed for desktop OAuth redirect URIs,
	/// beyond the built-in editor schemes (`cursor`, `vscode`,
	/// `vscode-insiders`, `windsurf`) and RFC 8252 reverse-domain schemes.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub redirect_schemes: Vec<String>,
	/// Number of trusted reverse-proxy hops in front of `/oauth/*` when reading
	/// client IPs from `X-Forwarded-For` for per-IP OAuth rate limits. `0`
	/// (the default) uses `Auth`'s configured IP resolution / peer address.
	#[serde(default, skip_serializing_if = "is_zero_u8")]
	pub trusted_proxy_hops: u8,
	/// Enforces per-IP OAuth endpoint rate limits (`60/m` register, `30/m`
	/// authorize, `600/m` token, `120/m` revoke). Defaults to `true`.
	#[serde(default = "default_true", skip_serializing_if = "is_true")]
	pub oauth_rate_limits: bool,
	/// Allows confidential clients whose registered redirect URIs are all
	/// Google's `oauth-redirect*.googleusercontent.com` to keep a single
	/// non-rotating refresh token, as Gemini Connected Apps requires. Public
	/// and CIMD clients always rotate. Defaults to `true`.
	#[serde(default = "default_true", skip_serializing_if = "is_true")]
	pub gemini_non_rotating_refresh: bool,
}

impl Default for AuthIdpConfig {
	fn default() -> Self {
		Self {
			issuer: None,
			audience: None,
			resources: Vec::new(),
			sign_in_page: "/sign-in".to_owned(),
			consent_page: "/consent".to_owned(),
			signed_out_page: "/".to_owned(),
			device_page: "/device".to_owned(),
			rsa_key_env: None,
			access_minutes: 10,
			id_token_minutes: 10,
			refresh_days: 90,
			signing_key_days: 30,
			developer_portal: false,
			apps_per_person: 10,
			dpop: false,
			dynamic_registration: false,
			registration_token_env: None,
			client_documents: false,
			client_document_hosts: Vec::new(),
			redirect_schemes: Vec::new(),
			trusted_proxy_hops: 0,
			oauth_rate_limits: true,
			gemini_non_rotating_refresh: true,
		}
	}
}

impl AuthIdpConfig {
	fn problem(&self) -> Option<String> {
		for (name, page) in [
			("sign_in_page", &self.sign_in_page),
			("consent_page", &self.consent_page),
			("signed_out_page", &self.signed_out_page),
			("device_page", &self.device_page),
		] {
			if !page.starts_with('/') || page.starts_with("//") || page.contains('\\') {
				return Some(format!(
					"auth.idp.{name} `{page}` must be a path on this site, such as \"/consent\""
				));
			}
		}

		if self.rsa_key_env.as_ref().is_some_and(String::is_empty) {
			return Some("auth.idp.rsa_key_env must name an environment variable".to_owned());
		}

		match &self.registration_token_env {
			Some(name) if name.is_empty() => {
				return Some(
					"auth.idp.registration_token_env must name an environment variable".to_owned(),
				);
			}

			Some(_) if !self.dynamic_registration => {
				return Some(
					"auth.idp.registration_token_env needs dynamic_registration = true".to_owned(),
				);
			}

			_ => {}
		}

		if !self.client_document_hosts.is_empty() && !self.client_documents {
			return Some("auth.idp.client_document_hosts needs client_documents = true".to_owned());
		}

		let bounds = [
			("access_minutes", self.access_minutes, 60),
			("id_token_minutes", self.id_token_minutes, 24 * 60),
			("refresh_days", self.refresh_days, 400),
			("signing_key_days", self.signing_key_days, 400),
		];

		for (name, value, max) in bounds {
			if !(1..=max).contains(&value) {
				return Some(format!("auth.idp.{name} must be between 1 and {max}"));
			}
		}

		if self.developer_portal && self.apps_per_person == 0 {
			return Some(
				"auth.idp.apps_per_person must be at least 1 with the developer portal on"
					.to_owned(),
			);
		}

		if self.trusted_proxy_hops > 16 {
			return Some("auth.idp.trusted_proxy_hops must be at most 16".to_owned());
		}

		validate_idp_redirect_schemes(&self.redirect_schemes)
	}
}

/// Schemes that can never be added to `auth.idp.redirect_schemes`.
const BLOCKED_REDIRECT_SCHEMES: [&str; 13] = [
	"http",
	"https",
	"javascript",
	"data",
	"file",
	"about",
	"blob",
	"vbscript",
	"intent",
	"ms-settings",
	"tel",
	"mailto",
	"ftp",
];

fn validate_idp_redirect_schemes(schemes: &[String]) -> Option<String> {
	for raw in schemes {
		let scheme = raw.trim().to_ascii_lowercase();
		let mut chars = scheme.chars();
		let valid_syntax = chars.next().is_some_and(|first| first.is_ascii_lowercase())
			&& chars.all(|ch| {
				ch.is_ascii_lowercase() || ch.is_ascii_digit() || matches!(ch, '+' | '-' | '.')
			});

		if !valid_syntax {
			return Some(format!(
				"auth.idp.redirect_schemes `{raw}` must be a valid URL scheme such as \"zed\""
			));
		}

		if BLOCKED_REDIRECT_SCHEMES.contains(&scheme.as_str()) {
			return Some(format!(
				"auth.idp.redirect_schemes `{raw}` is not allowed as a custom redirect scheme"
			));
		}
	}

	None
}

#[allow(
	clippy::trivially_copy_pass_by_ref,
	reason = "serde skip_serializing_if passes a reference"
)]
const fn is_zero_u8(value: &u8) -> bool {
	*value == 0
}

/// How sign-in email is sent: over SMTP, or as a signed webhook to a URL
/// you control. With neither, development keeps email in a mailbox at
/// `/_leptoskit/mail`, and a release build refuses to start.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct AuthMailConfig {
	/// Who email comes from, such as `My App <hello@myapp.com>`.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub from: Option<String>,
	/// The environment variable holding an SMTP URL, such as
	/// `smtps://user:password@smtp.example.com`.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub smtp_url_env: Option<String>,
	/// The environment variable holding the URL that receives each email as
	/// a signed JSON webhook.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub webhook_url_env: Option<String>,
	/// The environment variable holding the webhook's signing secret.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub webhook_secret_env: Option<String>,
}

impl AuthMailConfig {
	fn is_default(&self) -> bool {
		*self == Self::default()
	}

	fn problem(&self) -> Option<String> {
		let names = [
			&self.smtp_url_env,
			&self.webhook_url_env,
			&self.webhook_secret_env,
		];

		if names.into_iter().flatten().any(String::is_empty) {
			return Some("auth.mail's `_env` settings must name environment variables".to_owned());
		}

		match (&self.smtp_url_env, &self.webhook_url_env) {
			(Some(_), Some(_)) => {
				Some("auth.mail sends over SMTP or a webhook, not both".to_owned())
			}

			(Some(_), None) if self.from.is_none() => {
				Some("auth.mail.from is needed to send over SMTP".to_owned())
			}

			(None, Some(_)) if self.webhook_secret_env.is_none() => {
				Some("auth.mail.webhook_secret_env is needed to sign webhooks".to_owned())
			}

			_ => None,
		}
	}
}

/// The SQL dialect a project's migrations are written for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum DbDialect {
	/// PostgreSQL, the default.
	#[default]
	Postgres,
	/// SQLite.
	Sqlite,
}

impl DbDialect {
	/// The dialect's name, as the configuration spells it.
	pub fn as_str(self) -> &'static str {
		match self {
			Self::Postgres => "postgres",
			Self::Sqlite => "sqlite",
		}
	}
}

impl fmt::Display for DbDialect {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(self.as_str())
	}
}

impl std::str::FromStr for DbDialect {
	type Err = ConfigError;

	fn from_str(value: &str) -> Result<Self, Self::Err> {
		match value {
			"postgres" => Ok(Self::Postgres),
			"sqlite" => Ok(Self::Sqlite),
			other => Err(ConfigError::UnknownDbDialect(other.to_owned())),
		}
	}
}

/// Whether `path` is relative and stays inside the project: no root, no
/// `..`, and no `.`.
fn is_inside_project(path: &Path) -> bool {
	path.is_relative()
		&& path.components().next().is_some()
		&& path
			.components()
			.all(|component| matches!(component, std::path::Component::Normal(_)))
}

/// Whether `name` can be a Rust module's name.
fn is_module_name(name: &str) -> bool {
	let mut chars = name.chars();
	chars
		.next()
		.is_some_and(|first| first == '_' || first.is_ascii_alphabetic())
		&& chars.all(|char| char == '_' || char.is_ascii_alphanumeric())
}

/// One activated plugin.
///
/// Names without a `path` resolve against the built-in registry; a `path`
/// points at a plugin crate compiled into the tooling. Leptos plugins —
/// activated as cargo features on the app — are declared with `leptos = true`
/// and forwarded to the app build.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct PluginSpec {
	/// The plugin name.
	pub name: String,
	/// The path to a local plugin crate, when it is not a built-in.
	pub path: Option<PathBuf>,
	/// Whether this is a leptos plugin, activated as an app cargo feature.
	pub leptos: bool,
	/// The executable answering this plugin's hooks, for plugins that are
	/// separate programs. Without it, `leptoskit-plugin-<name>` is looked up
	/// on PATH.
	pub command: Option<String>,
	/// Options passed to the plugin.
	#[cfg_attr(
		feature = "schema",
		schemars(with = "serde_json::Map<String, serde_json::Value>")
	)]
	pub options: toml::Table,
}

/// Keys that moved to another table, as `(table, key, new table)`. A
/// configuration still using the old place gets an error naming the new one
/// instead of a bare "unknown field".
const MOVED_KEYS: &[(&str, &str, &str)] = &[("build", "wasm_opt", "bundle")];

/// The first moved key `raw` still sets in its old table, as
/// `("table.key", "new_table.key")`.
fn moved_key(raw: &str) -> Option<(String, String)> {
	let table = raw.parse::<toml::Table>().ok()?;
	MOVED_KEYS.iter().find_map(|(old, key, new)| {
		table
			.get(*old)
			.and_then(toml::Value::as_table)
			.is_some_and(|old| old.contains_key(*key))
			.then(|| (format!("{old}.{key}"), format!("{new}.{key}")))
	})
}

/// The package id leptoskit derives for an app named `app_name`:
/// `com.leptoskit.<segment>`.
///
/// The segment is the name lowercased with every character outside `a-z` and
/// `0-9` removed, prefixed with `app` when that leaves it empty or starting
/// with a digit, so the id is valid as both an iOS bundle id and an Android
/// package name.
///
/// ```
/// use leptoskit_config::default_package_id;
///
/// assert_eq!(default_package_id("my-app"), "com.leptoskit.myapp");
/// assert_eq!(default_package_id("1app"), "com.leptoskit.app1app");
/// assert_eq!(default_package_id(""), "com.leptoskit.app");
/// ```
pub fn default_package_id(app_name: &str) -> String {
	let mut segment: String = app_name
		.chars()
		.map(|character| character.to_ascii_lowercase())
		.filter(|character| character.is_ascii_lowercase() || character.is_ascii_digit())
		.collect();

	if !segment.starts_with(|character: char| character.is_ascii_lowercase()) {
		segment.insert_str(0, "app");
	}

	format!("com.leptoskit.{segment}")
}

/// A `AB:CD:…` SHA-256 fingerprint's bytes. Colons are optional; case is
/// not significant.
fn certificate_digest(fingerprint: &str) -> Option<[u8; 32]> {
	let hex: Vec<u8> = fingerprint.bytes().filter(|byte| *byte != b':').collect();

	if hex.len() != 64 || !hex.iter().all(u8::is_ascii_hexdigit) {
		return None;
	}

	let mut digest = [0; 32];

	for (byte, pair) in digest.iter_mut().zip(hex.chunks(2)) {
		let pair = std::str::from_utf8(pair).ok()?;
		*byte = u8::from_str_radix(pair, 16).ok()?;
	}

	Some(digest)
}

/// Why `package_id` is not a valid reverse-domain id, if it is not.
fn package_id_problem(package_id: &str) -> Option<&'static str> {
	let segments: Vec<&str> = package_id.split('.').collect();

	if segments.len() < 2 {
		return Some("it needs at least two dot-separated segments");
	}

	for segment in segments {
		let mut characters = segment.chars();

		if !characters
			.next()
			.is_some_and(|first| first.is_ascii_alphabetic())
		{
			return Some("every segment must start with an ASCII letter");
		}

		if !characters.all(|character| character.is_ascii_alphanumeric()) {
			return Some("segments may only contain ASCII letters and digits");
		}
	}

	None
}

impl LeptoskitConfig {
	/// The existing managed application preset, when selected. Graph mode
	/// never falls through to a preset with implicit Postgres or backups.
	#[must_use]
	pub fn managed_infra(&self) -> Option<&infra::ManagedInfraConfig> {
		self.infra.as_ref().and_then(infra::InfraConfig::as_managed)
	}

	/// Explicit graph placement, independent of application build targets.
	#[must_use]
	pub fn graph_infra(&self) -> Option<&deployment::InfraGraph> {
		self.infra.as_ref().and_then(infra::InfraConfig::as_graph)
	}

	/// Mutable graph placement, when graph infrastructure is selected.
	#[must_use]
	pub fn graph_infra_mut(&mut self) -> Option<&mut deployment::InfraGraph> {
		match self.infra.as_mut()? {
			infra::InfraConfig::Graph(value) => Some(value.as_mut()),
			infra::InfraConfig::Managed(_) => None,
		}
	}

	/// The name shown to users: `app.display_name` when set, otherwise `app.name`.
	#[must_use]
	pub fn display_name(&self) -> &str {
		self.app.display_name.as_deref().unwrap_or(&self.app.name)
	}

	/// Loads and validates the configuration for the project rooted at `dir`.
	///
	/// # Errors
	///
	/// Returns an error when the file cannot be read or parsed, or when
	/// [`validate`](Self::validate) rejects it.
	pub fn load_from(dir: &Path) -> Result<Self, ConfigError> {
		let path = dir.join(CONFIG_FILE);
		let raw = std::fs::read_to_string(&path).map_err(|source| ConfigError::Read {
			path: path.clone(),
			source,
		})?;
		Self::from_toml(&raw, dir)
	}

	/// Loads and validates the configuration for the project rooted at `dir`,
	/// selecting an explicit flavor without reading `LEPTOSKIT_FLAVOR`.
	///
	/// # Errors
	///
	/// As [`load_from`](Self::load_from), plus flavor validation errors.
	pub fn load_from_with_flavor(dir: &Path, flavor: Option<&str>) -> Result<Self, ConfigError> {
		let path = dir.join(CONFIG_FILE);
		let raw = std::fs::read_to_string(&path).map_err(|source| ConfigError::Read {
			path: path.clone(),
			source,
		})?;
		Self::from_toml_with_flavor(&raw, dir, flavor)
	}

	/// Parses and validates `leptoskit.toml`'s contents, as if read from the
	/// project rooted at `dir`. A server embeds its configuration with this,
	/// so it needs no file at runtime:
	///
	/// ```ignore
	/// let config = LeptoskitConfig::from_toml(include_str!("../../leptoskit.toml"), Path::new("my_app"))?;
	/// ```
	///
	/// Reads `LEPTOSKIT_FLAVOR` from the environment to select a flavor when
	/// set.
	///
	/// # Errors
	///
	/// As [`load_from`](Self::load_from), except for reading the file.
	pub fn from_toml(raw: &str, dir: &Path) -> Result<Self, ConfigError> {
		let flavor = std::env::var(FLAVOR_ENV)
			.ok()
			.filter(|name| !name.is_empty());
		Self::from_toml_with_flavor(raw, dir, flavor.as_deref())
	}

	/// Parses and validates `leptoskit.toml`'s contents with an explicit flavor
	/// instead of reading `LEPTOSKIT_FLAVOR`.
	///
	/// # Errors
	///
	/// As [`from_toml`](Self::from_toml), plus flavor validation errors.
	pub fn from_toml_with_flavor(
		raw: &str,
		dir: &Path,
		flavor: Option<&str>,
	) -> Result<Self, ConfigError> {
		let path = dir.join(CONFIG_FILE);
		let config: Self = toml::from_str(raw).map_err(|source| match moved_key(raw) {
			Some((from, to)) => ConfigError::MovedKey {
				path: path.clone(),
				from,
				to,
			},
			None => ConfigError::Parse {
				path: path.clone(),
				source,
			},
		})?;

		let config = config.with_defaults_from(dir);
		config.validate()?;
		flavor::resolve_flavors(raw, &config, dir, flavor)
	}

	/// Checks settings that parse but cannot work together.
	///
	/// # Errors
	///
	/// - [`ConfigError::InvalidLaunchScreen`] when `[app.launch_screen]` has a
	///   colour that isn't opaque hex, or an `image_size` outside 16 to 512.
	/// - [`ConfigError::CodePushServerMissing`] when code push is enabled
	///   without a `server`.
	/// - [`ConfigError::InvalidRpcTransport`] when `rpc.transports` or
	///   `rpc.default_transport` names an unknown transport (expected `json` or
	///   `wire`), or `rpc.default_transport` is not listed in `rpc.transports`.
	/// - [`ConfigError::UnknownRpcTarget`] when a `rpc.targets` entry names a
	///   target `leptoskit rpc generate` cannot write.
	/// - [`ConfigError::UnknownRpcScaffold`] when a `rpc.targets` entry names a
	///   scaffold mode other than `create`, `full`, or `files`.
	/// - [`ConfigError::CodePushPublicKeysMissing`] when code push is enabled
	///   without any `public_keys`.
	/// - [`ConfigError::InvalidCodePushPublicKey`] when a public key is not 64
	///   hex characters.
	/// - [`ConfigError::InvalidCodePushProvenance`] when `codepush.provenance`
	///   names a repository that is not a GitHub HTTPS URL, no approvers, an
	///   approver that is malformed, repeated, or also a publisher key, or a
	///   threshold outside 1 to the number of approvers.
	/// - [`ConfigError::InvalidPackageId`] when `native.package_id` is set but
	///   is not a valid reverse-domain id.
	/// - [`ConfigError::InvalidRouterDir`] when `router.dir` is absolute,
	///   empty, leaves the project, or has a name that is not a Rust module
	///   name.
	/// - [`ConfigError::InvalidL10nDir`] when `l10n.dir` is absolute, empty, or
	///   leaves the project.
	/// - [`ConfigError::InvalidL10nOutput`] when `l10n.output` is not a `.rs`
	///   file inside the project with a Rust module name.
	/// - [`ConfigError::InvalidL10nTemplate`] when `l10n.template` is not
	///   shaped like a language tag.
	/// - [`ConfigError::InvalidDbMigrations`] when `db.migrations` is absolute,
	///   empty, or leaves the project.
	/// - [`ConfigError::InvalidDbPackage`] when `db.crate` isn't a package
	///   name.
	/// - [`ConfigError::InvalidDbUrlEnv`] when `db.url_env` is empty.
	/// - [`ConfigError::InvalidAuth`] when `[auth]` names no key variable, has
	///   an origin that isn't `https` (or `http` on localhost), lifetimes out
	///   of order, or both or half of a mailer.
	/// - [`ConfigError::UnselectedPluginOptions`] when native plugin options
	///   name a plugin not granted in `native.plugins`.
	/// - [`ConfigError::InvalidServices`] when a `[services.<name>]` table has
	///   no source or several, a key its source can't use, a route or port that
	///   collides, or a database without the app's `[db]`.
	/// - [`ConfigError::InvalidExtension`] when `[extension]` is missing for
	///   the `extension` platform, has no surface, names a route or match
	///   pattern that can't work, lacks Firefox's add-on ID or the package ID
	///   Safari needs, or is combined with code push.
	/// - [`ConfigError::InvalidCloud`] when `[cloud]` breaks a rule: a scale
	///   out of bounds, sleep that disagrees with `min` or with live queries,
	///   SQLite with more than one replica, settings for a service that is
	///   missing or remote, a bad `url` or domain, or `infra.control_url`
	///   beside it.
	pub fn validate(&self) -> Result<(), ConfigError> {
		self.validate_application()?;

		if self.schema_version != SCHEMA_VERSION {
			return Err(ConfigError::SchemaVersion(self.schema_version));
		}

		self.validate_app()?;
		flavor::validate_env(&self.env)?;

		if self.build.backend == Some(false)
			&& (self.app.render.renders_on_server() || self.serve.probes)
		{
			return Err(ConfigError::InvalidBackend(
				"build.backend = false cannot serve SSR/islands or backend health probes".into(),
			));
		}
		self.validate_codepush()?;
		self.updater
			.validate(self.cloud.as_ref(), &self.app.platforms)?;
		self.validate_native()?;
		self.validate_rpc()?;
		self.cli.validate(&self.app.name)?;

		self.validate_paths()?;

		self.validate_db()?;

		if let Some(problem) = self.infra.as_ref().and_then(infra::InfraConfig::problem) {
			return Err(ConfigError::InvalidInfra(problem));
		}

		if let Some(problem) = self.auth.as_ref().and_then(AuthConfig::problem) {
			return Err(ConfigError::InvalidAuth(problem));
		}

		if let Some(mcp) = &self.mcp {
			if let Some(problem) = mcp.problem() {
				return Err(ConfigError::InvalidMcp(problem));
			}

			if mcp.enabled
				&& mcp.auth.requires_idp()
				&& self
					.auth
					.as_ref()
					.and_then(|auth| auth.idp.as_ref())
					.is_none()
			{
				return Err(ConfigError::InvalidMcp(
					"mcp.auth requires an [auth.idp] table in leptoskit.toml".to_owned(),
				));
			}
		}

		let graph = deployment::compile(self).map_err(ConfigError::InvalidInfra)?;

		if graph.is_none()
			&& let Some(problem) = services::problem(&self.services, self.serve.port)
		{
			return Err(ConfigError::InvalidServices(problem));
		}

		if let Some(problem) = self.theme.as_ref().and_then(ThemeConfig::problem) {
			return Err(ConfigError::InvalidTheme(problem));
		}

		let builds_extension = self.validate_extension()?;

		if let Some(problem) = self.publish_problem(builds_extension) {
			return Err(ConfigError::InvalidPublish(problem));
		}

		if let Some(cloud) = &self.cloud {
			cloud.resolved(self).map_err(ConfigError::InvalidCloud)?;
		}

		if let Some(problem) = self.cms.as_ref().and_then(|cms| cms.problem(self)) {
			return Err(ConfigError::InvalidCms(problem));
		}

		if let Some(problem) = self.verify.as_ref().and_then(VerifyConfig::problem) {
			return Err(ConfigError::InvalidVerify(problem));
		}

		if builds_extension && self.codepush.enabled {
			return Err(ConfigError::InvalidExtension(
				"extension stores forbid code downloaded after review, so code push can't be on \
				 while app.platforms has `extension`"
					.into(),
			));
		}

		Ok(())
	}

	/// Resolves backend presence from the explicit choice and the app's
	/// Cargo binary targets, without inspecting application source text.
	///
	/// # Errors
	/// Returns an error if the configuration requires a backend but the
	/// package named by `app.name` has no binary target.
	pub fn backend_enabled(&self, has_binary: bool) -> Result<bool, ConfigError> {
		let required = self.build.backend == Some(true)
			|| self.app.render.renders_on_server()
			|| self.serve.probes;

		if self.build.backend == Some(false) && required {
			return Err(ConfigError::InvalidBackend(
				"build.backend = false cannot serve SSR/islands or backend health probes".into(),
			));
		}

		if required && !has_binary {
			return Err(ConfigError::InvalidBackend(format!(
				"app.name `{}` must name a package with a backend binary; add src/main.rs or a \
				 [[bin]] target",
				self.server_package()
			)));
		}

		Ok(self.build.backend.unwrap_or(has_binary))
	}

	/// The app's platforms: at least one, no repeats, and a default that's
	/// among them.
	fn validate_app(&self) -> Result<(), ConfigError> {
		if self.app.platforms.is_empty() {
			return Err(ConfigError::NoPlatforms);
		}

		for (index, platform) in self.app.platforms.iter().enumerate() {
			if self.app.platforms[..index].contains(platform) {
				return Err(ConfigError::DuplicatePlatform(*platform));
			}
		}

		flavor::validate_display_name(self.app.display_name.as_deref())?;

		if let Some(problem) = self
			.app
			.launch_screen
			.as_ref()
			.and_then(LaunchScreen::problem)
		{
			return Err(ConfigError::InvalidLaunchScreen(problem));
		}

		if let Some(problem) = self.app.icons.as_ref().and_then(IconsConfig::problem) {
			return Err(ConfigError::InvalidIcons(problem));
		}

		self.ensure_platform_enabled(self.app.default_platform)
	}

	/// Code push's server, signing keys, and provenance policy.
	fn validate_codepush(&self) -> Result<(), ConfigError> {
		// A security policy with a typo is caught even while code push is off.
		if let Some(problem) = self
			.codepush
			.provenance
			.as_ref()
			.and_then(|provenance| provenance.problem(&self.codepush.public_keys))
		{
			return Err(ConfigError::InvalidCodePushProvenance(problem));
		}

		if !self.codepush.enabled {
			return Ok(());
		}

		if self.codepush.server.trim().is_empty() {
			return Err(ConfigError::CodePushServerMissing);
		}

		if self.codepush.public_keys.is_empty() {
			return Err(ConfigError::CodePushPublicKeysMissing);
		}

		if let Some(key) = self
			.codepush
			.public_keys
			.iter()
			.find(|key| !is_public_key(key))
		{
			return Err(ConfigError::InvalidCodePushPublicKey(key.clone()));
		}

		Ok(())
	}

	/// Native settings: plugin options, the menu-bar panel, package id, Apple
	/// team, Android certificates.
	fn validate_native(&self) -> Result<(), ConfigError> {
		let package_id = &self.native.package_id;

		for name in self.native.plugin_options.keys() {
			if !self.native.plugins.contains(name) {
				return Err(ConfigError::UnselectedPluginOptions(name.clone()));
			}
		}

		self.native.validate_requirements()?;
		widgets::validate(&self.native)?;

		if let Some(panel) = &self.native.panel {
			if self.native.mode != application::NativeMode::MenuBar {
				return Err(ConfigError::InvalidPanel(
					"it needs `mode = \"menu-bar\"` under `[native]`",
				));
			}

			if let Some(problem) = panel.problem() {
				return Err(ConfigError::InvalidPanel(problem));
			}
		}

		if !package_id.is_empty()
			&& let Some(reason) = package_id_problem(package_id)
		{
			return Err(ConfigError::InvalidPackageId {
				package_id: package_id.clone(),
				reason,
			});
		}

		if let Some(problem) = self
			.native
			.android
			.firebase
			.as_ref()
			.and_then(FirebaseConfig::problem)
		{
			return Err(ConfigError::InvalidFirebase(problem));
		}

		if let Some(team) = &self.native.apple_team_id
			&& (team.len() != 10
				|| !team
					.bytes()
					.all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit()))
		{
			return Err(ConfigError::InvalidAppleTeamId(team.clone()));
		}

		if let Some(fingerprint) = self
			.native
			.android_certificates
			.iter()
			.find(|fingerprint| certificate_digest(fingerprint).is_none())
		{
			return Err(ConfigError::InvalidAndroidCertificate(fingerprint.clone()));
		}

		Ok(())
	}

	/// RPC targets name a language and scaffold this build knows, and the
	/// wire lists only JSON.
	fn validate_rpc(&self) -> Result<(), ConfigError> {
		if self.rpc.transports.is_empty() {
			return Err(ConfigError::InvalidRpcTransport(
				"rpc.transports must list at least one transport (`json` or `wire`)".into(),
			));
		}

		for transport in &self.rpc.transports {
			if !RPC_TRANSPORTS.contains(&transport.as_str()) {
				return Err(ConfigError::InvalidRpcTransport(format!(
					"unknown rpc transport `{transport}`; supported transports are `json` and `wire`"
				)));
			}
		}

		if !RPC_TRANSPORTS.contains(&self.rpc.default_transport.as_str()) {
			return Err(ConfigError::InvalidRpcTransport(format!(
				"unknown rpc.default_transport `{}`; supported transports are `json` and `wire`",
				self.rpc.default_transport
			)));
		}

		if !self
			.rpc
			.transports
			.iter()
			.any(|transport| transport == &self.rpc.default_transport)
		{
			return Err(ConfigError::InvalidRpcTransport(format!(
				"rpc.default_transport `{}` must be one of rpc.transports",
				self.rpc.default_transport
			)));
		}

		for target in &self.rpc.targets {
			if !RPC_TARGETS.contains(&target.language.as_str()) {
				return Err(ConfigError::UnknownRpcTarget(target.language.clone()));
			}

			if let Some(scaffold) = &target.scaffold
				&& !RPC_SCAFFOLDS.contains(&scaffold.as_str())
			{
				return Err(ConfigError::UnknownRpcScaffold(scaffold.clone()));
			}
		}

		Ok(())
	}

	/// `[router]` and `[l10n]`: each directory and module name inside the
	/// project.
	fn validate_paths(&self) -> Result<(), ConfigError> {
		if let Some(router) = &self.router {
			let dir = &router.dir;
			// The directory's name is also the generated module's name.
			let module_name = dir
				.file_name()
				.and_then(|name| name.to_str())
				.is_some_and(is_module_name);

			if !is_inside_project(dir) || !module_name {
				return Err(ConfigError::InvalidRouterDir(dir.clone()));
			}
		}

		let Some(l10n) = &self.l10n else {
			return Ok(());
		};

		if !is_inside_project(&l10n.dir) {
			return Err(ConfigError::InvalidL10nDir(l10n.dir.clone()));
		}

		let output = &l10n.output;
		let module = output
			.extension()
			.is_some_and(|extension| extension == "rs")
			&& output
				.file_stem()
				.and_then(|stem| stem.to_str())
				.is_some_and(is_module_name);

		if !is_inside_project(output) || !module {
			return Err(ConfigError::InvalidL10nOutput(output.clone()));
		}

		let template = &l10n.template;
		let tag_shaped = !template.is_empty()
			&& template.split('-').all(|subtag| {
				!subtag.is_empty() && subtag.bytes().all(|byte| byte.is_ascii_alphanumeric())
			});

		if !tag_shaped {
			return Err(ConfigError::InvalidL10nTemplate(template.clone()));
		}

		Ok(())
	}

	/// `[db]`: migrations, package, and the URL variable.
	fn validate_db(&self) -> Result<(), ConfigError> {
		let Some(db) = &self.db else {
			return Ok(());
		};

		if !is_inside_project(&db.migrations) {
			return Err(ConfigError::InvalidDbMigrations(db.migrations.clone()));
		}

		if let Some(package) = &db.package {
			let valid = !package.is_empty()
				&& package
					.bytes()
					.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-');

			if !valid {
				return Err(ConfigError::InvalidDbPackage(package.clone()));
			}
		}

		if db.url_env.is_empty() {
			return Err(ConfigError::InvalidDbUrlEnv);
		}

		Ok(())
	}

	/// `[extension]`, when the app builds one. Says whether it does.
	fn validate_extension(&self) -> Result<bool, ConfigError> {
		let builds_extension = self.app.platforms.contains(&Platform::Extension);

		match &self.extension {
			Some(extension) => {
				if let Some(problem) = extension.problem(&self.native.package_id) {
					return Err(ConfigError::InvalidExtension(problem));
				}
			}

			None if builds_extension => {
				return Err(ConfigError::InvalidExtension(
					"app.platforms has `extension`, so add an [extension] table".into(),
				));
			}

			None => {}
		}

		Ok(builds_extension)
	}

	/// The first problem with `[publish]`, given the rest of the app.
	fn publish_problem(&self, builds_extension: bool) -> Option<String> {
		self.publish.problem(&publish::Facts {
			has_extension: builds_extension && self.extension.is_some(),
			has_firefox_id: self
				.extension
				.as_ref()
				.is_some_and(|extension| extension.firefox.is_some()),
			platforms: &self.app.platforms,
			apple_team_id: self.native.apple_team_id.as_deref(),
		})
	}

	/// Require a single application before using its build or host settings.
	/// Graph roots describe independent units and cannot safely inherit a
	/// single application's default Cargo targets or native host generation.
	///
	/// # Errors
	/// Returns [`ConfigError::InvalidInfra`] for a deployment graph root.
	pub fn ensure_application_root(&self) -> Result<(), ConfigError> {
		if self
			.infra
			.as_ref()
			.is_some_and(|infra| infra.as_graph().is_some())
		{
			return Err(ConfigError::InvalidInfra(
				"this command operates on one application, but this is a deployment graph root; \
				 inspect its units with `lk infra graph` or build them with `lk build --unit \
				 <qualified-unit>`; graph dev and release dispatch are not available yet"
					.into(),
			));
		}
		Ok(())
	}

	/// Rejects a build for a destination the project has disabled.
	///
	/// # Errors
	/// Returns [`ConfigError::DisabledPlatform`] when the destination is
	/// absent.
	pub fn ensure_platform_enabled(&self, platform: Platform) -> Result<(), ConfigError> {
		// Legacy aggregate commands remain available to existing projects;
		// their concrete destination is checked by native tooling
		// before compilation.
		if matches!(platform, Platform::Native | Platform::Server)
			|| self.app.platforms.contains(&platform)
		{
			return Ok(());
		}

		Err(ConfigError::DisabledPlatform(platform))
	}

	/// Loads the configuration for the current directory or the nearest
	/// ancestor that has one, returning the project root alongside it.
	pub fn load() -> Result<(Self, PathBuf), ConfigError> {
		let current = Self::find_root()?;
		let config = Self::load_from(&current)?;
		let name = std::env::var("LEPTOSKIT_APP_TARGET").ok();
		let config = config.resolve_target(name.as_deref())?;
		Ok((config, current))
	}

	/// Finds the nearest project root without parsing its configuration, so
	/// migration can repair a configuration the current loader rejects.
	pub fn find_root() -> Result<PathBuf, ConfigError> {
		let mut current = std::env::current_dir().map_err(ConfigError::Io)?;

		loop {
			if current.join(CONFIG_FILE).is_file() {
				return Ok(current);
			}

			if !current.pop() {
				return Err(ConfigError::NotFound);
			}
		}
	}

	/// Serializes back to TOML.
	pub fn to_toml_string(&self) -> Result<String, ConfigError> {
		let body = toml::to_string_pretty(self).map_err(ConfigError::Serialize)?;
		Ok(format!("#:schema {}\n\n{body}", schema_url()))
	}

	/// Fills defaults that depend on the project directory, like the app name.
	fn with_defaults_from(mut self, dir: &Path) -> Self {
		if self.app.name.is_empty() {
			self.app.name = dir
				.file_name()
				.and_then(|name| name.to_str())
				.unwrap_or("leptoskit_app")
				.into();
		}

		if self.native.package_id.is_empty() {
			self.native.package_id = default_package_id(&self.app.name);
		}

		self
	}
}

/// Errors raised while loading configuration.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
	/// A named application target or frontend cannot be resolved.
	#[error("invalid application target: {0}")]
	InvalidApplication(String),
	/// Backend selection conflicts with rendering or Cargo targets.
	#[error("invalid backend configuration: {0}")]
	InvalidBackend(String),
	/// Managed infrastructure settings cannot produce a safe deployment.
	#[error("invalid infrastructure configuration: {0}")]
	InvalidInfra(String),
	/// The configuration needs migration or a newer CLI.
	#[error(
		"unsupported configuration schema_version {0}; this CLI supports {SCHEMA_VERSION}; run \
		 `leptoskit migrate` for older files or upgrade leptoskit for newer files"
	)]
	SchemaVersion(u32),
	/// Native options were supplied without granting the corresponding plugin.
	#[error("native.plugin-options.{0} requires `{0}` in native.plugins")]
	UnselectedPluginOptions(String),
	/// A required/optional native capability or plugin declaration is invalid.
	#[error("invalid native capability requirement: {0}")]
	InvalidNativeRequirement(String),
	/// A widget is malformed, or something it relies on is missing.
	#[error("invalid native.widgets: {0}")]
	InvalidWidgets(String),
	/// No `leptoskit.toml` in this directory or any ancestor.
	#[error("no {CONFIG_FILE} found in this directory or any ancestor")]
	NotFound,
	/// The file could not be read.
	#[error("could not read {path}")]
	Read {
		/// The file that failed to read.
		path: PathBuf,
		/// The underlying IO error.
		source: std::io::Error,
	},
	/// The file could not be parsed.
	#[error("could not parse {path}")]
	Parse {
		/// The file that failed to parse.
		path: PathBuf,
		/// The underlying TOML error.
		source: toml::de::Error,
	},
	/// The file sets a key in the table it moved out of.
	#[error("{from} in {path} has moved to {to}; move it under [{table}]", table = to.split('.').next().unwrap_or_default())]
	MovedKey {
		/// The file that sets the old key.
		path: PathBuf,
		/// The key's old place, such as `build.wasm_opt`.
		from: String,
		/// The key's new place, such as `bundle.wasm_opt`.
		to: String,
	},
	/// The configuration could not be serialized.
	#[error("could not serialize configuration")]
	Serialize(#[source] toml::ser::Error),
	/// An unknown platform was requested.
	#[error(
		"unknown platform `{0}`; expected web, ios, android, macos, windows, linux, harmonyos, \
		 tui, extension, native, or server"
	)]
	UnknownPlatform(String),
	/// An unknown database dialect was requested.
	#[error("unknown database `{0}`; expected postgres or sqlite")]
	UnknownDbDialect(String),
	/// Every application needs at least one destination.
	#[error("app.platforms must enable at least one platform")]
	NoPlatforms,
	/// A destination occurs more than once in the enabled list.
	#[error("app.platforms contains `{0}` more than once")]
	DuplicatePlatform(Platform),
	/// The requested destination is not enabled.
	#[error("platform `{0}` is disabled; add it to app.platforms in leptoskit.toml")]
	DisabledPlatform(Platform),
	/// An unknown optimization level was requested.
	#[error("unknown optimize level `{0}`; expected fast or smallest")]
	UnknownOptimize(String),
	/// An unknown iOS signing style was requested.
	#[error("unknown signing style `{0}`; expected automatic or manual")]
	UnknownSigningStyle(String),
	/// An unknown iOS export method was requested.
	#[error("unknown export method `{0}`; expected app-store-connect, ad-hoc, or development")]
	UnknownExportMethod(String),
	/// Code push is enabled but has no release registry to talk to.
	#[error("codepush.enabled is true but codepush.server is empty; set the release registry URL")]
	CodePushServerMissing,
	/// Code push is enabled but trusts no publisher key, so no release could
	/// ever install.
	#[error(
		"codepush.enabled is true but codepush.public_keys is empty; add the key printed by \
		 `leptoskit codepush keygen`"
	)]
	CodePushPublicKeysMissing,
	/// A `codepush.public_keys` entry is not a hex-encoded ed25519 key.
	#[error("invalid codepush.public_keys entry `{0}`: expected 64 hex characters")]
	InvalidCodePushPublicKey(String),
	/// `codepush.provenance` cannot work as a policy.
	#[error("invalid codepush.provenance: {0}")]
	InvalidCodePushProvenance(String),
	/// `[updater]` can't work as written.
	#[error("invalid [updater]: {0}")]
	InvalidUpdater(String),
	/// `native.package_id` is not a valid reverse-domain id.
	#[error("invalid native.package_id `{package_id}`: {reason}")]
	InvalidPackageId {
		/// The configured id.
		package_id: String,
		/// What is wrong with it.
		reason: &'static str,
	},
	/// `[native.panel]` cannot be used as it is written.
	#[error("invalid native.panel: {0}")]
	InvalidPanel(&'static str),
	/// `[native.android.firebase]` holds a value Firebase never issues.
	#[error("invalid native.android.firebase: {0}")]
	InvalidFirebase(&'static str),
	/// `native.apple_team_id` is not a ten-character Apple team ID.
	#[error("invalid native.apple_team_id `{0}`: expected 10 uppercase letters or digits")]
	InvalidAppleTeamId(String),
	/// A `native.android_certificates` entry is not a SHA-256 fingerprint.
	#[error(
		"invalid native.android_certificates entry `{0}`: expected a SHA-256 fingerprint such as \
		 `AB:CD:…` (32 bytes), as `keytool -list` prints it"
	)]
	InvalidAndroidCertificate(String),
	/// Invalid app CLI settings.
	#[error("invalid cli: {0}")]
	InvalidCli(String),
	/// A `rpc.targets` entry names an unknown target.
	#[error(
		"unknown fns target `{0}`; expected one of typescript, python, go, rust, dart, cli, \
		 openapi"
	)]
	UnknownRpcTarget(String),
	/// `rpc.transports` or `rpc.default_transport` names an unknown or unlisted transport.
	#[error("{0}")]
	InvalidRpcTransport(String),
	/// A `rpc.targets` entry names an unknown scaffold mode.
	#[error("unknown fns scaffold mode `{0}`; expected create, full, or files")]
	UnknownRpcScaffold(String),
	/// `router.dir` does not name a directory inside the project, or its name
	/// cannot be the generated module's name.
	#[error(
		"invalid router.dir `{}`: name a directory inside the project whose name is a Rust \
		 module name, such as \"src/routes\"",
		.0.display()
	)]
	InvalidRouterDir(PathBuf),
	/// `l10n.dir` does not name a directory inside the project.
	#[error(
		"invalid l10n.dir `{}`: name a directory inside the project, such as \"locales\"",
		.0.display()
	)]
	InvalidL10nDir(PathBuf),
	/// `l10n.output` does not name a `.rs` file inside the project whose name
	/// can be a module's.
	#[error(
		"invalid l10n.output `{}`: name a `.rs` file inside the project whose name is a Rust \
		 module name, such as \"src/l10n.rs\"",
		.0.display()
	)]
	InvalidL10nOutput(PathBuf),
	/// `l10n.template` is not shaped like a language tag.
	#[error(
		"invalid l10n.template `{0}`: name the locale of the template file with its language tag, \
		 such as \"en\" or \"pt-BR\""
	)]
	InvalidL10nTemplate(String),
	/// `db.migrations` does not name a directory inside the project.
	#[error(
		"invalid db.migrations `{}`: name a directory inside the project, such as \"migrations\"",
		.0.display()
	)]
	InvalidDbMigrations(PathBuf),
	/// `db.crate` is not a package name.
	#[error(
		"invalid db.crate `{0}`: name the package that declares the tables, such as \"my_app_db\""
	)]
	InvalidDbPackage(String),
	/// `db.url_env` is empty.
	#[error(
		"invalid db.url_env: name the environment variable that holds the database URL, such as \
		 \"DATABASE_URL\""
	)]
	InvalidDbUrlEnv,
	/// `[auth]` can't work as written.
	#[error("invalid [auth]: {0}")]
	InvalidAuth(String),
	/// `[mcp]` can't work as written.
	#[error("invalid [mcp]: {0}")]
	InvalidMcp(String),
	/// `[theme]` can't work as written.
	#[error("invalid [theme]: {0}")]
	InvalidTheme(String),
	/// `[app.launch_screen]` can't work as written.
	#[error("invalid [app.launch_screen]: {0}")]
	InvalidLaunchScreen(String),
	/// `[app.icons]` can't work as written.
	#[error("invalid [app.icons]: {0}")]
	InvalidIcons(String),
	/// `[extension]` can't work as written.
	#[error("invalid [extension]: {0}")]
	InvalidExtension(String),
	/// `[publish]` can't work as written.
	#[error("invalid [publish]: {0}")]
	InvalidPublish(String),
	/// `[cloud]` can't work as written.
	#[error("invalid [cloud]: {0}")]
	InvalidCloud(cloud::CloudError),
	/// `[cms]` can't work as written.
	#[error("invalid [cms]: {0}")]
	InvalidCms(String),
	/// `[verify]` can't work as written.
	#[error("invalid [verify]: {0}")]
	InvalidVerify(String),
	/// A `[services]` table can't work as written.
	#[error("invalid [services]: {0}")]
	InvalidServices(String),
	/// `app.display_name` is blank or multi-line.
	#[error("invalid app.display_name: {0}")]
	InvalidDisplayName(String),
	/// `[env]` has an invalid or reserved key.
	#[error("invalid [env]: {0}")]
	InvalidEnv(String),
	/// A `[flavors.<name>]` table is invalid.
	#[error("invalid flavor `{flavor}`: {reason}")]
	InvalidFlavor {
		/// The flavor name.
		flavor: String,
		/// What is wrong with it.
		reason: String,
	},
	/// The requested flavor is not declared in `[flavors]`.
	#[error("unknown flavor `{flavor}`{}", if available.is_empty() { "; no flavors are declared in leptoskit.toml".to_owned() } else { format!("; declared flavors: {available}") })]
	UnknownFlavor {
		/// The requested flavor name.
		flavor: String,
		/// Comma-separated list of declared flavors.
		available: String,
	},
	/// An IO error.
	#[error("io error")]
	Io(#[from] std::io::Error),
}
