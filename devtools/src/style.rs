//! The interface's tokens and the classes every screen is built from.
//!
//! DevTools is drawn in the shared design language's working register
//! (`docs/agents/design-language.md`): warm paper and ink, the sketch hand for
//! what a person reads, the drawn mono for everything the app reports, and
//! hairlines for dense rows. Screens never spell a colour: they use these
//! constants, which read the `--dt-*` custom properties.
//!
//! [`install`] puts every token in leptoskit's [`Theme`] with its light and
//! dark value, so one class string serves every host: the browser gets CSS
//! `light-dark()` pairs that follow the page's colour scheme, and the native
//! desktop debugger resolves the pair for the window's appearance.

use std::cell::Cell;

use leptoskit::native::Color;
use leptoskit::prelude::Theme;

/// One colour token: its name after `--dt-`, and its light and dark values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token {
	/// The property's name after `--dt-`.
	pub name: &'static str,
	/// The value in the light appearance.
	pub light: &'static str,
	/// The value in the dark appearance.
	pub dark: &'static str,
}

const fn token(name: &'static str, light: &'static str, dark: &'static str) -> Token {
	Token { name, light, dark }
}

/// Every colour token. The first group are the design language's canonical
/// values, unchanged; the washes are those colours mixed toward paper in
/// OKLCH, as the language asks, and chosen so every text token on them still
/// reads at 4.5:1.
pub const TOKENS: &[Token] = &[
	token("paper", "#fffaf0", "#1b1720"),
	token("surface", "#fdf3e4", "#241e2b"),
	token("sunken", "#f6e6d8", "#32283a"),
	token("line", "#d9cdc1", "#463c4d"),
	token("control-line", "#8a7f96", "#827591"),
	token("ink", "#34283f", "#f3ebdf"),
	token("quiet", "#6f6273", "#b9adbd"),
	token("coral", "#e2674d", "#f08e76"),
	token("coral-text", "#b8432b", "#f08e76"),
	token("sun", "#ffcc4d", "#f2c14e"),
	token("mint", "#3fb3a4", "#5cc8b8"),
	token("mint-text", "#1d7468", "#5cc8b8"),
	// The docs' code colours: text (strings) and types, as `--sk-tok-s`
	// and `--sk-tok-t`, so a string never reads as a failure's red.
	token("tok-s", "#35634b", "#9fd1a8"),
	token("tok-t", "#315c83", "#9cc1ea"),
	token("lilac", "#9c7bd4", "#b89ce6"),
	token("sky", "#4e8fda", "#79aef0"),
	token("pink", "#e57aa0", "#f09bbb"),
	token("on-accent", "#2a2033", "#1d1722"),
	token("good", "#1f7a45", "#5fd08a"),
	token("warn", "#9a5b00", "#e3b341"),
	token("bad", "#b8233f", "#ff8a9e"),
	// Sun at 25% (18% in the dark): the highlighter under the selected row.
	token("mark", "#ffefcd", "#3e331b"),
	// State colours at 8% (14–16% in the dark), behind a row in that state.
	// Warn leans to orange, away from the sun of the highlighter, so a
	// warning never reads as a selection.
	token("good-wash", "#e3f3e7", "#1d3124"),
	token("warn-wash", "#f8e8db", "#3b281d"),
	token("bad-wash", "#ffe7e7", "#3b2427"),
	// The empty part of a bar's track: the hairline's colour, kept when
	// more contrast makes hairlines darker, so bars stay readable on it.
	token("track", "#d9cdc1", "#463c4d"),
	// Mint at 18%: a value that just changed.
	token("mint-wash", "#d4f0eb", "#1c3732"),
	// Ink at 40% (near-black at 60% in the dark): behind a dialog.
	token("scrim", "#34283f66", "#0d0a1099"),
	// Under the pointer: a step past paper that reads in light (surface on
	// paper is too close to see), and surface in the dark.
	token("hover", "#f9ede0", "#2a2331"),
	// A bar for work that went well or a phase that isn't a state: mint
	// dark enough to read against the rows it sits on.
	token("bar-good", "#1d7468", "#5cc8b8"),
];

thread_local! {
	static INSTALLED: Cell<bool> = const { Cell::new(false) };
}

/// Puts every token in leptoskit's [`Theme`], once per thread.
pub fn install() {
	if INSTALLED.get() {
		return;
	}

	INSTALLED.set(true);

	for token in TOKENS {
		if let (Some(light), Some(dark)) = (Color::hex(token.light), Color::hex(token.dark)) {
			Theme::set_semantic_color(format!("--dt-{}", token.name), light, dark);
		}
	}
}

// Faces.

/// The sketch hand: headings, labels, buttons, prose. `[theme.fonts]` in
/// `leptoskit.toml` declares it, so every host draws the same face.
pub const SKETCH: &str = "font-[var(--dt-sketch)]";
/// The drawn mono: everything the app reports (ids, classes, keys, frames,
/// JSON, timings), so figures line up.
pub const MONO: &str = "font-[var(--dt-mono)]";

// Text.

/// Working body text: the sketch face's strokes need 15px to stay crisp.
pub const BODY: &str = "text-[15px] leading-normal text-[var(--dt-ink)]";
/// Quieter prose: hints and explanations.
pub const HINT: &str = "text-[13px] leading-snug text-[var(--dt-quiet)]";
/// A card or element title.
pub const TITLE: &str = "text-lg leading-snug text-[var(--dt-ink)]";
/// A group label: mono capitals, like a stamp.
pub const EYEBROW: &str = "font-[var(--dt-mono)] text-[12px] leading-snug tracking-widest \
                           text-[var(--dt-quiet)]";
/// Machine data at reading size.
pub const DATA: &str = "font-[var(--dt-mono)] text-[13px] leading-normal text-[var(--dt-ink)]";
/// [`DATA`] without a colour, for parts that bring their own. Never pair a
/// constant that sets a colour or size with another class that sets one: the
/// order the two rules land in decides, not the order they are written in.
pub const CODE: &str = "font-[var(--dt-mono)] text-[13px] leading-normal";
/// Quiet machine text at the size of [`DATA`]: property names, locations.
pub const CODE_QUIET: &str =
	"font-[var(--dt-mono)] text-[13px] leading-normal text-[var(--dt-quiet)]";
/// A name the app chose, as the title of what a pane shows.
pub const DATA_TITLE: &str = "font-[var(--dt-mono)] text-[15px] leading-snug text-[var(--dt-ink)]";
/// The title of what a pane shows when it is something the app named: a
/// node's kind, a query's key, a call's name.
pub const PANE_TITLE: &str = "font-[var(--dt-mono)] text-lg leading-snug text-[var(--dt-ink)]";
/// Prose that explains rather than tells.
pub const BODY_QUIET: &str = "text-[15px] leading-normal text-[var(--dt-quiet)]";
/// Machine data, quieter: types, units, timestamps.
pub const DATA_QUIET: &str =
	"font-[var(--dt-mono)] text-[12px] leading-normal text-[var(--dt-quiet)] tabular-nums";

// Surfaces.

/// The page: the window's height, and in a stacked layout at least 34rem,
/// so a short or zoomed window scrolls the page, header and tabs away,
/// rather than squeezing each pane to a sliver.
pub const PAGE: &str = "h-screen max-[800px]:min-h-[34rem] bg-[var(--dt-paper)] \
                        text-[var(--dt-ink)] font-[var(--dt-sketch)]";
/// A decorative hairline colour, for `border-*` utilities.
pub const LINE: &str = "border-[var(--dt-line)]";
/// A 1px rule across.
pub const RULE: &str = "h-px w-full shrink-0 bg-[var(--dt-line)]";
/// A card: surface, hairline, rounded.
pub const CARD: &str = "gap-3 rounded-xl border border-[var(--dt-line)] bg-[var(--dt-surface)] p-3";
/// A keycap: one key in mono on paper, framed in the control line. Hints
/// add the quiet colour; the keys sheet keeps ink.
pub const KEYCAP: &str = "min-w-6 rounded border border-[var(--dt-control-line)] \
                          bg-[var(--dt-paper)] px-1.5 text-center font-[var(--dt-mono)] \
                          text-[11px] leading-5";
/// A well for values: JSON, commands. A surface fill with no frame, so a
/// value never looks like a field; every text token keeps 4.5:1 on it.
pub const WELL: &str = "rounded-lg bg-[var(--dt-surface)] px-3 py-2";

// Controls.

/// A secondary button: paper, a control-contrast hairline, ink.
pub const BUTTON: &str = "min-h-8 flex-row items-center justify-center gap-2 rounded-lg border \
                          border-[var(--dt-control-line)] bg-[var(--dt-paper)] px-3 text-[15px] \
                          text-[var(--dt-ink)] cursor-pointer hover:bg-[var(--dt-sunken)] \
                          active:bg-[var(--dt-sunken)]";
/// A toggle that is on: ink fill, paper text.
pub const BUTTON_ON: &str = "min-h-8 flex-row items-center justify-center gap-2 rounded-lg \
                             border border-[var(--dt-ink)] bg-[var(--dt-ink)] px-3 text-[15px] \
                             text-[var(--dt-paper)] cursor-pointer";
/// A quiet button: words only, such as Dismiss.
pub const BUTTON_QUIET: &str = "min-h-8 flex-row items-center justify-center gap-2 \
                                rounded-lg px-2 text-[15px] text-[var(--dt-ink)] cursor-pointer \
                                hover:bg-[var(--dt-sunken)] active:bg-[var(--dt-sunken)]";
/// The one primary action on a view: sun fill, ink frame, on its offset
/// block ([`PRIMARY_BLOCK`]), which it moves onto when pressed.
pub const PRIMARY: &str = "relative min-h-8 flex-row items-center justify-center gap-2 \
                           rounded-lg border-[1.5px] border-[var(--dt-ink)] bg-[var(--dt-sun)] \
                           px-3 text-[15px] text-[var(--dt-on-accent)] cursor-pointer \
                           transition-transform duration-75 active:translate-x-1 \
                           active:translate-y-1";
/// [`PRIMARY`] in a 40px strip: 28px tall, so with its block it sits
/// clear of the strip's rules and its focus ring shows whole.
pub const PRIMARY_STRIP: &str = "relative min-h-7 flex-row items-center justify-center gap-2 \
                                 rounded-lg border-[1.5px] border-[var(--dt-ink)] \
                                 bg-[var(--dt-sun)] px-3 text-[15px] \
                                 text-[var(--dt-on-accent)] cursor-pointer \
                                 transition-transform duration-75 active:translate-x-1 \
                                 active:translate-y-1";
/// The hard offset block behind [`PRIMARY`].
pub const PRIMARY_BLOCK: &str =
	"absolute inset-0 translate-x-1 translate-y-1 rounded-lg bg-[var(--dt-ink)]";
/// The frame a primary button and its block share. The margin leaves room
/// for the block beside it; below, it hangs into the gap, so the button
/// stays level with what sits beside it.
pub const PRIMARY_FRAME: &str = "relative self-start mr-1";
/// [`PRIMARY_FRAME`] in a strip: centred across it, so the button sits
/// clear of both rules and its block hangs into the space below.
pub const PRIMARY_FRAME_STRIP: &str = "relative self-center mr-1";
/// A control that can't be used now: quiet, with a quiet frame.
pub const BUTTON_OFF: &str = "min-h-8 flex-row items-center justify-center gap-2 rounded-lg \
                              border border-[var(--dt-line)] bg-[var(--dt-paper)] px-3 \
                              text-[15px] text-[var(--dt-quiet)] cursor-default";
/// A fixed strip at the top of a pane: tabs, a toolbar, a title.
pub const STRIP: &str = "h-10 shrink-0 flex-row items-center gap-2 border-b \
                         border-[var(--dt-line)] px-4";
/// A pane beside a list: the inspector, a value's or a call's details.
pub const SIDE_PANE: &str = "min-h-0 w-[26rem] min-[1400px]:w-[30rem] shrink-0 \
                             border-l border-[var(--dt-line)] max-[800px]:w-full \
                             max-[800px]:border-l-0 max-[800px]:border-t \
                             max-[800px]:flex-1 max-[800px]:basis-0 \
                             max-[800px]:min-h-[12rem]";
/// The list beside a [`SIDE_PANE`]. Stacked, it takes the height its rows
/// need, up to under half (on a phone, 60%, so a toolbar of three lines and
/// a few rows fit), and the details take the rest.
pub const LIST_PANE: &str = "flex-1 min-w-0 min-h-0 overflow-hidden max-[800px]:flex-none \
                             max-[800px]:max-h-[45%] max-[480px]:max-h-[60%]";
/// A text field.
pub const FIELD: &str = "min-h-8 rounded-lg border border-[var(--dt-control-line)] \
                         bg-[var(--dt-paper)] px-3 text-[15px] text-[var(--dt-ink)]";
/// A text field for machine data: mono.
pub const FIELD_MONO: &str = "min-h-8 rounded-lg border border-[var(--dt-control-line)] \
                              bg-[var(--dt-paper)] px-3 py-1 font-[var(--dt-mono)] \
                              text-[13px] text-[var(--dt-ink)]";
/// [`FIELD_MONO`] for several lines: classes, JSON.
pub const AREA_MONO: &str = "min-h-8 rounded-lg border border-[var(--dt-control-line)] \
                             bg-[var(--dt-paper)] px-3 py-2 font-[var(--dt-mono)] \
                             text-[13px] text-[var(--dt-ink)]";

/// A platform's tint, for the dot beside its name: illustration only, never
/// text. Platforms that would share a tint differ by shape: Linux's sun dot
/// has an ink rim, so it holds on the sun selection wash, and Windows is a
/// sky ring beside the web's filled sky dot.
#[must_use]
pub fn platform_tint(platform: leptoskit_devtools_protocol::Platform) -> &'static str {
	use leptoskit_devtools_protocol::Platform;

	match platform {
		Platform::Web | Platform::Extension => "bg-[var(--dt-sky)]",
		Platform::Ios => "bg-[var(--dt-pink)]",
		Platform::Macos => "bg-[var(--dt-lilac)]",
		Platform::Android => "bg-[var(--dt-mint)]",
		Platform::Linux => "bg-[var(--dt-sun)] border border-[var(--dt-ink)]",
		Platform::Windows => "border-[2px] border-[var(--dt-sky)]",
		Platform::Harmonyos => "bg-[var(--dt-coral)]",
		Platform::Tui => "bg-[var(--dt-quiet)]",
	}
}

#[cfg(test)]
mod tests {
	use super::TOKENS;

	#[test]
	fn every_token_parses_in_both_appearances() {
		for token in TOKENS {
			assert!(
				leptoskit::native::Color::hex(token.light).is_some(),
				"{}",
				token.name
			);
			assert!(
				leptoskit::native::Color::hex(token.dark).is_some(),
				"{}",
				token.name
			);
		}
	}
}
