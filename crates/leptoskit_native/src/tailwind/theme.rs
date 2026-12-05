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
	lengths: HashMap<Box<str>, ThemeLength, FastHash>,
	allowed_classes: Vec<Box<str>>,
	allow_unknown_classes: bool,
}

static GLOBAL: LazyLock<RwLock<GlobalTheme>> =
	LazyLock::new(|| RwLock::new(GlobalTheme::default()));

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
	static LENGTHS: RefCell<HashMap<Box<str>, ThemeLength, FastHash>> =
		const { RefCell::new(HashMap::with_hasher(FastHash::new())) };
	#[cfg_attr(target_os = "android", expect(clippy::missing_const_for_thread_local, reason = "Android fallback TLS: rust-clippy#13422"))]
	static ALLOWED_CLASSES: RefCell<Vec<Box<str>>> = const { RefCell::new(Vec::new()) };
	#[cfg_attr(target_os = "android", expect(clippy::missing_const_for_thread_local, reason = "Android fallback TLS: rust-clippy#13422"))]
	static ALLOW_UNKNOWN_CLASSES: Cell<bool> = const { Cell::new(false) };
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
	pub(super) fn generation() -> usize {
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

	/// Records `name` → `length`. `name` may be `--gap` or `gap`.
	pub fn set_length(name: impl AsRef<str>, length: ThemeLength) {
		let name = normalize_name(name.as_ref());
		LENGTHS.with(|lengths| {
			lengths.borrow_mut().insert(name, length);
		});
		bump_generation();
	}

	/// The color for `name`, if one was set. Accepts `--brand` or `brand`.
	#[must_use]
	pub fn color(name: &str) -> Option<Color> {
		let name = normalize_name(name);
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

	/// The length for `name`, if one was set. Accepts `--gap` or `gap`.
	#[must_use]
	pub fn length(name: &str) -> Option<ThemeLength> {
		let name = normalize_name(name);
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
			LENGTHS.with(|lengths| {
				let colors = colors.borrow();
				let lengths = lengths.borrow();
				if colors.is_empty()
					&& lengths.is_empty()
					&& global.colors.is_empty()
					&& global.lengths.is_empty()
				{
					return String::new();
				}

				let mut names: Vec<_> = global
					.colors
					.keys()
					.chain(global.lengths.keys())
					.chain(colors.keys())
					.chain(lengths.keys())
					.cloned()
					.collect();
				names.sort_unstable();
				names.dedup();
				let mut css = String::from(":root{");
				for name in names {
					use std::fmt::Write as _;
					if let Some(color) = colors.get(&name).or_else(|| global.colors.get(&name)) {
						let _ = write!(css, "{name}:#{:08x};", color.0);
					} else if let Some(length) =
						lengths.get(&name).or_else(|| global.lengths.get(&name))
					{
						let _ = write!(css, "{name}:{};", length.css());
					}
				}

				css.push('}');
				css
			})
		})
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
