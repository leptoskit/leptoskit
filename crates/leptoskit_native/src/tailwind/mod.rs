//! Built-in, platform-neutral Tailwind CSS utilities.
//!
//! This compiler targets the default Tailwind **4.3** spacing scale (one unit
//! is `0.25rem`), breakpoints, type sizes, radii, and color palette. It parses
//! once into typed declarations; native commits only resolve viewport units
//! and conditions. Native `rem` is 16 logical pixels. [`Tailwind::css`] emits
//! the same declarations for browser rendering without a Node build step.
//!
//! Supported families are flexbox, grid, sizing, spacing, positioning, gaps,
//! aspect ratio, box sizing, and the visual properties in [`NativeProps`],
//! including transforms (`translate-*`, `scale-*`, `rotate-*`), transitions
//! (`transition-*`, `duration-*`, `delay-*`, `ease-*`), and Tailwind's
//! `animate-*` presets, which platforms run on their compositors.
//! Safe-area padding follows the `tailwindcss-safe-area` naming: `pt-safe`
//! (and `p`, `px`, `py`, `pr`, `pb`, `pl`) pads by the host's inset on each
//! edge, and `pt-safe-offset-4` adds a spacing value to it. The web emits
//! `env(safe-area-inset-*)`, which needs `viewport-fit=cover`; native hosts
//! supply [`StyleContext::safe_area`].
//! `sm`/`md`/`lg`/`xl`/`2xl`, their `max-*` counterparts, arbitrary pixel
//! widths (`min-[968px]`, `max-[968px]`), `dark`, `ltr`, `rtl`, `active`,
//! `hover`, `disabled`, `starting` (the look a widget enters from, as CSS
//! `@starting-style`),
//! and trailing `!`
//! (or the older leading `!`) are supported. Dark mode follows the system
//! preference on the web unless the document's root element carries
//! `data-lk-appearance="light"` or `"dark"`, which
//! [`appearance::set`](crate::appearance::set) puts there; native hosts
//! supply [`StyleContext::dark`]. `active`
//! styles an enabled control while it is held down: CSS `:active` on the web,
//! and [`StyleContext::active`] on native, which the surface sets for the
//! control the user is pressing. `hover` styles an element while a mouse
//! pointer rests over it: CSS `:hover` behind `@media (hover:hover)` on the
//! web, and [`StyleContext::hover`] in a macOS, Windows, or Linux window,
//! which the surface sets for the elements under the pointer. Touch screens
//! accept the class and never apply it, so hover may only change colors,
//! opacity, and the cursor: polish, never layout or meaning. `disabled`
//! styles a control that cannot be used right now, and what is inside it, on
//! every platform.
//!
//! `ms`, `me`, `ps`, `pe`, `start`, `end`, `border-s`, `border-e`, and
//! `rounded-s`, `-e`, `-ss`, `-se`, `-es`, `-ee` name the start or the end of
//! a line instead of the left or the right, so one class string mirrors with
//! the element's writing direction. `ltr:` and `rtl:` hold in one direction
//! only, for what does not mirror by itself.
//!
//! `font-[var(--name)]` chooses a family the app declares as
//! `[theme.fonts.name]` in `leptoskit.toml`, on every platform: the web
//! through the generated `@font-face` sheet, native hosts through the
//! [installed fonts](crate::fonts). A variable no installed font declares
//! leaves the inherited family. `font-sans`, `font-serif`, and `font-mono`
//! draw the system face natively, where they mean "no declared family".
//!
//! Some text utilities are web-only polish, accepted everywhere so one class
//! string serves every platform: `tabular-nums` and `normal-nums`; `truncate`
//! (one line with an ellipsis); `tracking-*`; and `cursor-*`. Native text
//! keeps proportional digits, wrapping, and normal spacing, and native hosts
//! draw their own pointer.
//!
//! `sr-only` takes words out of sight and leaves them to screen readers, on
//! every platform; `not-sr-only` shows them again, as in `sr-only
//! md:not-sr-only` for a label that a phone has no room for. Use `hidden` for
//! what nobody should get.
//!
//! Classes have deterministic stylesheet precedence, independent of their
//! input order: base rules precede conditional rules, larger minimum widths
//! override smaller ones, broad spacing precedes axes and individual edges,
//! pressed rules override all of those (as the extra specificity of `:active`
//! does in CSS), disabled rules override those, and important rules win. Conflicting utilities of equal rank
//! use lexical class order. As with Tailwind, avoid specifying competing
//! utilities for the same property and variant. The exact ordering of such
//! conflicts is not a compatibility promise with Tailwind's upstream compiler.
//!
//! This is an explicitly supported subset, not a browser CSS engine. Unknown
//! utilities and variants are errors even when their conditions are inactive.
//! Block/inline/contents flow, fixed/sticky positioning, baseline alignment,
//! overflow on individual axes, other pseudo states, arbitrary selectors and
//! properties, non-color CSS functions (`calc`), deep nested `var()` beyond one
//! fallback level, filters, and shadows are rejected. Text sizes set font
//! size only; `leading-*` and the `text-sm/6` shorthand set line height, and
//! `font-thin` through `font-black` set all nine weights. Colors use
//! the default palette converted to 8-bit sRGB, clipping colors outside its
//! gamut, so native and web use the same color values. Arbitrary color and
//! length values may be `var(--name)` or `var(--name, fallback)` (one nested
//! `var()` fallback, and `/opacity` on color vars): the web keeps the CSS
//! function (or `color-mix` for opacity), and native resolves through
//! [`Theme`]. `[theme]` colors and lengths in `leptoskit.toml` install with
//! [`Theme::install_maps`]. Overflow clipping is supported. The surface
//! lowers `overflow-scroll` containers to native scroll widgets.
//!
//! Numeric inputs and computed fractions have magnitude at most 1,000,000;
//! aspect ratios range from 0.000001 to 1,000,000. Native viewport lengths
//! resolve with wider arithmetic and saturate at one billion logical pixels.
//! Nonfinite viewport dimensions resolve to zero. These bounds keep extreme
//! inputs from introducing infinity into CSS or native layout declarations.
//! Automatic min/max sizing is rejected; `max-w-none` and `max-h-none` remove
//! maximum constraints. Width, height, and flex basis still support `auto`.
//!
//! Defaults and utility semantics are grounded in the official references:
//! <https://tailwindcss.com/docs/theme>,
//! <https://tailwindcss.com/docs/responsive-design>, and
//! <https://tailwindcss.com/docs/styling-with-utility-classes>.

mod declaration;
#[doc(hidden)]
pub mod keyword;
mod motion;
mod palette;
mod theme;
mod utility;
mod value;

use std::cmp::Reverse;
use std::fmt;
use std::fmt::Write;
use std::rc::Rc;
use std::sync::Arc;

use leptoskit_yoga::Direction;
use leptoskit_yoga::Rect;
use leptoskit_yoga::Size;
use leptoskit_yoga::Style;

use self::declaration::AlignField;
use self::declaration::Declaration;
pub use self::theme::Theme;
pub use self::theme::ThemeLength;
pub use self::theme::ThemeOverrides;
pub use self::theme::is_valid_css_var_name;
pub use self::theme::is_valid_css_var_value;
use crate::Color;
use crate::NativeProps;

/// Runtime inputs needed to resolve conditional utilities and viewport units.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct StyleContext {
	/// The viewport size in logical pixels, independent of the containing box.
	pub viewport: Size<f32>,
	/// Whether the platform currently uses a dark appearance.
	pub dark: bool,
	/// The viewport edges covered by system UI, such as a phone's status bar,
	/// display cutout, or home indicator, in logical pixels. `*-safe`
	/// padding resolves against these; windows without such UI leave them
	/// zero. Negative and nonfinite insets resolve to zero.
	pub safe_area: Rect<f32>,
	/// Whether the control being styled is held down, so `active:` utilities
	/// apply, as CSS `:active` does while a button is pressed. Resolving a
	/// whole tree with it set shows every `Button` and `Pressable` pressed;
	/// [`NativeSurface`](crate::NativeSurface) sets it only for the control
	/// the user holds.
	pub active: bool,
	/// Whether a pointer rests over the element being styled, so `hover:`
	/// utilities apply, as CSS `:hover` does. Resolving a whole tree with it
	/// set shows every element hovered;
	/// [`NativeSurface`](crate::NativeSurface) sets it only for the elements
	/// under the pointer.
	pub hover: bool,
	/// The writing direction the element being styled sits in, which an
	/// element that leaves its own at [`Direction::Inherit`] takes. `rtl:`
	/// and `ltr:` utilities and those that name a start or an end, such as
	/// `ms-4`, resolve against the element's own direction. Resolving a whole
	/// tree with it set gives the root that direction, as `dir` on the
	/// `<html>` element does.
	pub direction: Direction,
}

/// The most distinct class strings [`Tailwind::parse`] keeps parsed.
const PARSED_LIMIT: usize = 4096;
/// The longest class string [`Tailwind::parse`] keeps parsed. A native guest
/// controls class strings up to its property limit, so caching any length
/// would let it pin `PARSED_LIMIT` times that much host memory.
const PARSED_MAX_BYTES: usize = 4096;

/// How many bits of a class string's hash pick its set of recent slots.
const RECENT_BITS: u32 = 7;

crate::local::local! {
	/// Parsed class strings.
	static PARSED: std::cell::RefCell<ParsedCache> = std::cell::RefCell::new(ParsedCache::new());
}

/// Parsed class strings, by their exact text, with the recently used ones
/// in front.
///
/// A cached parse inside the native guest's interpreter cost more to find
/// in the map, hashing every byte and probing, than to hand back, so the
/// strings an app keeps passing are first looked for in a small table
/// placed by their length and the bytes at each end, then compared whole.
struct ParsedCache {
	generation: usize,
	by_text: std::collections::HashMap<Rc<str>, Tailwind, crate::hash::FastHash>,
	/// Two slots per set, the newer first, so two strings that land in the
	/// same set both stay.
	recent: [Option<(Rc<str>, Tailwind)>; 2 << RECENT_BITS],
}

impl ParsedCache {
	const fn new() -> Self {
		Self {
			generation: 0,
			by_text: std::collections::HashMap::with_hasher(crate::hash::FastHash::new()),
			recent: [const { None }; 2 << RECENT_BITS],
		}
	}

	fn sync_theme_generation(&mut self) {
		let current = Theme::generation();

		if self.generation != current {
			self.generation = current;
			self.by_text.clear();
			self.recent = [const { None }; 2 << RECENT_BITS];
		}
	}

	fn get(&mut self, classes: &str) -> Option<Tailwind> {
		self.sync_theme_generation();
		let set = recent_set(classes);

		for slot in &self.recent[set..set + 2] {
			if let Some((text, parsed)) = slot
				&& **text == *classes
			{
				return Some(parsed.clone());
			}
		}

		let (text, parsed) = self.by_text.get_key_value(classes)?;
		let parsed = parsed.clone();
		let text = Rc::clone(text);
		self.remember(set, (text, parsed.clone()));
		Some(parsed)
	}

	fn insert(&mut self, classes: &str, parsed: &Tailwind) {
		self.sync_theme_generation();
		// Generated class strings could grow without bound; starting over
		// keeps the cache small, and the next render refills it.
		if self.by_text.len() >= PARSED_LIMIT {
			self.by_text.clear();
		}

		let text: Rc<str> = classes.into();
		self.remember(recent_set(classes), (Rc::clone(&text), parsed.clone()));
		self.by_text.insert(text, parsed.clone());
	}

	/// Makes `entry` the newer of its set's two slots, keeping the one it
	/// displaces as the older.
	fn remember(&mut self, set: usize, entry: (Rc<str>, Tailwind)) {
		let newer = self.recent[set].replace(entry);
		self.recent[set + 1] = newer;
	}
}

/// The first of the two [`ParsedCache::recent`] slots for `classes`, from
/// its length and the bytes at each end: all the hashing a hit needs.
fn recent_set(classes: &str) -> usize {
	let bytes = classes.as_bytes();

	let ends = match (bytes.first_chunk::<4>(), bytes.last_chunk::<4>()) {
		(Some(head), Some(tail)) => {
			u32::from_le_bytes(*head) ^ u32::from_le_bytes(*tail).rotate_left(16)
		}
		_ => bytes
			.iter()
			.fold(0, |word, &byte| word << 8 | u32::from(byte)),
	};

	// Class strings fit in `PARSED_MAX_BYTES` when cached, and a longer one
	// only needs some set.
	#[expect(clippy::cast_possible_truncation, reason = "only mixed into a hash")]
	let mixed = (ends ^ bytes.len() as u32).wrapping_mul(0x9e37_79b9);
	((mixed >> (u32::BITS - RECENT_BITS)) as usize) << 1
}

#[cfg(any(
	test,
	all(target_arch = "wasm32", feature = "guest", not(debug_assertions)),
	all(
		target_arch = "wasm32",
		any(feature = "static-tailwind", leptoskit_static_tailwind),
		not(feature = "guest")
	)
))]
crate::local::local! {
	/// Raw class strings cached by release Wasm guests and static-Tailwind web
	/// builds so repeated renders share one `Arc` and hit `Arc::ptr_eq` without
	/// linking the Tailwind parser.
	static RAW_GUEST: std::cell::RefCell<RawGuestCache> =
		std::cell::RefCell::new(RawGuestCache::new());
}

#[cfg(any(
	test,
	all(target_arch = "wasm32", feature = "guest", not(debug_assertions)),
	all(
		target_arch = "wasm32",
		any(feature = "static-tailwind", leptoskit_static_tailwind),
		not(feature = "guest")
	)
))]
struct RawGuestCache {
	by_text: std::collections::HashMap<Rc<str>, Tailwind, crate::hash::FastHash>,
	recent: [Option<(Rc<str>, Tailwind)>; 2 << RECENT_BITS],
}

#[cfg(any(
	test,
	all(target_arch = "wasm32", feature = "guest", not(debug_assertions)),
	all(
		target_arch = "wasm32",
		any(feature = "static-tailwind", leptoskit_static_tailwind),
		not(feature = "guest")
	)
))]
impl RawGuestCache {
	const fn new() -> Self {
		Self {
			by_text: std::collections::HashMap::with_hasher(crate::hash::FastHash::new()),
			recent: [const { None }; 2 << RECENT_BITS],
		}
	}

	fn get(&mut self, classes: &str) -> Option<Tailwind> {
		let set = recent_set(classes);

		for slot in &self.recent[set..set + 2] {
			if let Some((text, cached)) = slot
				&& **text == *classes
			{
				return Some(cached.clone());
			}
		}

		let (text, cached) = self.by_text.get_key_value(classes)?;
		let cached = cached.clone();
		let text = Rc::clone(text);
		self.remember(set, (text, cached.clone()));
		Some(cached)
	}

	fn insert(&mut self, classes: &str, value: &Tailwind) {
		if self.by_text.len() >= PARSED_LIMIT {
			self.by_text.clear();
		}

		let text: Rc<str> = classes.into();
		self.remember(recent_set(classes), (Rc::clone(&text), value.clone()));
		self.by_text.insert(text, value.clone());
	}

	fn remember(&mut self, set: usize, entry: (Rc<str>, Tailwind)) {
		let newer = self.recent[set].replace(entry);
		self.recent[set + 1] = newer;
	}
}

/// Strips variant prefixes (outside `[...]`) and leading/trailing `!` markers
/// from one Tailwind class token without running the full parser.
#[cfg(any(
	test,
	all(target_arch = "wasm32", feature = "guest", not(debug_assertions)),
	all(
		target_arch = "wasm32",
		any(feature = "static-tailwind", leptoskit_static_tailwind),
		not(feature = "guest")
	)
))]
fn strip_token_utility(token: &str) -> &str {
	let mut bracket = false;
	let mut tail_start = 0;

	for (index, ch) in token.char_indices() {
		match ch {
			'[' => bracket = true,
			']' => bracket = false,
			':' if !bracket => tail_start = index + 1,
			_ => {}
		}
	}

	let utility = &token[tail_start..];
	let utility = utility.strip_prefix('!').unwrap_or(utility);
	utility.strip_suffix('!').unwrap_or(utility)
}

/// Whether any whitespace-separated token is an `overflow*-scroll` utility
/// (with any variant prefix or `!` marker), without running the full parser.
#[cfg(any(
	test,
	all(target_arch = "wasm32", feature = "guest", not(debug_assertions)),
	all(
		target_arch = "wasm32",
		any(feature = "static-tailwind", leptoskit_static_tailwind),
		not(feature = "guest")
	)
))]
fn tokens_may_scroll(classes: &str) -> bool {
	classes.split_whitespace().any(|token| {
		matches!(
			strip_token_utility(token),
			"overflow-scroll" | "overflow-x-scroll" | "overflow-y-scroll"
		)
	})
}

/// Layout container flags (`FLAG_ARRANGES` and `FLAG_ARRANGES_CHILDREN`)
/// computed directly from raw class tokens without running the full parser.
#[cfg(any(
	test,
	all(target_arch = "wasm32", feature = "guest", not(debug_assertions)),
	all(
		target_arch = "wasm32",
		any(feature = "static-tailwind", leptoskit_static_tailwind),
		not(feature = "guest")
	)
))]
fn token_layout_flags(classes: &str) -> u16 {
	let mut flags = 0_u16;

	for token in classes.split_whitespace() {
		let utility = strip_token_utility(token);
		let arranges_children = matches!(
			utility,
			"flex-row"
				| "flex-row-reverse"
				| "flex-col" | "flex-col-reverse"
				| "flex-wrap"
				| "flex-wrap-reverse"
				| "flex-nowrap"
		) || utility.starts_with("gap-")
			|| (utility.starts_with("justify-") && !utility.starts_with("justify-self-"))
			|| utility.starts_with("items-")
			|| utility.starts_with("content-")
			|| utility.starts_with("place-items-")
			|| utility.starts_with("grid-cols-")
			|| utility.starts_with("grid-rows-")
			|| utility.starts_with("auto-cols-")
			|| utility.starts_with("auto-rows-")
			|| utility.starts_with("grid-flow-");

		if arranges_children {
			flags |= FLAG_ARRANGES | FLAG_ARRANGES_CHILDREN;
			break;
		}

		if matches!(utility, "flex" | "grid" | "hidden" | "truncate") {
			flags |= FLAG_ARRANGES;
		}
	}

	flags
}

/// First class token carrying an `active:` variant outside `[...]`, without
/// running the full parser.
#[cfg(any(
	test,
	all(target_arch = "wasm32", feature = "guest", not(debug_assertions)),
	all(
		target_arch = "wasm32",
		any(feature = "static-tailwind", leptoskit_static_tailwind),
		not(feature = "guest")
	)
))]
fn find_active_token(classes: &str) -> Option<&str> {
	classes.split_whitespace().find(|token| {
		let mut bracket = false;
		let mut start = 0;

		for (index, ch) in token.char_indices() {
			match ch {
				'[' => bracket = true,
				']' => bracket = false,
				':' if !bracket => {
					if &token[start..index] == "active" {
						return true;
					}

					start = index + 1;
				}
				_ => {}
			}
		}

		false
	})
}

/// Normalizes whitespace, sorts tokens lexically, and deduplicates them —
/// matching [`Tailwind::parse`] without invoking the utility parser so static
/// web bundles produce identical `class` attributes and `style_scope` hashes
/// for SSR hydration.
#[cfg(any(
	test,
	all(
		target_arch = "wasm32",
		any(feature = "static-tailwind", leptoskit_static_tailwind),
		not(feature = "guest")
	)
))]
fn normalize_raw_classes(classes: &str) -> Box<str> {
	let bytes = classes.as_bytes();
	let mut already_normalized = !bytes.is_empty()
		&& !bytes[0].is_ascii_whitespace()
		&& !bytes[bytes.len() - 1].is_ascii_whitespace()
		&& !bytes.windows(2).any(|w| w[0] == b' ' && w[1] == b' ')
		&& !bytes.iter().any(|&b| b.is_ascii_whitespace() && b != b' ');

	if already_normalized {
		let mut prev: Option<&str> = None;

		for token in classes.split(' ') {
			if let Some(prev) = prev
				&& prev >= token
			{
				already_normalized = false;
				break;
			}
			prev = Some(token);
		}
	}

	if already_normalized {
		return classes.into();
	}

	let mut tokens = classes.split_whitespace().collect::<Vec<_>>();
	insertion_sort_by(&mut tokens, Ord::cmp);
	tokens.dedup();
	tokens.join(" ").into_boxed_str()
}

const FLAG_ACTIVE: u16 = 1 << 0;
const FLAG_STARTING: u16 = 1 << 1;
const FLAG_MAY_SCROLL: u16 = 1 << 2;
const FLAG_VIEWPORT: u16 = 1 << 3;
const FLAG_SAFE_AREA: u16 = 1 << 4;
const FLAG_DARK: u16 = 1 << 5;
const FLAG_ARRANGES: u16 = 1 << 6;
/// Raw class string stored without running the Tailwind parser (native release
/// guests parse on the host; static-Tailwind web builds serve a precompiled
/// stylesheet).
#[cfg(any(
	test,
	all(target_arch = "wasm32", feature = "guest", not(debug_assertions)),
	all(
		target_arch = "wasm32",
		any(feature = "static-tailwind", leptoskit_static_tailwind),
		not(feature = "guest")
	)
))]
const FLAG_RAW: u16 = 1 << 7;
const FLAG_ARRANGES_CHILDREN: u16 = 1 << 8;
const FLAG_HOVER: u16 = 1 << 9;

#[derive(PartialEq)]
struct TailwindInner {
	classes: Box<str>,
	rules: Box<[Rule]>,
	flags: u16,
}

impl fmt::Debug for TailwindInner {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		// Mask out derived cache bits above bit 7 so `Debug` stays stable across
		// internal flag additions (e.g., `FLAG_ARRANGES_CHILDREN`).
		let flags = self.flags & 0xFF;
		formatter
			.debug_struct("TailwindInner")
			.field("classes", &self.classes)
			.field("rules", &self.rules)
			.field("flags", &flags)
			.finish()
	}
}

/// A validated, reusable set of platform-neutral utility declarations.
///
/// Stored as a single optional `Arc` so empty class lists cost one null pointer
/// (no allocations or refcount traffic) and cloning a cached class set bumps
/// one atomic counter instead of two.
#[derive(Debug, Clone, Default)]
pub struct Tailwind(Option<Arc<TailwindInner>>);

impl Tailwind {
	/// Whether this holds no classes.
	#[inline]
	pub(crate) const fn is_empty(&self) -> bool {
		self.0.is_none()
	}

	/// Whether this holds no parsed classes, so dropping it frees nothing.
	#[cfg(any(target_arch = "wasm32", test))]
	pub(crate) const fn owns_nothing(&self) -> bool {
		self.0.is_none()
	}
}

impl PartialEq for Tailwind {
	fn eq(&self, other: &Self) -> bool {
		match (&self.0, &other.0) {
			(None, None) => true,
			(Some(a), Some(b)) => Arc::ptr_eq(a, b) || a == b,
			_ => false,
		}
	}
}

/// Stable insertion sort for short class lists (typically 1–16 utilities).
///
/// Avoids pulling `core::slice::sort::shared::smallsort::small_sort_network`
/// and `quicksort` (~26 KB of Wasm code) into every web and native bundle.
fn insertion_sort_by<T>(slice: &mut [T], mut cmp: impl FnMut(&T, &T) -> std::cmp::Ordering) {
	for i in 1..slice.len() {
		let mut j = i;

		while j > 0 && cmp(&slice[j - 1], &slice[j]).is_gt() {
			slice.swap(j - 1, j);
			j -= 1;
		}
	}
}

/// Why a utility class cannot be compiled on every supported renderer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassError {
	/// The complete class token containing the error.
	pub class: String,
	/// The unsupported syntax or invalid value.
	pub reason: String,
}

impl fmt::Display for ClassError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(
			f,
			"invalid Tailwind class `{}`: {}",
			self.class, self.reason
		)
	}
}

impl std::error::Error for ClassError {}

#[derive(Debug, Clone, PartialEq)]
struct Rule {
	class: String,
	conditions: Conditions,
	important: bool,
	order: u16,
	declarations: Vec<Declaration>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[expect(
	clippy::struct_excessive_bools,
	reason = "each variant is an independent condition a class may combine with the others"
)]
struct Conditions {
	min_width: Option<u16>,
	max_width: Option<u16>,
	dark: bool,
	active: bool,
	/// `hover:`, while a mouse pointer rests over the element.
	hover: bool,
	/// `focus-visible:`, while the element has visible keyboard focus. The web
	/// only: native hosts draw their own focus rings.
	focus_visible: bool,
	/// `disabled:`, while the control the element is, or is in, is disabled.
	disabled: bool,
	/// `starting:`, the look a widget enters from, as CSS
	/// `@starting-style`. It never applies on its own.
	starting: bool,
	/// `ltr:` or `rtl:`, the writing direction the rule holds in.
	direction: Option<Direction>,
}

impl Tailwind {
	/// Compiles and validates every utility, including inactive variants.
	///
	/// Whitespace and duplicate tokens are normalized. Unsupported utilities,
	/// variants, malformed values, and contradictory breakpoint ranges return
	/// an error rather than silently producing a different interface.
	///
	/// # Errors
	///
	/// Returns [`ClassError`] describing the offending class and reason.
	pub fn parse(classes: &str) -> Result<Self, ClassError> {
		if classes.is_empty() {
			return Ok(Self::default());
		}

		// Apps repeat a small set of class strings across many elements and
		// every render; parsing is the costly part, especially inside the
		// native guest's interpreter, so each distinct string parses once.
		if let Some(parsed) = PARSED.with_borrow_mut(|cache| cache.get(classes)) {
			return Ok(parsed);
		}

		let parsed = Self::parse_uncached(classes)?;

		if classes.len() > PARSED_MAX_BYTES {
			return Ok(parsed);
		}

		PARSED.with_borrow_mut(|cache| cache.insert(classes, &parsed));
		Ok(parsed)
	}

	fn parse_uncached(classes: &str) -> Result<Self, ClassError> {
		let mut tokens = classes.split_whitespace().collect::<Vec<_>>();

		if tokens.is_empty() {
			return Ok(Self::default());
		}

		insertion_sort_by(&mut tokens, Ord::cmp);
		tokens.dedup();
		let classes = tokens.join(" ");
		let mut rules = Vec::with_capacity(tokens.len());
		let mut flags = 0_u16;

		for token in tokens {
			let rule = Rule::parse(token).map_err(|reason| ClassError {
				class: token.to_owned(),
				reason,
			})?;

			if rule.conditions.active {
				flags |= FLAG_ACTIVE;
			}

			if rule.conditions.starting {
				flags |= FLAG_STARTING;
			}

			if rule.conditions.hover {
				flags |= FLAG_HOVER;
			}

			if rule.conditions.dark || rule.declarations.iter().any(Declaration::uses_var_color) {
				flags |= FLAG_DARK;
			}

			if rule.conditions.min_width.is_some()
				|| rule.conditions.max_width.is_some()
				|| rule.declarations.iter().any(Declaration::uses_viewport)
			{
				flags |= FLAG_VIEWPORT;
			}

			if rule.declarations.iter().any(Declaration::uses_safe_area) {
				flags |= FLAG_SAFE_AREA;
			}

			if rule.declarations.iter().any(Declaration::arranges) {
				flags |= FLAG_ARRANGES;
			}

			if rule.declarations.iter().any(|declaration| {
				matches!(
					declaration,
					Declaration::FlexDirection(_)
						| Declaration::FlexWrap(_)
						| Declaration::Gap(..)
						| Declaration::Justify(_)
						| Declaration::Align(
							AlignField::Items | AlignField::Content | AlignField::JustifyItems,
							_
						) | Declaration::GridTracks(..)
						| Declaration::GridAutoTrack(..)
						| Declaration::GridAutoFlow(_)
				)
			}) {
				flags |= FLAG_ARRANGES_CHILDREN;
			}

			if rule.declarations.iter().any(|declaration| {
				matches!(
					declaration,
					Declaration::Overflow(leptoskit_yoga::Overflow::Scroll)
						| Declaration::OverflowAxis(_, leptoskit_yoga::Overflow::Scroll)
				)
			}) {
				flags |= FLAG_MAY_SCROLL;
			}

			rules.push(rule);
		}

		insertion_sort_by(&mut rules, |a, b| a.precedence().cmp(&b.precedence()));
		Ok(Self(Some(Arc::new(TailwindInner {
			classes: classes.into(),
			rules: rules.into(),
			flags,
		}))))
	}

	/// Stores a raw class string for release Wasm guests without running the
	/// full Tailwind parser (the native host parses and validates the wire
	/// string on commit).
	#[cfg(any(
		test,
		all(target_arch = "wasm32", feature = "guest", not(debug_assertions))
	))]
	pub(crate) fn from_guest_raw(classes: &str) -> Self {
		Self::from_raw_inner(classes, false)
	}

	/// Stores a normalized raw class string for static-Tailwind `wasm32` web
	/// builds without linking the runtime Tailwind parser.
	#[cfg(any(
		test,
		all(
			target_arch = "wasm32",
			any(feature = "static-tailwind", leptoskit_static_tailwind),
			not(feature = "guest")
		)
	))]
	pub(crate) fn from_static_raw(classes: &str) -> Self {
		Self::from_raw_inner(classes, true)
	}

	#[cfg(any(
		test,
		all(target_arch = "wasm32", feature = "guest", not(debug_assertions)),
		all(
			target_arch = "wasm32",
			any(feature = "static-tailwind", leptoskit_static_tailwind),
			not(feature = "guest")
		)
	))]
	fn from_raw_inner(classes: &str, normalize: bool) -> Self {
		if classes.trim().is_empty() {
			return Self::default();
		}

		if let Some(cached) = RAW_GUEST.with_borrow_mut(|cache| cache.get(classes)) {
			return cached;
		}

		let mut flags = FLAG_RAW | token_layout_flags(classes);

		if tokens_may_scroll(classes) {
			flags |= FLAG_MAY_SCROLL;
		}

		if find_active_token(classes).is_some() {
			flags |= FLAG_ACTIVE;
		}

		if classes.contains("hover:") {
			flags |= FLAG_HOVER;
		}

		#[cfg(any(
			test,
			all(
				target_arch = "wasm32",
				any(feature = "static-tailwind", leptoskit_static_tailwind),
				not(feature = "guest")
			)
		))]
		let stored: Box<str> = if normalize {
			normalize_raw_classes(classes)
		} else {
			classes.into()
		};

		#[cfg(not(any(
			test,
			all(
				target_arch = "wasm32",
				any(feature = "static-tailwind", leptoskit_static_tailwind),
				not(feature = "guest")
			)
		)))]
		let stored: Box<str> = {
			let _ = normalize;
			classes.into()
		};

		let raw = Self(Some(Arc::new(TailwindInner {
			classes: stored,
			rules: Box::default(),
			flags,
		})));

		if classes.len() <= PARSED_MAX_BYTES {
			RAW_GUEST.with_borrow_mut(|cache| cache.insert(classes, &raw));
		}

		raw
	}

	/// The normalized class attribute, with duplicate tokens removed.
	#[inline]
	pub fn classes(&self) -> &str {
		self.0.as_deref().map_or("", |inner| &inner.classes)
	}

	/// Whether any utility arranges the element's children rather than the
	/// element itself: a flex direction or wrap, a gap, justified content,
	/// child or content alignment, or grid tracks and flow.
	#[inline]
	#[must_use]
	pub fn arranges_children(&self) -> bool {
		self.0
			.as_deref()
			.is_some_and(|inner| inner.flags & FLAG_ARRANGES_CHILDREN != 0)
	}

	/// Opaque pointer identity for per-render caching of shared class sets.
	#[doc(hidden)]
	#[inline]
	#[must_use]
	pub fn ptr_id(&self) -> usize {
		self.0
			.as_ref()
			.map_or(0, |inner| Arc::as_ptr(inner) as usize)
	}

	/// Whether two `Tailwind` values point to the exact same parsed class set.
	#[doc(hidden)]
	#[inline]
	#[must_use]
	pub fn same_arc(&self, other: &Self) -> bool {
		match (&self.0, &other.0) {
			(None, None) => true,
			(Some(a), Some(b)) => Arc::ptr_eq(a, b),
			_ => false,
		}
	}

	/// Fast check whether two `Tailwind` sets have the exact same normalized
	/// class string, short-circuiting via `Arc::ptr_eq`.
	#[allow(dead_code)]
	#[inline]
	pub(crate) fn same_classes(&self, other: &Self) -> bool {
		match (&self.0, &other.0) {
			(None, None) => true,
			(Some(a), Some(b)) => Arc::ptr_eq(a, b) || a.classes == b.classes,
			_ => false,
		}
	}

	/// The first class styling the pressed state, which only pressable
	/// controls have.
	#[doc(hidden)]
	#[inline]
	pub fn active_class(&self) -> Option<&str> {
		let inner = self.0.as_deref()?;

		if inner.flags & FLAG_ACTIVE == 0 {
			return None;
		}

		#[cfg(any(
			test,
			all(target_arch = "wasm32", feature = "guest", not(debug_assertions)),
			all(
				target_arch = "wasm32",
				any(feature = "static-tailwind", leptoskit_static_tailwind),
				not(feature = "guest")
			)
		))]
		if inner.flags & FLAG_RAW != 0 {
			return find_active_token(&inner.classes);
		}

		inner
			.rules
			.iter()
			.find(|rule| rule.conditions.active)
			.map(|rule| rule.class.as_str())
	}

	/// Whether any rule, active here or not, lets the element scroll, as
	/// `overflow-scroll` does. Structural contracts prohibit scrollable
	/// descendants of buttons at every breakpoint.
	#[inline]
	#[must_use]
	pub fn may_scroll(&self) -> bool {
		self.0
			.as_deref()
			.is_some_and(|inner| inner.flags & FLAG_MAY_SCROLL != 0)
	}

	/// Whether any rule or length depends on `StyleContext::viewport`.
	#[inline]
	#[cfg_attr(
		all(target_arch = "wasm32", not(feature = "surface")),
		allow(dead_code)
	)]
	pub(crate) fn uses_viewport(&self) -> bool {
		self.0.as_deref().is_some_and(|inner| {
			#[cfg(any(
				test,
				all(target_arch = "wasm32", feature = "guest", not(debug_assertions)),
				all(
					target_arch = "wasm32",
					any(feature = "static-tailwind", leptoskit_static_tailwind),
					not(feature = "guest")
				)
			))]
			if inner.flags & FLAG_RAW != 0 {
				return Self::parse(&inner.classes).is_ok_and(|parsed| parsed.uses_viewport());
			}

			inner.flags & FLAG_VIEWPORT != 0
		})
	}

	/// Whether any declaration depends on `StyleContext::safe_area`.
	#[inline]
	#[cfg_attr(
		all(target_arch = "wasm32", not(feature = "surface")),
		allow(dead_code)
	)]
	pub(crate) fn uses_safe_area(&self) -> bool {
		self.0.as_deref().is_some_and(|inner| {
			#[cfg(any(
				test,
				all(target_arch = "wasm32", feature = "guest", not(debug_assertions)),
				all(
					target_arch = "wasm32",
					any(feature = "static-tailwind", leptoskit_static_tailwind),
					not(feature = "guest")
				)
			))]
			if inner.flags & FLAG_RAW != 0 {
				return Self::parse(&inner.classes).is_ok_and(|parsed| parsed.uses_safe_area());
			}

			inner.flags & FLAG_SAFE_AREA != 0
		})
	}

	/// Whether any rule, at any breakpoint or state, sets how the element
	/// arranges what it holds: its display, or a flex or grid container
	/// property.
	#[inline]
	pub fn arranges(&self) -> bool {
		self.0
			.as_deref()
			.is_some_and(|inner| inner.flags & FLAG_ARRANGES != 0)
	}

	/// Whether any rule styles the element while the pointer rests over it.
	#[doc(hidden)]
	#[inline]
	pub fn uses_hover(&self) -> bool {
		self.0
			.as_deref()
			.is_some_and(|inner| inner.flags & FLAG_HOVER != 0)
	}

	/// Whether any rule depends on `StyleContext::dark`.
	#[inline]
	#[cfg_attr(
		all(target_arch = "wasm32", not(feature = "surface")),
		allow(dead_code)
	)]
	pub(crate) fn uses_dark(&self) -> bool {
		self.0.as_deref().is_some_and(|inner| {
			#[cfg(any(
				test,
				all(target_arch = "wasm32", feature = "guest", not(debug_assertions)),
				all(
					target_arch = "wasm32",
					any(feature = "static-tailwind", leptoskit_static_tailwind),
					not(feature = "guest")
				)
			))]
			if inner.flags & FLAG_RAW != 0 {
				return Self::parse(&inner.classes).is_ok_and(|parsed| parsed.uses_dark());
			}

			inner.flags & FLAG_DARK != 0
		})
	}

	/// Applies active declarations over the supplied base style and props.
	///
	/// Start from the same unmodified base values on each call: rules which
	/// become inactive do not reset declarations from an earlier application.
	pub fn apply(&self, style: &mut Style, props: &mut NativeProps, context: &StyleContext) {
		let Some(inner) = self.0.as_deref() else {
			props.sanitize_motion();

			return;
		};

		#[cfg(any(
			test,
			all(target_arch = "wasm32", feature = "guest", not(debug_assertions)),
			all(
				target_arch = "wasm32",
				any(feature = "static-tailwind", leptoskit_static_tailwind),
				not(feature = "guest")
			)
		))]
		if inner.flags & FLAG_RAW != 0 {
			if let Ok(parsed) = Self::parse(&inner.classes) {
				parsed.apply(style, props, context);
			} else {
				props.sanitize_motion();
			}

			return;
		}

		// A disabled control passes this down to what it holds.
		let disabled = props.enabled == Some(false);

		for rule in &inner.rules {
			if rule.conditions.active(context) && (disabled || !rule.conditions.disabled) {
				for declaration in &rule.declarations {
					declaration.apply(style, props, context);
				}
			}
		}

		// Uniform and per-edge border widths both need a stroke color. Tailwind
		// defaults an unset border color to the current text color (or black).
		if props.border_color.is_none() && props.border_edges().any() {
			props.border_color = Some(props.color.unwrap_or(Color::rgba(0, 0, 0, 255)));
		}

		if inner.flags & FLAG_STARTING != 0 {
			Self::apply_starting(inner, style, props, context);
		}

		props.sanitize_motion();
	}

	/// Turns `starting:` rules into an entering animation, as CSS
	/// `@starting-style` does: the widget enters from the look those rules
	/// describe, for the properties its transition animates, along the
	/// transition's curve. Natively that covers opacity and transforms.
	fn apply_starting(
		inner: &TailwindInner,
		style: &Style,
		props: &mut NativeProps,
		context: &StyleContext,
	) {
		let disabled = props.enabled == Some(false);
		let mut starting = inner
			.rules
			.iter()
			.filter(|rule| {
				rule.conditions.starting
					&& rule.conditions.active_when_starting(context)
					&& (disabled || !rule.conditions.disabled)
			})
			.peekable();

		if starting.peek().is_none() {
			return;
		}

		let Some(transition) = props
			.animation
			.as_ref()
			.and_then(|animation| animation.transition)
		else {
			return;
		};

		let mut from_style = style.clone();
		let mut from = props.clone();

		for rule in starting {
			for declaration in &rule.declarations {
				declaration.apply(&mut from_style, &mut from, context);
			}
		}

		let animates = |property| transition.properties.contains(property);
		let visual = leptoskit_animation::Visual {
			opacity: (animates(leptoskit_animation::Properties::OPACITY)
				&& from.opacity != props.opacity)
				.then(|| from.opacity.unwrap_or(1.0)),
			transform: (animates(leptoskit_animation::Properties::TRANSFORM)
				&& from.transform != props.transform)
				.then(|| from.transform.unwrap_or_default()),
		};

		if !visual.is_empty() {
			props.animation_mut().entering = Some(leptoskit_animation::Presence {
				visual,
				curve: transition.curve,
				delay_ms: transition.delay_ms,
			});
		}
	}

	/// Generates escaped utility selectors and conditional CSS rules.
	///
	/// Relative units stay relative. The caller installs the returned sheet
	/// once per document and applies [`classes`](Self::classes) to its node.
	/// Primitive base styles, including their native flex defaults, belong to
	/// the web adapter rather than this utility stylesheet.
	pub fn css(&self) -> String {
		self.stylesheet(None)
	}

	/// Generates utilities restricted to a trusted CSS selector, such as
	/// `.lk-<hash>`, so independent component styles cannot
	/// conflict.
	///
	/// `scope` is a selector supplied by the web adapter, not a utility value.
	/// It is wrapped in `:where()` to preserve utility specificity.
	pub fn css_scoped(&self, scope: &str) -> String {
		self.stylesheet(Some(scope))
	}

	#[cfg(all(
		target_arch = "wasm32",
		any(feature = "static-tailwind", leptoskit_static_tailwind),
		not(feature = "guest"),
		not(test)
	))]
	#[allow(clippy::unused_self)]
	fn stylesheet(&self, _scope: Option<&str>) -> String {
		String::new()
	}

	#[cfg(not(all(
		target_arch = "wasm32",
		any(feature = "static-tailwind", leptoskit_static_tailwind),
		not(feature = "guest"),
		not(test)
	)))]
	fn stylesheet(&self, scope: Option<&str>) -> String {
		let Some(inner) = self.0.as_deref() else {
			return String::new();
		};

		#[cfg(any(
			test,
			all(target_arch = "wasm32", feature = "guest", not(debug_assertions))
		))]
		if inner.flags & FLAG_RAW != 0 {
			return Self::parse(&inner.classes)
				.map_or_else(|_| String::new(), |parsed| parsed.stylesheet(scope));
		}

		let mut css = String::new();

		for rule in &inner.rules {
			if rule.conditions.dark {
				// The device's dark setting, unless the app chose light...
				css.push_str("@media (prefers-color-scheme:dark){");
				rule.css(
					&mut css,
					scope,
					Some(":where(:root:not([data-lk-appearance=light])) "),
				);
				css.push('}');
				// ...and whenever the app chose dark. `:where` adds no
				// specificity, so precedence stays the rules' order.
				rule.css(
					&mut css,
					scope,
					Some(":where(:root[data-lk-appearance=dark]) "),
				);
			} else {
				rule.css(&mut css, scope, None);
			}

			for declaration in &rule.declarations {
				if let Declaration::Motion(motion) = declaration {
					motion.keyframes_css(&mut css);
				}
			}
		}

		css
	}
}

impl Rule {
	/// Writes the rule within its conditions other than `dark`, which the
	/// caller expresses through `root`, a selector for the document root.
	fn css(&self, css: &mut String, scope: Option<&str>, root: Option<&str>) {
		if self.declarations.is_empty() {
			return;
		}

		let conditions = self.conditions;
		let mut wrappers = 0;

		if conditions.starting {
			css.push_str("@starting-style{");
			wrappers += 1;
		}

		// Touch screens report a hover after a tap and keep it; only a
		// pointer that can rest over the element hovers.
		if conditions.hover {
			css.push_str("@media (hover:hover){");
			wrappers += 1;
		}

		if let Some(min) = conditions.min_width {
			let _ = write!(css, "@media (width>={}rem){{", f32::from(min) / 16.0);
			wrappers += 1;
		}

		if let Some(max) = conditions.max_width {
			let _ = write!(css, "@media (width<{}rem){{", f32::from(max) / 16.0);
			wrappers += 1;
		}

		if let Some(root) = root {
			css.push_str(root);
		}

		if let Some(scope) = scope {
			let _ = write!(css, ":where({scope})");
		}

		css.push('.');
		escape_identifier(&self.class, css);

		// Without specificity of its own, so precedence stays the rules' order.
		match conditions.direction {
			Some(Direction::Rtl) => css.push_str(":where(:dir(rtl))"),
			Some(_) => css.push_str(":where(:dir(ltr))"),
			None => {}
		}

		// Disabled links render without an `href`, which browsers would
		// still mark `:active` under the pointer; native controls never
		// press while disabled.
		if conditions.hover {
			css.push_str(":hover:not([aria-disabled=true])");
		}

		if conditions.focus_visible {
			css.push_str(":focus-visible:not([aria-disabled=true])");
		}

		if conditions.active {
			css.push_str(":active:not([aria-disabled=true])");
		}

		// The control or anything in it, as on native, where a disabled
		// control disables what it holds.
		if conditions.disabled {
			css.push_str(":is(:disabled,[aria-disabled=true],:disabled *,[aria-disabled=true] *)");
		}

		css.push('{');

		for declaration in &self.declarations {
			declaration.css(css, self.important);
		}

		css.push('}');

		for _ in 0..wrappers {
			css.push('}');
		}
	}

	fn passthrough(class: &str) -> Self {
		Self {
			class: class.to_owned(),
			conditions: Conditions::default(),
			important: false,
			order: u16::MAX,
			declarations: Vec::new(),
		}
	}

	fn parse(class: &str) -> Result<Self, String> {
		let mut parts = match split_variants(class) {
			Ok(parts) => parts,
			Err(err) => {
				if Theme::allow_unknown_classes() || Theme::is_allowed_class(class) {
					return Ok(Self::passthrough(class));
				}
				return Err(err);
			}
		};

		let utility = parts.pop().ok_or("empty utility")?;
		let mut conditions = Conditions::default();

		for variant in parts {
			if variant == "dark" {
				conditions.dark = true;
				continue;
			}

			if let Some(direction) = match variant {
				"ltr" => Some(Direction::Ltr),
				"rtl" => Some(Direction::Rtl),
				_ => None,
			} {
				if conditions
					.direction
					.replace(direction)
					.is_some_and(|other| other != direction)
				{
					return Err("`ltr` and `rtl` never hold together".to_owned());
				}

				continue;
			}

			if variant == "active" {
				conditions.active = true;
				continue;
			}

			if variant == "disabled" {
				conditions.disabled = true;
				continue;
			}

			if variant == "starting" {
				conditions.starting = true;
				continue;
			}

			if variant == "hover" {
				conditions.hover = true;
				continue;
			}

			if variant == "focus-visible" {
				conditions.focus_visible = true;
				continue;
			}

			if let Some(name) = variant.strip_prefix("max-") {
				let Some(breakpoint) = breakpoint(name) else {
					if Theme::allow_unknown_classes() || Theme::is_allowed_class(class) {
						return Ok(Self::passthrough(class));
					}

					return Err(format!("unsupported variant `{variant}`"));
				};
				conditions.max_width = Some(
					conditions
						.max_width
						.map_or(breakpoint, |old| old.min(breakpoint)),
				);
				continue;
			}

			// `min-[968px]` is an arbitrary minimum, as `md` is a named one.
			let minimum = variant
				.strip_prefix("min-")
				.filter(|name| name.starts_with('['))
				.unwrap_or(variant);
			let Some(breakpoint) = breakpoint(minimum) else {
				if Theme::allow_unknown_classes() || Theme::is_allowed_class(class) {
					return Ok(Self::passthrough(class));
				}

				if variant == "focus" {
					return Err("unsupported variant `focus`, use `focus-visible`".to_owned());
				}

				return Err(format!("unsupported variant `{variant}`"));
			};
			conditions.min_width = Some(
				conditions
					.min_width
					.map_or(breakpoint, |old| old.max(breakpoint)),
			);
		}

		if matches!((conditions.min_width, conditions.max_width), (Some(min), Some(max)) if min >= max)
		{
			return Err("breakpoint range is empty".to_owned());
		}

		let important = utility.starts_with('!') || utility.ends_with('!');
		let utility = utility.strip_prefix('!').unwrap_or(utility);
		let utility = utility.strip_suffix('!').unwrap_or(utility);

		let (order, declarations) = match utility::parse(utility) {
			Ok(parsed) => parsed,
			Err(err) => {
				if Theme::allow_unknown_classes()
					|| Theme::is_allowed_class(class)
					|| Theme::is_allowed_class(utility)
				{
					return Ok(Self::passthrough(class));
				}
				return Err(err);
			}
		};

		// A touch screen never hovers, so a hover may change how an element
		// looks but never its layout or anything a reader would miss.
		if conditions.hover
			&& !declarations.iter().all(|declaration| {
				matches!(
					declaration,
					Declaration::Color(..) | Declaration::Opacity(_) | Declaration::Cursor(_)
				)
			}) {
			return Err("`hover` may only change colors, opacity, and the cursor".to_owned());
		}

		// Native hosts draw their own focus rings, so `focus-visible:` is
		// web-only visual polish and never shifts layout.
		if conditions.focus_visible
			&& !declarations.iter().all(|declaration| {
				matches!(
					declaration,
					Declaration::Color(..) | Declaration::Opacity(_) | Declaration::Cursor(_)
				)
			}) {
			return Err(
				"`focus-visible` may only change colors, opacity, and the cursor".to_owned(),
			);
		}

		Ok(Self {
			class: class.to_owned(),
			conditions,
			important,
			order,
			declarations,
		})
	}

	/// Where the rule stands in the sheet: later rules win.
	fn precedence(&self) -> ([bool; 8], u16, Reverse<u16>, u16, &str) {
		let conditions = self.conditions;

		(
			[
				self.important,
				conditions.starting,
				conditions.disabled,
				conditions.active,
				conditions.focus_visible,
				conditions.hover,
				conditions.dark,
				conditions.direction.is_some(),
			],
			conditions.min_width.unwrap_or(0),
			Reverse(conditions.max_width.unwrap_or(u16::MAX)),
			self.order,
			&self.class,
		)
	}
}

impl Conditions {
	fn active(self, context: &StyleContext) -> bool {
		!self.starting && self.active_when_starting(context)
	}

	/// Whether the rule applies when a widget is entering: the rule's other
	/// conditions hold, whether or not it is a `starting:` rule.
	fn active_when_starting(self, context: &StyleContext) -> bool {
		!self.focus_visible
			&& (!self.hover || context.hover)
			&& (!self.dark || context.dark)
			&& (!self.active || context.active)
			&& self
				.direction
				.is_none_or(|direction| direction.is_rtl() == context.direction.is_rtl())
			&& self
				.min_width
				.is_none_or(|min| context.viewport.width >= f32::from(min))
			&& self
				.max_width
				.is_none_or(|max| context.viewport.width < f32::from(max))
	}
}

fn breakpoint(name: &str) -> Option<u16> {
	match name {
		"sm" => Some(640),
		"md" => Some(768),
		"lg" => Some(1024),
		"xl" => Some(1280),
		"2xl" => Some(1536),
		// An arbitrary width in pixels: `[968px]`.
		_ => name
			.strip_prefix('[')?
			.strip_suffix("px]")?
			.parse()
			.ok()
			.filter(|width| *width > 0),
	}
}

/// Splits only outside brackets, so `text-[color:#123]` stays one utility.
fn split_variants(class: &str) -> Result<Vec<&str>, String> {
	let mut parts = Vec::new();
	let mut bracket = false;
	let mut start = 0;

	for (index, character) in class.char_indices() {
		match character {
			'[' if !bracket => bracket = true,
			']' if bracket => bracket = false,
			'[' | ']' => return Err("unbalanced or nested arbitrary-value brackets".to_owned()),
			':' if !bracket => {
				parts.push(&class[start..index]);
				start = index + 1;
			}
			_ => {}
		}
	}

	if bracket {
		return Err("unclosed arbitrary-value bracket".to_owned());
	}

	parts.push(&class[start..]);
	Ok(parts)
}

/// Hex escapes also handle leading digits (`2xl:`), punctuation, and Unicode.
fn escape_identifier(class: &str, output: &mut String) {
	for (index, character) in class.chars().enumerate() {
		if character.is_ascii_alphabetic()
			|| character == '_'
			|| character == '-'
			|| (index > 0 && character.is_ascii_digit())
		{
			output.push(character);
		} else {
			let _ = write!(output, "\\{:x} ", u32::from(character));
		}
	}
}

/// One class in a [`Tailwind`] set, with the declarations it contributes and
/// the variant that makes it active.
#[cfg(feature = "devtools")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassExplanation {
	/// The class token.
	pub class: String,
	/// The declarations, in CSS syntax.
	pub declarations: String,
	/// The variant that makes the class active, such as `dark` or `active`.
	pub variant: Option<String>,
}

#[cfg(feature = "devtools")]
impl Tailwind {
	/// Every class active in `context`, with its declarations and variant.
	#[must_use]
	pub fn explain(&self, context: &StyleContext) -> Vec<ClassExplanation> {
		let Some(inner) = self.0.as_deref() else {
			return Vec::new();
		};
		#[cfg(any(
			test,
			all(target_arch = "wasm32", feature = "guest", not(debug_assertions))
		))]
		if inner.flags & FLAG_RAW != 0 {
			return Self::parse(&inner.classes)
				.map_or_else(|_| Vec::new(), |parsed| parsed.explain(context));
		}

		inner
			.rules
			.iter()
			.filter(|rule| rule.conditions.active(context))
			.map(|rule| {
				let mut declarations = String::new();
				for declaration in &rule.declarations {
					declaration.css(&mut declarations, rule.important);
				}

				ClassExplanation {
					class: rule.class.clone(),
					declarations,
					variant: variant(&rule.conditions),
				}
			})
			.collect()
	}
}

#[cfg(feature = "devtools")]
fn variant(conditions: &Conditions) -> Option<String> {
	let mut parts = Vec::new();

	if conditions.dark {
		parts.push("dark".to_owned());
	}

	if let Some(direction) = conditions.direction {
		parts.push(if direction.is_rtl() { "rtl" } else { "ltr" }.to_owned());
	}

	if let Some(min) = conditions.min_width {
		parts.push(format!("min-width: {min}px"));
	}

	if let Some(max) = conditions.max_width {
		parts.push(format!("max-width: {max}px"));
	}

	if conditions.active {
		parts.push("active".to_owned());
	}

	if conditions.hover {
		parts.push("hover".to_owned());
	}

	if conditions.disabled {
		parts.push("disabled".to_owned());
	}

	// `starting:` rules never reach here: they apply only while a widget
	// enters, so `explain` leaves them out.
	(!parts.is_empty()).then(|| parts.join(", "))
}

#[cfg(test)]
mod cache_tests {
	use std::sync::Arc;

	use leptoskit_yoga::Style;

	use super::PARSED;
	use super::PARSED_MAX_BYTES;
	use super::StyleContext;
	use super::Tailwind;
	use super::Theme;
	use super::recent_set;
	use crate::NativeProps;

	/// What `parse` returns when no theme changed while it ran. A theme that
	/// changes empties every thread's cache, and the tests beside these change
	/// it, so a second parse can miss through no fault of the cache.
	fn under_one_theme<T>(parse: impl Fn() -> T) -> T {
		loop {
			let generation = Theme::generation();
			let parsed = parse();

			if Theme::generation() == generation {
				return parsed;
			}
		}
	}

	#[test]
	fn long_class_strings_parse_without_being_retained() {
		let long = "p-1 ".repeat(PARSED_MAX_BYTES);
		let short = "p-1 m-2";
		assert!(Tailwind::parse(&long).is_ok());
		assert!(Tailwind::parse(short).is_ok());
		PARSED.with_borrow(|cache| {
			assert!(!cache.by_text.contains_key(long.as_str()));
			assert!(cache.by_text.contains_key(short));
		});
	}

	#[test]
	fn strings_sharing_a_set_each_find_their_own_parse() {
		// Same length and ends, so the same set: three of them overflow its
		// two slots and the oldest is found in the map again.
		let texts = ["p-1 m-1 p-1", "p-1 m-2 p-1", "p-1 m-3 p-1"];
		assert_eq!(recent_set(texts[0]), recent_set(texts[1]));
		assert_eq!(recent_set(texts[0]), recent_set(texts[2]));

		for _ in 0..3 {
			for (text, margin) in texts.iter().zip(["m-1", "m-2", "m-3"]) {
				let parsed = Tailwind::parse(text).unwrap();
				assert_eq!(parsed.classes(), format!("{margin} p-1"));
				assert_eq!(parsed, Tailwind::parse(&String::from(*text)).unwrap());
			}
		}
	}

	#[test]
	fn a_recent_hit_hands_back_the_cached_parse() {
		let (first, again) = under_one_theme(|| {
			(
				Tailwind::parse("gap-3 flex-row").unwrap(),
				Tailwind::parse(&String::from("gap-3 flex-row")).unwrap(),
			)
		});
		assert!(first.same_classes(&again));

		assert!(matches!((&first.0, &again.0), (Some(a), Some(b)) if Arc::ptr_eq(a, b)));
		// Short strings hash by every byte.
		assert_ne!(recent_set("p-1"), recent_set("p-2"));
	}

	#[test]
	fn guest_raw_caches_arc_and_preserves_flags_and_fallbacks() {
		assert!(Tailwind::from_guest_raw("").is_empty());
		assert!(Tailwind::from_guest_raw("   \t\n ").is_empty());

		let classes = "flex-row gap-2 md:overflow-scroll dark:active:opacity-50";
		let (raw, again) = under_one_theme(|| {
			(
				Tailwind::from_guest_raw(classes),
				Tailwind::from_guest_raw(&String::from(classes)),
			)
		});
		assert!(raw.same_classes(&again));

		assert!(matches!((&raw.0, &again.0), (Some(a), Some(b)) if Arc::ptr_eq(a, b)));

		assert!(raw.may_scroll());
		assert_eq!(raw.active_class(), Some("dark:active:opacity-50"));
		assert!(raw.arranges());
		assert!(raw.arranges_children());
		assert!(raw.uses_viewport());
		assert!(raw.uses_dark());
		assert!(!raw.uses_safe_area());

		let plain = Tailwind::from_guest_raw("p-4 bg-[rgb(1,2,3)] !overflow-y-scroll");
		assert!(plain.may_scroll());
		assert_eq!(plain.active_class(), None);

		let non_scroll = Tailwind::from_guest_raw("pt-safe overflow-hidden p-4");
		assert!(!non_scroll.may_scroll());
		assert!(non_scroll.uses_safe_area());
		assert!(!non_scroll.css().is_empty());

		let mut style = Style::default();
		let mut props = NativeProps::default();
		non_scroll.apply(&mut style, &mut props, &StyleContext::default());
		assert_eq!(style.overflow, leptoskit_yoga::Overflow::Hidden);
	}

	#[test]
	fn arranges_children_fast_path_matches_layout_utilities() {
		for class in [
			"flex-row",
			"gap-2",
			"justify-between",
			"items-center",
			"grid-cols-3",
			"flex-wrap",
		] {
			let parsed = Tailwind::parse(class).expect(class);
			assert!(parsed.arranges_children(), "expected true for `{class}`");
		}
		for class in [
			"text-sm",
			"px-4 py-2",
			"bg-red-500",
			"truncate",
			"flex",
			"hidden",
		] {
			let parsed = Tailwind::parse(class).expect(class);
			assert!(!parsed.arranges_children(), "expected false for `{class}`");
		}
	}

	#[test]
	fn static_raw_matches_parsed_flags_and_normalizes_whitespace() {
		assert!(Tailwind::from_static_raw("").is_empty());
		assert!(Tailwind::from_static_raw("  \t\n ").is_empty());

		let samples = [
			"flex flex-row gap-3 items-center justify-between",
			"grid grid-cols-3 auto-rows-fr gap-x-2",
			"flex-col flex-wrap content-center place-items-center",
			"overflow-scroll md:overflow-y-scroll",
			"overflow-hidden px-4 py-2 text-sm bg-red-500",
			"flex hidden truncate rounded-lg border",
			"active:opacity-50 dark:active:bg-slate-800 hover:bg-slate-100",
			"  flex-row\t gap-2\n !items-start  px-4 ",
			"md:flex-row-reverse sm:grid-flow-dense max-md:justify-end",
		];

		for sample in samples {
			let parsed = Tailwind::parse(sample).expect(sample);
			let raw = Tailwind::from_static_raw(sample);
			assert_eq!(raw.classes(), parsed.classes(), "classes for `{sample}`");
			assert_eq!(raw.arranges(), parsed.arranges(), "arranges for `{sample}`");
			assert_eq!(
				raw.arranges_children(),
				parsed.arranges_children(),
				"arranges_children for `{sample}`"
			);
			assert_eq!(
				raw.may_scroll(),
				parsed.may_scroll(),
				"may_scroll for `{sample}`"
			);
			assert_eq!(
				raw.active_class(),
				parsed.active_class(),
				"active_class for `{sample}`"
			);
		}
	}
}

#[cfg(all(test, feature = "devtools"))]
mod tests {
	use super::StyleContext;
	use super::Tailwind;

	fn context(dark: bool, active: bool) -> StyleContext {
		StyleContext {
			dark,
			active,
			..StyleContext::default()
		}
	}

	#[test]
	fn explain_lists_active_classes_and_their_variants() {
		let tailwind = Tailwind::parse("p-4 dark:bg-black active:opacity-50").unwrap();
		let explained = tailwind.explain(&context(false, false));
		assert!(explained.iter().any(|item| {
			item.class == "p-4" && !item.declarations.is_empty() && item.variant.is_none()
		}));
		assert!(!explained.iter().any(|item| item.class == "dark:bg-black"));

		let explained = tailwind.explain(&context(true, true));
		assert!(explained.iter().any(|item| {
			item.class == "dark:bg-black" && item.variant.as_deref() == Some("dark")
		}));
		assert!(explained.iter().any(|item| {
			item.class == "active:opacity-50" && item.variant.as_deref() == Some("active")
		}));
	}
}
