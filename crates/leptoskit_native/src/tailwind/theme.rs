//! App-supplied CSS custom properties for native resolution.
//!
//! Web keeps `var(--name)` in the stylesheet and lets the browser resolve it.
//! Native hosts have no cascade, so [`Theme`] maps the same names to
//! [`Color`](crate::Color) and length values. Set them before resolving a
//! tree; clear or replace them between tests and screens. Values from
//! `leptoskit.toml`'s `[theme]` table install through [`Theme::install_maps`].

use std::cell::Cell;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::collections::HashMap;
use std::sync::LazyLock;
use std::sync::PoisonError;
use std::sync::RwLock;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

use crate::Color;
use crate::hash::FastHash;

static THEME_GENERATION: AtomicUsize = AtomicUsize::new(1);

fn bump_generation() {
	THEME_GENERATION.fetch_add(1, Ordering::Relaxed);
}

#[derive(Default)]
struct GlobalTheme {
	colors: HashMap<Box<str>, Color, FastHash>,
	dark_colors: HashMap<Box<str>, Color, FastHash>,
	lengths: HashMap<Box<str>, ThemeLength, FastHash>,
	allowed_classes: Vec<Box<str>>,
	allow_unknown_classes: bool,
}

static GLOBAL: LazyLock<RwLock<GlobalTheme>> =
	LazyLock::new(|| RwLock::new(GlobalTheme::default()));

/// Subtree-scoped CSS custom property overrides for [`ThemeScope`](crate::ThemeScope)
/// and [`Theme::with_scope`].
///
/// Overrides cascade to descendants without mutating the thread or global theme:
/// on the web they emit inline CSS custom properties (`--name: value;`), and on
/// native surfaces they resolve via a panic-safe thread-local scope stack.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ThemeOverrides {
	/// Light (and default) color overrides, keyed with leading `--`.
	pub colors: BTreeMap<String, Color>,
	/// Dark-mode color overrides, keyed with leading `--`.
	pub dark_colors: BTreeMap<String, Color>,
	/// Length overrides, keyed with leading `--`.
	pub lengths: BTreeMap<String, ThemeLength>,
}

impl ThemeOverrides {
	/// An empty set of scoped overrides.
	#[must_use]
	pub fn new() -> Self {
		Self::default()
	}

	/// Overrides color token `name` (`--brand` or `brand`) in both light and dark modes.
	#[must_use]
	pub fn color(mut self, name: impl AsRef<str>, color: Color) -> Self {
		let key = normalize_name(name.as_ref());

		if is_valid_css_var_name(&key) {
			self.colors.insert(key.into_string(), color);
		}

		self
	}

	/// Overrides color token `name` with separate `light` and `dark` values.
	#[must_use]
	pub fn semantic_color(mut self, name: impl AsRef<str>, light: Color, dark: Color) -> Self {
		let key = normalize_name(name.as_ref());

		if is_valid_css_var_name(&key) {
			let key = key.into_string();
			self.dark_colors.insert(key.clone(), dark);
			self.colors.insert(key, light);
		}

		self
	}

	/// Overrides length token `name` (`--gap` or `gap`).
	#[must_use]
	pub fn length(mut self, name: impl AsRef<str>, length: ThemeLength) -> Self {
		let key = normalize_name(name.as_ref());

		if is_valid_css_var_name(&key) {
			self.lengths.insert(key.into_string(), length);
		}

		self
	}

	/// Whether no token overrides are present.
	#[must_use]
	pub fn is_empty(&self) -> bool {
		self.colors.is_empty() && self.dark_colors.is_empty() && self.lengths.is_empty()
	}

	/// Encodes these overrides into validated CSS custom property pairs.
	///
	/// Tokens with both a light and a dark value serialize as CSS `light-dark(#light,#dark)`.
	#[must_use]
	pub fn to_css_vars(&self) -> BTreeMap<String, String> {
		let mut vars = BTreeMap::new();

		for (name, &light) in &self.colors {
			if !is_valid_css_var_name(name) {
				continue;
			}

			let value = match self.dark_colors.get(name) {
				Some(&dark) => format!("light-dark(#{:08x},#{:08x})", light.0, dark.0),
				None => format!("#{:08x}", light.0),
			};

			vars.insert(name.clone(), value);
		}

		for (name, &dark) in &self.dark_colors {
			if !self.colors.contains_key(name) && is_valid_css_var_name(name) {
				vars.insert(name.clone(), format!("#{:08x}", dark.0));
			}
		}

		for (name, &length) in &self.lengths {
			if is_valid_css_var_name(name) {
				vars.insert(name.clone(), length.css());
			}
		}

		vars
	}

	/// Parses validated CSS custom property pairs back into typed overrides for native resolution.
	#[must_use]
	pub fn from_css_vars(vars: &BTreeMap<String, String>) -> Self {
		let mut out = Self::new();

		for (name, value) in vars {
			if !is_valid_css_var_name(name) || !is_valid_css_var_value(value) {
				continue;
			}

			let trimmed = value.trim();

			if let Some(inner) = trimmed
				.strip_prefix("light-dark(")
				.and_then(|s| s.strip_suffix(')'))
				&& let Some((light_s, dark_s)) = inner.split_once(',')
				&& let (Ok(light), Ok(dark)) =
					(parse_theme_color(light_s), parse_theme_color(dark_s))
			{
				out.colors.insert(name.clone(), light);
				out.dark_colors.insert(name.clone(), dark);
				continue;
			}

			if let Ok(color) = parse_theme_color(trimmed) {
				out.colors.insert(name.clone(), color);
			} else if let Ok(length) = ThemeLength::parse(trimmed) {
				out.lengths.insert(name.clone(), length);
			}
		}

		out
	}
}

/// Returns `true` when `name` is a safe CSS custom property identifier (`--[A-Za-z0-9_-]+`).
#[must_use]
pub fn is_valid_css_var_name(name: &str) -> bool {
	let Some(rest) = name.strip_prefix("--") else {
		return false;
	};
	!rest.is_empty()
		&& rest
			.bytes()
			.all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Returns `true` when `value` is a safe CSS custom property value free of injection tokens.
#[must_use]
pub fn is_valid_css_var_value(value: &str) -> bool {
	let trimmed = value.trim();

	if trimmed.is_empty()
		|| trimmed.chars().any(|ch| {
			ch.is_control() || matches!(ch, ';' | '{' | '}' | '<' | '>' | '"' | '\'' | '\\')
		}) {
		return false;
	}
	let lower = trimmed.to_ascii_lowercase();
	!lower.contains("url(")
		&& !lower.contains("expression(")
		&& !lower.contains("@import")
		&& !lower.contains("/*")
}

fn matches_pattern(pattern: &str, class: &str) -> bool {
	pattern
		.strip_suffix('*')
		.map_or_else(|| pattern == class, |prefix| class.starts_with(prefix))
}

thread_local! {
	#[cfg_attr(target_os = "android", expect(clippy::missing_const_for_thread_local, reason = "Android fallback TLS: rust-clippy#13422"))]
	static COLORS: RefCell<HashMap<Box<str>, Color, FastHash>> =
		const { RefCell::new(HashMap::with_hasher(FastHash::new())) };
	#[cfg_attr(target_os = "android", expect(clippy::missing_const_for_thread_local, reason = "Android fallback TLS: rust-clippy#13422"))]
	static DARK_COLORS: RefCell<HashMap<Box<str>, Color, FastHash>> =
		const { RefCell::new(HashMap::with_hasher(FastHash::new())) };
	#[cfg_attr(target_os = "android", expect(clippy::missing_const_for_thread_local, reason = "Android fallback TLS: rust-clippy#13422"))]
	static LENGTHS: RefCell<HashMap<Box<str>, ThemeLength, FastHash>> =
		const { RefCell::new(HashMap::with_hasher(FastHash::new())) };
	#[cfg_attr(target_os = "android", expect(clippy::missing_const_for_thread_local, reason = "Android fallback TLS: rust-clippy#13422"))]
	static SCOPES: RefCell<Vec<ThemeOverrides>> = const { RefCell::new(Vec::new()) };
	#[cfg_attr(target_os = "android", expect(clippy::missing_const_for_thread_local, reason = "Android fallback TLS: rust-clippy#13422"))]
	static ALLOWED_CLASSES: RefCell<Vec<Box<str>>> = const { RefCell::new(Vec::new()) };
	#[cfg_attr(target_os = "android", expect(clippy::missing_const_for_thread_local, reason = "Android fallback TLS: rust-clippy#13422"))]
	static ALLOW_UNKNOWN_CLASSES: Cell<bool> = const { Cell::new(false) };
}

struct ScopeGuard;

impl Drop for ScopeGuard {
	fn drop(&mut self) {
		SCOPES.with(|scopes| {
			let _ = scopes.borrow_mut().pop();
		});
	}
}

/// A length token stored in [`Theme`], matching the absolute units the
/// Tailwind compiler accepts in arbitrary values.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ThemeLength {
	/// Logical pixels.
	Px(f32),
	/// Root ems (`1rem` is 16 logical pixels on native).
	Rem(f32),
	/// A fraction of the containing block (`1.0` is 100%).
	Percent(f32),
	/// A fraction of the viewport width.
	Vw(f32),
	/// A fraction of the viewport height.
	Vh(f32),
}

impl ThemeLength {
	/// Parses `16px`, `1rem`, `50%`, `10vw`, or `10vh`.
	pub fn parse(value: &str) -> Result<Self, String> {
		let value = value.trim();
		let (number, unit) = ["rem", "px", "%", "vw", "vh"]
			.into_iter()
			.find_map(|unit| value.strip_suffix(unit).map(|number| (number, unit)))
			.ok_or_else(|| {
				format!("unsupported theme length `{value}`; use px, rem, %, vw, or vh")
			})?;
		let number: f32 = number
			.trim()
			.parse()
			.map_err(|_| format!("invalid number in theme length `{value}`"))?;

		if !number.is_finite() || number.abs() > 1_000_000.0 {
			return Err(format!(
				"theme length `{value}` must be finite with magnitude at most 1000000"
			));
		}
		Ok(match unit {
			"px" => Self::Px(number),
			"rem" => Self::Rem(number),
			"%" => Self::Percent(number / 100.0),
			"vw" => Self::Vw(number),
			"vh" => Self::Vh(number),
			_ => unreachable!("unit matched above"),
		})
	}

	/// CSS length syntax for [`Theme::css`].
	#[must_use]
	pub fn css(self) -> String {
		match self {
			Self::Px(value) => format!("{value}px"),
			Self::Rem(value) => format!("{value}rem"),
			Self::Percent(value) => format!("{}%", f64::from(value) * 100.0),
			Self::Vw(value) => format!("{value}vw"),
			Self::Vh(value) => format!("{value}vh"),
		}
	}
}

/// The process-wide map of CSS custom property names to colors and lengths.
///
/// Names are stored with the leading `--`, matching CSS and `var(--brand)`.
/// [`Theme::css`] emits a `:root` rule the web adapter (or a probe page) can
/// install beside utility sheets.
pub struct Theme;

impl Theme {
	/// Monotonic counter bumped whenever the process-wide theme changes.
	#[doc(hidden)]
	#[must_use]
	pub fn generation() -> usize {
		THEME_GENERATION.load(Ordering::Relaxed)
	}

	/// Records `name` → `color`. `name` may be `--brand` or `brand`; both
	/// store as `--brand`.
	pub fn set_color(name: impl AsRef<str>, color: Color) {
		let name = normalize_name(name.as_ref());
		COLORS.with(|colors| {
			colors.borrow_mut().insert(name, color);
		});
		bump_generation();
	}

	/// Records a semantic light/dark color pair for `name`.
	///
	/// Native resolution picks `dark` when dark mode is active and `light`
	/// otherwise; [`Theme::css`] emits CSS `light-dark(#light,#dark)`.
	pub fn set_semantic_color(name: impl AsRef<str>, light: Color, dark: Color) {
		let name = normalize_name(name.as_ref());
		DARK_COLORS.with(|colors| {
			colors.borrow_mut().insert(name.clone(), dark);
		});
		COLORS.with(|colors| {
			colors.borrow_mut().insert(name, light);
		});
		bump_generation();
	}

	/// Records `name` → `length`. `name` may be `--gap` or `gap`.
	pub fn set_length(name: impl AsRef<str>, length: ThemeLength) {
		let name = normalize_name(name.as_ref());
		LENGTHS.with(|lengths| {
			lengths.borrow_mut().insert(name, length);
		});
		bump_generation();
	}

	/// Runs `f` with `overrides` pushed onto the current thread's scoped theme stack.
	pub fn with_scope<R>(overrides: ThemeOverrides, f: impl FnOnce() -> R) -> R {
		if overrides.is_empty() {
			return f();
		}

		SCOPES.with(|scopes| scopes.borrow_mut().push(overrides));
		let _guard = ScopeGuard;
		f()
	}

	/// Runs `f` with validated CSS custom properties pushed onto the scoped theme stack.
	pub(crate) fn with_css_vars<R>(vars: &BTreeMap<String, String>, f: impl FnOnce() -> R) -> R {
		let overrides = ThemeOverrides::from_css_vars(vars);
		Self::with_scope(overrides, f)
	}

	/// The color for `name` in the requested color scheme (`dark == true` prefers
	/// dark semantic overrides before falling back to the light value).
	#[must_use]
	pub fn color_for_mode(name: &str, dark: bool) -> Option<Color> {
		let name = normalize_name(name);
		let scoped = SCOPES.with(|scopes| {
			let scopes = scopes.borrow();
			for scope in scopes.iter().rev() {
				if dark && let Some(&color) = scope.dark_colors.get(name.as_ref()) {
					return Some(color);
				}
				if let Some(&color) = scope.colors.get(name.as_ref()) {
					return Some(color);
				}
			}

			None
		});

		if scoped.is_some() {
			return scoped;
		}

		if dark {
			if let Some(color) = DARK_COLORS.with(|colors| colors.borrow().get(&name).copied()) {
				return Some(color);
			}

			if let Some(color) = GLOBAL
				.read()
				.unwrap_or_else(PoisonError::into_inner)
				.dark_colors
				.get(&name)
				.copied()
			{
				return Some(color);
			}
		}

		COLORS
			.with(|colors| colors.borrow().get(&name).copied())
			.or_else(|| {
				GLOBAL
					.read()
					.unwrap_or_else(PoisonError::into_inner)
					.colors
					.get(&name)
					.copied()
			})
	}

	/// The color for `name`, if one was set. Accepts `--brand` or `brand`.
	#[must_use]
	pub fn color(name: &str) -> Option<Color> {
		Self::color_for_mode(name, false)
	}

	/// The length for `name`, if one was set. Accepts `--gap` or `gap`.
	#[must_use]
	pub fn length(name: &str) -> Option<ThemeLength> {
		let name = normalize_name(name);
		let scoped = SCOPES.with(|scopes| {
			let scopes = scopes.borrow();
			for scope in scopes.iter().rev() {
				if let Some(&length) = scope.lengths.get(name.as_ref()) {
					return Some(length);
				}
			}

			None
		});

		if scoped.is_some() {
			return scoped;
		}

		LENGTHS
			.with(|lengths| lengths.borrow().get(&name).copied())
			.or_else(|| {
				GLOBAL
					.read()
					.unwrap_or_else(PoisonError::into_inner)
					.lengths
					.get(&name)
					.copied()
			})
	}

	/// Replaces every color with `entries`, leaving lengths alone.
	pub fn replace_colors(entries: impl IntoIterator<Item = (impl AsRef<str>, Color)>) {
		COLORS.with(|colors| {
			let mut colors = colors.borrow_mut();
			colors.clear();
			for (name, color) in entries {
				colors.insert(normalize_name(name.as_ref()), color);
			}
		});
		bump_generation();
	}

	/// Replaces every length with `entries`, leaving colors alone.
	pub fn replace_lengths(entries: impl IntoIterator<Item = (impl AsRef<str>, ThemeLength)>) {
		LENGTHS.with(|lengths| {
			let mut lengths = lengths.borrow_mut();
			lengths.clear();
			for (name, length) in entries {
				lengths.insert(normalize_name(name.as_ref()), length);
			}
		});
		bump_generation();
	}

	/// Allows an external CSS class name or trailing-`*` prefix pattern (for
	/// example `"bg-brand-700"` or `"bg-brand-*"`) to pass through
	/// [`super::Tailwind::parse`] when styled by an app-supplied stylesheet.
	pub fn allow_class(pattern: impl AsRef<str>) {
		let pattern = pattern.as_ref().trim();

		if pattern.is_empty() {
			return;
		}

		ALLOWED_CLASSES.with(|allowed| {
			let mut allowed = allowed.borrow_mut();
			if !allowed.iter().any(|existing| existing.as_ref() == pattern) {
				allowed.push(pattern.into());
			}
		});
		bump_generation();
	}

	/// Adds multiple external CSS class names or trailing-`*` prefix patterns
	/// to the passthrough allow-list.
	pub fn allow_classes(patterns: impl IntoIterator<Item = impl AsRef<str>>) {
		ALLOWED_CLASSES.with(|allowed| {
			let mut allowed = allowed.borrow_mut();
			for pattern in patterns {
				let pattern = pattern.as_ref().trim();
				if !pattern.is_empty()
					&& !allowed.iter().any(|existing| existing.as_ref() == pattern)
				{
					allowed.push(pattern.into());
				}
			}
		});
		bump_generation();
	}

	/// Replaces the external CSS class passthrough allow-list.
	pub fn replace_allowed_classes(patterns: impl IntoIterator<Item = impl AsRef<str>>) {
		ALLOWED_CLASSES.with(|allowed| {
			let mut allowed = allowed.borrow_mut();
			allowed.clear();
			for pattern in patterns {
				let pattern = pattern.as_ref().trim();
				if !pattern.is_empty()
					&& !allowed.iter().any(|existing| existing.as_ref() == pattern)
				{
					allowed.push(pattern.into());
				}
			}
		});
		bump_generation();
	}

	/// Whether `class` matches an entry in the external CSS allow-list.
	#[must_use]
	pub fn is_allowed_class(class: &str) -> bool {
		let local = ALLOWED_CLASSES.with(|allowed| {
			allowed
				.borrow()
				.iter()
				.any(|pattern| matches_pattern(pattern, class))
		});
		local
			|| GLOBAL
				.read()
				.unwrap_or_else(PoisonError::into_inner)
				.allowed_classes
				.iter()
				.any(|pattern| matches_pattern(pattern, class))
	}

	/// Controls whether unrecognized class tokens pass through verbatim into
	/// web `class` attributes instead of returning [`super::ClassError`].
	///
	/// Off by default so typos fail loudly; enable when an app supplies its own
	/// Tailwind `@theme` stylesheet.
	pub fn set_allow_unknown_classes(allow: bool) {
		ALLOW_UNKNOWN_CLASSES.with(|slot| slot.set(allow));
		bump_generation();
	}

	/// Whether unrecognized class tokens currently pass through verbatim.
	#[must_use]
	pub fn allow_unknown_classes() -> bool {
		ALLOW_UNKNOWN_CLASSES.with(Cell::get)
			|| GLOBAL
				.read()
				.unwrap_or_else(PoisonError::into_inner)
				.allow_unknown_classes
	}

	/// Parses color and length maps (as in `leptoskit.toml`'s `[theme]` table)
	/// and replaces the current thread's theme. Color values accept hex (`#rgb`,
	/// `#rgba`, `#rrggbb`, `#rrggbbaa`), `rgb(...)`, `rgba(...)`, `black`,
	/// `white`, and `transparent`. Length values accept `px`, `rem`, `%`,
	/// `vw`, and `vh`.
	///
	/// # Errors
	///
	/// Returns a message naming the first entry that cannot be parsed.
	pub fn install_maps(
		colors: &BTreeMap<String, String>,
		lengths: &BTreeMap<String, String>,
	) -> Result<(), String> {
		let (parsed_colors, parsed_lengths) = parse_maps(colors, lengths)?;
		Self::replace_colors(parsed_colors);
		Self::replace_lengths(parsed_lengths);
		Ok(())
	}

	/// Parses color and length maps and installs them process-wide so every
	/// thread (including native guest worker threads) resolves the same theme.
	///
	/// # Errors
	///
	/// Returns a message naming the first entry that cannot be parsed.
	pub fn install_global_maps(
		colors: &BTreeMap<String, String>,
		lengths: &BTreeMap<String, String>,
	) -> Result<(), String> {
		Self::install_global_config(colors, lengths, &[], false)
	}

	/// Parses color and length maps plus external class allow-list settings and
	/// installs them process-wide across all threads.
	///
	/// # Errors
	///
	/// Returns a message naming the first entry that cannot be parsed.
	pub fn install_global_config(
		colors: &BTreeMap<String, String>,
		lengths: &BTreeMap<String, String>,
		allow_classes: &[String],
		allow_unknown_classes: bool,
	) -> Result<(), String> {
		let (parsed_colors, parsed_lengths) = parse_maps(colors, lengths)?;
		let mut global = GLOBAL.write().unwrap_or_else(PoisonError::into_inner);
		global.colors.clear();

		for (name, color) in parsed_colors {
			global.colors.insert(normalize_name(name), color);
		}

		global.lengths.clear();

		for (name, length) in parsed_lengths {
			global.lengths.insert(normalize_name(name), length);
		}

		global.allowed_classes.clear();

		for pattern in allow_classes {
			let pattern = pattern.trim();

			if !pattern.is_empty()
				&& !global
					.allowed_classes
					.iter()
					.any(|existing| existing.as_ref() == pattern)
			{
				global.allowed_classes.push(pattern.into());
			}
		}

		global.allow_unknown_classes = allow_unknown_classes;
		drop(global);
		bump_generation();
		Ok(())
	}

	/// Parses a `theme.json` manifest (as packaged by native builds from
	/// `[theme]` in `leptoskit.toml`) and installs it process-wide.
	///
	/// # Errors
	///
	/// Returns an error if the JSON is malformed or contains invalid tokens.
	#[cfg(feature = "serde")]
	pub fn install_global_json(manifest: &[u8]) -> Result<(), String> {
		#[derive(serde::Deserialize)]
		struct ThemeManifest {
			#[serde(default)]
			colors: BTreeMap<String, String>,
			#[serde(default)]
			lengths: BTreeMap<String, String>,
			#[serde(default)]
			allow_classes: Vec<String>,
			#[serde(default)]
			allow_unknown_classes: bool,
		}

		let parsed: ThemeManifest = serde_json::from_slice(manifest)
			.map_err(|error| format!("theme.json is not a valid manifest: {error}"))?;
		Self::install_global_config(
			&parsed.colors,
			&parsed.lengths,
			&parsed.allow_classes,
			parsed.allow_unknown_classes,
		)
	}

	/// Removes every color, length, and external class allow-list rule from the
	/// current thread's theme and resets its unknown-class passthrough to `false`.
	pub fn clear() {
		COLORS.with(|colors| colors.borrow_mut().clear());
		DARK_COLORS.with(|colors| colors.borrow_mut().clear());
		LENGTHS.with(|lengths| lengths.borrow_mut().clear());
		ALLOWED_CLASSES.with(|allowed| allowed.borrow_mut().clear());
		ALLOW_UNKNOWN_CLASSES.with(|slot| slot.set(false));
		bump_generation();
	}

	/// Clears the process-wide fallback theme installed by
	/// [`Self::install_global_maps`] or [`Self::install_global_json`].
	pub fn clear_global() {
		let mut global = GLOBAL.write().unwrap_or_else(PoisonError::into_inner);
		global.colors.clear();
		global.dark_colors.clear();
		global.lengths.clear();
		global.allowed_classes.clear();
		global.allow_unknown_classes = false;
		drop(global);
		bump_generation();
	}

	/// A `:root { --name:…; … }` sheet for the current theme, or an empty
	/// string when nothing is set.
	#[must_use]
	pub fn css() -> String {
		let global = GLOBAL.read().unwrap_or_else(PoisonError::into_inner);
		COLORS.with(|colors| {
			DARK_COLORS.with(|dark_colors| {
				LENGTHS.with(|lengths| {
					let colors = colors.borrow();
					let dark_colors = dark_colors.borrow();
					let lengths = lengths.borrow();
					if colors.is_empty()
						&& dark_colors.is_empty()
						&& lengths.is_empty()
						&& global.colors.is_empty()
						&& global.dark_colors.is_empty()
						&& global.lengths.is_empty()
					{
						return String::new();
					}

					let mut names: Vec<_> = global
						.colors
						.keys()
						.chain(global.dark_colors.keys())
						.chain(global.lengths.keys())
						.chain(colors.keys())
						.chain(dark_colors.keys())
						.chain(lengths.keys())
						.cloned()
						.collect();
					names.sort_unstable();
					names.dedup();
					let mut css = String::from(":root{");
					for name in names {
						let light = colors.get(&name).or_else(|| global.colors.get(&name));
						let dark = dark_colors
							.get(&name)
							.or_else(|| global.dark_colors.get(&name));
						let length = lengths.get(&name).or_else(|| global.lengths.get(&name));
						write_css_token(
							&mut css,
							&name,
							light.copied(),
							dark.copied(),
							length.copied(),
						);
					}

					css.push('}');
					css
				})
			})
		})
	}
}

fn write_css_token(
	css: &mut String,
	name: &str,
	light: Option<Color>,
	dark: Option<Color>,
	length: Option<ThemeLength>,
) {
	use std::fmt::Write as _;

	match (light, dark) {
		(Some(light), Some(dark)) => {
			let _ = write!(css, "{name}:light-dark(#{:08x},#{:08x});", light.0, dark.0);
		}
		(Some(color), None) | (None, Some(color)) => {
			let _ = write!(css, "{name}:#{:08x};", color.0);
		}
		(None, None) => {
			if let Some(length) = length {
				let _ = write!(css, "{name}:{};", length.css());
			}
		}
	}
}

type ParsedTokens<'a> = (Vec<(&'a str, Color)>, Vec<(&'a str, ThemeLength)>);

fn parse_maps<'a>(
	colors: &'a BTreeMap<String, String>,
	lengths: &'a BTreeMap<String, String>,
) -> Result<ParsedTokens<'a>, String> {
	let mut parsed_colors = Vec::with_capacity(colors.len());

	for (name, value) in colors {
		let color =
			parse_theme_color(value).map_err(|reason| format!("theme.colors.{name}: {reason}"))?;
		parsed_colors.push((name.as_str(), color));
	}

	let mut parsed_lengths = Vec::with_capacity(lengths.len());

	for (name, value) in lengths {
		let length = ThemeLength::parse(value)
			.map_err(|reason| format!("theme.lengths.{name}: {reason}"))?;
		parsed_lengths.push((name.as_str(), length));
	}

	Ok((parsed_colors, parsed_lengths))
}

fn normalize_name(name: &str) -> Box<str> {
	let name = name.trim();

	if name.starts_with("--") {
		name.into()
	} else {
		format!("--{name}").into()
	}
}

fn parse_theme_color(value: &str) -> Result<Color, String> {
	let value = value.trim();

	match value {
		"transparent" => Ok(Color::rgba(0, 0, 0, 0)),
		"black" => Ok(Color::rgba(0, 0, 0, 255)),
		"white" => Ok(Color::rgba(255, 255, 255, 255)),

		value if value.starts_with('#') => {
			let hex = expand_hex(value);
			Color::hex(&hex).ok_or_else(|| format!("invalid hex color `{value}`"))
		}

		value if is_rgb_function(value) => parse_rgb_color(value),

		value => Err(format!(
			"unsupported color `{value}`; use hex, rgb()/rgba(), black, white, or transparent"
		)),
	}
}

pub(super) fn is_rgb_function(value: &str) -> bool {
	let bytes = value.as_bytes();
	(bytes.len() >= 5 && bytes[..4].eq_ignore_ascii_case(b"rgb("))
		|| (bytes.len() >= 6 && bytes[..5].eq_ignore_ascii_case(b"rgba("))
}

/// Parses CSS `rgb(...)` and `rgba(...)` colors in both legacy comma-separated
/// form (`rgba(13, 148, 136, 0.35)`) and CSS Color 4 space-separated form
/// (`rgb(13 148 136 / 35%)`).
pub(super) fn parse_rgb_color(value: &str) -> Result<Color, String> {
	let trimmed = value.trim();
	let inner = if trimmed.len() >= 5 && trimmed.as_bytes()[..4].eq_ignore_ascii_case(b"rgb(") {
		trimmed[4..].strip_suffix(')')
	} else if trimmed.len() >= 6 && trimmed.as_bytes()[..5].eq_ignore_ascii_case(b"rgba(") {
		trimmed[5..].strip_suffix(')')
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

	let r = parse_rgb_channel(channels[0], value)?;
	let g = parse_rgb_channel(channels[1], value)?;
	let b = parse_rgb_channel(channels[2], value)?;

	let a = match alpha {
		None => 255,
		Some(alpha) => parse_rgb_alpha(alpha, value)?,
	};

	Ok(Color::rgba(r, g, b, a))
}

fn parse_rgb_channel(token: &str, whole: &str) -> Result<u8, String> {
	if let Some(percent) = token.strip_suffix('%') {
		let value: f32 = percent
			.parse()
			.map_err(|_| format!("invalid channel `{token}` in `{whole}`"))?;

		if !value.is_finite() || !(0.0..=100.0).contains(&value) {
			return Err(format!(
				"channel `{token}` in `{whole}` must be between 0% and 100%"
			));
		}

		#[expect(
			clippy::cast_possible_truncation,
			clippy::cast_sign_loss,
			reason = "clamped to 0..=255"
		)]
		return Ok(((value / 100.0) * 255.0).round() as u8);
	}

	let value: f32 = token
		.parse()
		.map_err(|_| format!("invalid channel `{token}` in `{whole}`"))?;

	if !value.is_finite() || !(0.0..=255.0).contains(&value) {
		return Err(format!(
			"channel `{token}` in `{whole}` must be between 0 and 255"
		));
	}

	#[expect(
		clippy::cast_possible_truncation,
		clippy::cast_sign_loss,
		reason = "clamped to 0..=255"
	)]
	Ok(value.round() as u8)
}

fn parse_rgb_alpha(token: &str, whole: &str) -> Result<u8, String> {
	let fraction = if let Some(percent) = token.strip_suffix('%') {
		let value: f32 = percent
			.parse()
			.map_err(|_| format!("invalid alpha `{token}` in `{whole}`"))?;

		if !value.is_finite() || !(0.0..=100.0).contains(&value) {
			return Err(format!(
				"alpha `{token}` in `{whole}` must be between 0% and 100%"
			));
		}

		value / 100.0
	} else {
		let value: f32 = token
			.parse()
			.map_err(|_| format!("invalid alpha `{token}` in `{whole}`"))?;

		if !value.is_finite() || !(0.0..=1.0).contains(&value) {
			return Err(format!(
				"alpha `{token}` in `{whole}` must be between 0 and 1"
			));
		}

		value
	};

	#[expect(
		clippy::cast_possible_truncation,
		clippy::cast_sign_loss,
		reason = "clamped to 0..=255"
	)]
	Ok((fraction * 255.0).round() as u8)
}

fn expand_hex(value: &str) -> String {
	let digits = &value[1..];

	if matches!(digits.len(), 3 | 4) && digits.is_ascii() {
		let mut expanded = String::from("#");

		for digit in digits.chars() {
			use std::fmt::Write as _;
			let _ = write!(expanded, "{digit}{digit}");
		}

		return expanded;
	}

	value.to_owned()
}

#[cfg(test)]
mod tests {
	use std::collections::BTreeMap;

	use super::Theme;
	use super::ThemeLength;
	use crate::Color;

	#[test]
	fn theme_round_trips_and_emits_root_css() {
		Theme::clear();
		Theme::set_color("brand", Color::rgba(0x11, 0x22, 0x33, 0xff));
		Theme::set_length("gap", ThemeLength::Rem(1.0));
		assert_eq!(
			Theme::color("--brand"),
			Some(Color::rgba(0x11, 0x22, 0x33, 0xff))
		);
		assert_eq!(Theme::length("gap"), Some(ThemeLength::Rem(1.0)));
		assert_eq!(Theme::css(), ":root{--brand:#112233ff;--gap:1rem;}");
		Theme::clear();
		assert_eq!(Theme::css(), "");
	}

	#[test]
	fn install_maps_loads_toml_shaped_tokens() {
		Theme::clear();
		let colors = BTreeMap::from([
			("brand".to_owned(), "#aabbcc".to_owned()),
			("ink".to_owned(), "black".to_owned()),
		]);
		let lengths = BTreeMap::from([("gap".to_owned(), "16px".to_owned())]);
		Theme::install_maps(&colors, &lengths).expect("install");
		assert_eq!(
			Theme::color("--brand"),
			Some(Color::rgba(0xaa, 0xbb, 0xcc, 0xff))
		);
		assert_eq!(Theme::color("ink"), Some(Color::rgba(0, 0, 0, 255)));
		assert_eq!(Theme::length("--gap"), Some(ThemeLength::Px(16.0)));
		Theme::clear();
	}
}
