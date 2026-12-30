//! The admin's tokens and the classes every screen is built from.
//!
//! Screens never spell a colour: they use these constants, which read the
//! `--admin-*` custom properties. [`tokens_css`] defines each property once
//! for the light appearance and once for the dark one, following
//! leptoskit's own rule: the device's setting, unless the root element
//! carries `data-lk-appearance`.

use std::fmt::Write as _;

/// One colour token: its name and its light and dark values.
struct Token {
	name: &'static str,
	light: &'static str,
	dark: &'static str,
}

const fn token(name: &'static str, light: &'static str, dark: &'static str) -> Token {
	Token { name, light, dark }
}

/// Every colour token, from `docs/agents/admin-design.md` §4: the shared
/// paper and ink palette, Skribble's Notebook look (see
/// `docs/agents/design-language.md`, Colour), then the charts' own.
const TOKENS: &[Token] = &[
	token("paper", "#ffffff", "#181232"),
	token("surface", "#fef0fc", "#211a41"),
	token("sunken", "#ffddef", "#342556"),
	// The three pens' lines, after the decorative hairline: a surface's edge
	// (46% ink, 1px), a control's (70%, 1.5px), and a secondary button's (85%,
	// 1.5px). The primary button and a selection are 2px, in full ink.
	token("line", "#dfcde3", "#474266"),
	token("line-strong", "#958ea3", "#77768b"),
	token("control-line", "#635876", "#b1b0bd"),
	token("action-line", "#45385b", "#d7d7de"),
	token("ink", "#2a1a40", "#ffffff"),
	token("ink-2", "#4f4264", "#cacad3"),
	token("ink-3", "#6c5984", "#bcb1d3"),
	token("ember", "#fb6a50", "#ff8c70"),
	token("ember-text", "#c0321b", "#ff8c70"),
	token("ember-fill", "#c0321b", "#ff8c70"),
	token("on-ember", "#ffffff", "#181232"),
	token("mint", "#2feda1", "#2feda1"),
	token("on-mint", "#181232", "#181232"),
	token("mint-text", "#007048", "#2feda1"),
	token("mint-wash", "#e1fcec", "#152d52"),
	// The mark keeps the brand's own colours, as on the website.
	token("mark-ember", "#e5304f", "#ff5a73"),
	token("mark-warm", "#ff7a45", "#ff8a5c"),
	token("mark-mint", "#14bf9b", "#5ef2c2"),
	// The Workings drawer always uses the dark face, even in daylight.
	token("underside", "#2a1a40", "#2a1a40"),
	token("underside-line", "#474266", "#474266"),
	token("underside-well", "#181232", "#181232"),
	token("on-underside", "#ffffff", "#ffffff"),
	token("on-underside-2", "#cacad3", "#cacad3"),
	token("on-underside-3", "#bcb1d3", "#bcb1d3"),
	token("on-underside-line", "#77768b", "#77768b"),
	token("underside-good", "#4ad496", "#4ad496"),
	token("underside-warn", "#fadb2c", "#fadb2c"),
	token("underside-bad", "#f7857d", "#f7857d"),
	token("good", "#007048", "#4ad496"),
	token("warn", "#86520c", "#fadb2c"),
	token("bad", "#ba3535", "#f7857d"),
	token("on-bad", "#ffffff", "#181232"),
	token("info", "#6c5984", "#bcb1d3"),
	// The primary button: sun in an ink frame, on a block of ink.
	token("button", "#fadb2c", "#fadb2c"),
	token("button-text", "#2a1a40", "#181232"),
	token("block", "#2a1a40", "#ffffff"),
	// Chart series, in their fixed order and the words on them, then the
	// sequential ramp's ends.
	token("series-1", "#e0492b", "#e8512f"),
	token("series-2", "#2f6fd6", "#3f7fe6"),
	token("series-3", "#2a8f3c", "#2f9a4a"),
	token("series-4", "#8a5cd6", "#8f6ee6"),
	token("series-5", "#b57c00", "#c08a12"),
	token("series-6", "#d6528f", "#d65690"),
	token("on-series", "#ffffff", "#181232"),
	// The sequential ramp for the retention grid, one hue, and the text on
	// each step: white from step 5 in light, night ink from step 5 in dark.
	token("seq-1", "#dde8fa", "#1f2c48"),
	token("seq-2", "#b9cff3", "#22396a"),
	token("seq-3", "#8db1ea", "#2a4d8f"),
	token("seq-4", "#5b8fe0", "#3a66b8"),
	token("seq-5", "#2f6fd6", "#5b8ae6"),
	token("seq-6", "#1f53a8", "#8fb2f2"),
	token("seq-text-1", "#2a1a40", "#ffffff"),
	token("seq-text-2", "#2a1a40", "#ffffff"),
	token("seq-text-3", "#2a1a40", "#ffffff"),
	token("seq-text-4", "#2a1a40", "#ffffff"),
	token("seq-text-5", "#ffffff", "#181232"),
	token("seq-text-6", "#ffffff", "#181232"),
];

/// The faces: Skribble Noto for everything you read, and Skribble Mono for
/// code, capitals labels and big figures. The text face draws no arrows, so
/// its stack borrows the mono's. Each falls back to the system's face for
/// the characters its subset leaves out, and while it loads.
const FONTS: &str = "--admin-sans:-apple-system,BlinkMacSystemFont,\"Segoe UI\",Roboto,\"Noto \
                     Sans\",\"Helvetica \
                     Neue\",Arial,system-ui,sans-serif;--admin-mono:ui-monospace,\"SF \
                     Mono\",Menlo,\"DejaVu Sans \
                     Mono\",Consolas,monospace;--admin-font-text:\"Skribble Noto\",\"Skribble \
                     Arrows\",var(--admin-sans);--admin-font-mono:\"Skribble \
                     Mono\",var(--admin-mono);";

/// The text face's file name under the admin's `/assets`. Browsers keep a
/// face for a week, so a new cut of either takes a new name.
pub const TEXT_FONT: &str = "skribble-noto.woff2";

/// The mono face's file name under the admin's `/assets`.
pub const MONO_FONT: &str = "skribble-mono-playful.woff2";

/// One token's light and dark values, for the parts of a page that take
/// colours rather than classes.
///
/// # Panics
///
/// When no token has that name.
#[must_use]
pub(crate) fn values(name: &str) -> (&'static str, &'static str) {
	TOKENS.iter().find(|token| token.name == name).map_or_else(
		|| panic!("no colour token is named {name}"),
		|token| (token.light, token.dark),
	)
}

fn declarations(dark: bool) -> String {
	TOKENS.iter().fold(String::new(), |mut css, token| {
		let _ = write!(
			css,
			"--admin-{}:{};",
			token.name,
			if dark { token.dark } else { token.light }
		);
		css
	})
}

/// The custom properties for both appearances.
#[must_use]
pub fn tokens_css() -> String {
	let light = declarations(false);
	let dark = declarations(true);
	format!(
		":root{{{FONTS}{light}--admin-dots:13%;color-scheme:light}}@media \
		 (prefers-color-scheme:dark){{:root:not([data-lk-appearance=light]){{{dark}--admin-dots:8%;\
		 color-scheme:dark}}}}:root[data-lk-appearance=dark]{{{dark}--admin-dots:8%;color-scheme:\
		 dark}}"
	)
}

/// The page behind everything, and the face everything that isn't code is
/// set in.
pub const PAGE: &str =
	"bg-[var(--admin-paper)] text-[var(--admin-ink)] font-[var(--admin-font-text)]";
/// A code line or plan row a plan row linked: a mint wash with a rule.
pub const LINKED: &str = "bg-[var(--admin-mint)]/20 border-l-[3px] border-[var(--admin-mint)]";
/// A card: surface, the surface pen's edge, rounded, padded.
pub const CARD: &str = "flex-col gap-3 rounded-xl border border-[var(--admin-line-strong)] \
                        bg-[var(--admin-surface)] p-4 md:p-5";
/// A card's header row, which wraps so a long Workings label drops a line.
pub const CARD_HEADER: &str = "flex-row flex-wrap items-center gap-2";
/// A card's title: a step up in size, in ink.
pub const CARD_TITLE: &str = "text-lg leading-snug text-[var(--admin-ink)]";
/// A page title.
pub const PAGE_TITLE: &str = "text-3xl leading-tight text-[var(--admin-ink)]";
/// Body text. The drawn face's strokes need 15px to stay crisp.
pub const BODY: &str = "text-[15px] leading-normal text-[var(--admin-ink)]";
/// Secondary text.
pub const SECONDARY: &str = "text-[15px] leading-normal text-[var(--admin-ink-2)]";
/// Muted text: timestamps, captions, placeholders.
pub const MUTED: &str = "text-[15px] leading-normal text-[var(--admin-ink-3)]";
/// A small label: axis ticks, table headers, timestamps.
pub const LABEL: &str = "text-[13px] text-[var(--admin-ink-3)]";
/// A group label in capitals, as the rail and diff groups use: the mono
/// face, like a stamp.
pub const GROUP_LABEL: &str =
	"font-[var(--admin-font-mono)] text-[12px] tracking-wider text-[var(--admin-ink-3)]";
/// A stat tile's hero number, in the mono face, whose figures always line
/// up.
pub const HERO_NUMBER: &str =
	"font-[var(--admin-font-mono)] text-3xl leading-none tabular-nums text-[var(--admin-ink)]";
/// Inline code on paper.
pub const CODE: &str = "font-[var(--admin-font-mono)] text-[13px] text-[var(--admin-ink)]";

/// The primary button: sun in an ink frame. Sits on
/// [`BUTTON_PRIMARY_BLOCK`].
pub const BUTTON_PRIMARY: &str = "relative flex-row items-center justify-center gap-2 rounded-lg \
                                  border-2 border-[var(--admin-ink)] bg-[var(--admin-button)] \
                                  px-4 py-2 text-[15px] text-[var(--admin-button-text)] \
                                  cursor-pointer transition-transform duration-75 \
                                  active:translate-x-1 active:translate-y-1";
/// The hard offset block behind a primary button.
pub const BUTTON_PRIMARY_BLOCK: &str =
	"absolute inset-0 translate-x-1 translate-y-1 rounded-lg bg-[var(--admin-block)]";
/// A secondary button: surface in the action pen.
pub const BUTTON_SECONDARY: &str = "flex-row items-center justify-center gap-2 rounded-lg \
                                    border-[1.5px] border-[var(--admin-action-line)] \
                                    bg-[var(--admin-surface)] px-4 py-2 text-[15px] text-[var(--admin-ink)] \
                                    cursor-pointer hover:bg-[var(--admin-sunken)]";
/// A quiet button: text only.
pub const BUTTON_QUIET: &str = "flex-row items-center gap-2 rounded-lg px-3 py-2 text-[15px] \
                                text-[var(--admin-ink-2)] cursor-pointer \
                                hover:bg-[var(--admin-sunken)]";
/// A danger button: bad text and border, filled only inside a confirm.
pub const BUTTON_DANGER: &str = "flex-row items-center justify-center gap-2 rounded-lg \
                                 border-[1.5px] border-[var(--admin-bad)] \
                                 bg-[var(--admin-surface)] px-4 py-2 text-[15px] text-[var(--admin-bad)] cursor-pointer";
/// The button that confirms what can't be undone: bad fill, its own ink on it.
pub const BUTTON_DANGER_FILLED: &str = "flex-row items-center justify-center gap-2 rounded-lg \
                                        border-[1.5px] border-[var(--admin-bad)] \
                                        bg-[var(--admin-bad)] px-4 py-2 text-[15px] \
                                        text-[var(--admin-on-bad)] cursor-pointer";

/// The mint tab at rest: the machinery's door on every card.
pub const MINT_TAB: &str = "flex-row items-center gap-1.5 rounded-full border \
                            border-[var(--admin-mint-text)] bg-[var(--admin-mint-wash)] py-0.5 \
                            pl-1.5 pr-2.5 text-[13px] text-[var(--admin-mint-text)] \
                            cursor-pointer overflow-hidden max-w-full";
/// The tilted mint piece inside a tab.
pub const MINT_PIECE: &str = "h-3 w-3 shrink-0 rounded-[3px] bg-[var(--admin-mint)] -rotate-12 \
                              transition-transform duration-200";
/// The source label inside a mint tab, shown in Workings mode.
pub const MINT_SOURCE: &str =
	"truncate font-[var(--admin-font-mono)] text-[12px] text-[var(--admin-ink-2)]";
/// The mint tab outside Workings mode: the words alone.
pub const MINT_TAB_QUIET: &str = "flex-row items-center gap-1.5 rounded-full border \
                                  border-transparent bg-transparent py-0.5 pl-1.5 pr-2.5 text-[13px] \
                                  text-[var(--admin-mint-text)] cursor-pointer \
                                  overflow-hidden max-w-full";
/// The mint tab of the open drawer: filled mint.
pub const MINT_TAB_OPEN: &str = "flex-row items-center gap-1.5 rounded-full border \
                                 border-[var(--admin-mint-text)] bg-[var(--admin-mint)] py-0.5 pl-1.5 \
                                 pr-2.5 text-[13px] text-[var(--admin-on-mint)] cursor-pointer \
                                 overflow-hidden max-w-full";
/// The piece inside the open drawer's tab, upright.
pub const MINT_PIECE_OPEN: &str =
	"h-3 w-3 shrink-0 rounded-[3px] bg-[var(--admin-on-mint)] transition-transform duration-200";
/// The source label inside the open drawer's tab.
pub const MINT_SOURCE_OPEN: &str =
	"truncate font-[var(--admin-font-mono)] text-[12px] text-[var(--admin-on-mint)]";
/// The card whose drawer is open.
pub const CARD_OPEN: &str = "flex-col gap-3 rounded-xl border border-[var(--admin-mint-text)] \
                             bg-[var(--admin-surface)] p-4 md:p-5";

/// The Workings drawer: always ink.
pub const UNDERSIDE: &str = "flex-col bg-[var(--admin-underside)] text-[var(--admin-on-underside)]";
/// A code block in the drawer.
pub const CODE_BLOCK: &str = "relative flex-col rounded-[10px] border \
                              border-[var(--admin-underside-line)] bg-[var(--admin-underside-well)] py-2.5 \
                              overflow-hidden";
/// A code block on paper.
pub const CODE_BLOCK_PAPER: &str = "relative flex-col rounded-[10px] border \
                                    border-[var(--admin-line-strong)] bg-[var(--admin-sunken)] py-2.5 \
                                    overflow-hidden";

/// A margin note: the drawn face on mint wash, with a mint pencil line.
pub const NOTE: &str = "flex-row items-start gap-3 rounded-[10px] border-l-[3px] \
                        border-[var(--admin-mint)] bg-[var(--admin-mint-wash)] px-3 py-2";
/// The handwriting inside a margin note.
pub const NOTE_TEXT: &str = "flex-1 text-[16px] leading-snug text-[var(--admin-ink-2)]";

/// The outline of a control you write in or choose from: the control pen.
/// Add its fill, padding and type.
pub const CONTROL: &str = "rounded-lg border-[1.5px] border-[var(--admin-control-line)]";
/// A small button beside or inside something else, such as Copy.
pub const BUTTON_SMALL: &str = "rounded-md border-[1.5px] border-[var(--admin-control-line)] \
                                bg-[var(--admin-surface)] px-2 py-0.5 text-[13px] \
                                text-[var(--admin-ink-2)] cursor-pointer";
/// A radio at rest.
pub const RADIO: &str = "h-4 w-4 shrink-0 rounded-full border-2 border-[var(--admin-control-line)]";
/// The chosen radio: a thick ink ring, not colour alone.
pub const RADIO_CHOSEN: &str =
	"h-4 w-4 shrink-0 rounded-full border-[5px] border-[var(--admin-ink)]";

/// A pill-shaped chip.
pub const CHIP: &str = "flex-row items-center gap-1.5 rounded-full border \
                        border-[var(--admin-line-strong)] bg-[var(--admin-surface)] px-2.5 py-0.5 \
                        text-[13px] text-[var(--admin-ink-2)]";

/// The colour class for a chart series slot, from 1 to 6.
#[must_use]
pub fn series(slot: usize) -> &'static str {
	match slot {
		1 => "text-[var(--admin-series-1)]",
		2 => "text-[var(--admin-series-2)]",
		3 => "text-[var(--admin-series-3)]",
		4 => "text-[var(--admin-series-4)]",
		5 => "text-[var(--admin-series-5)]",
		6 => "text-[var(--admin-series-6)]",
		_ => "text-[var(--admin-ink-3)]",
	}
}

#[cfg(test)]
mod tests {
	use leptoskit::prelude::Tailwind;

	use super::*;

	#[test]
	fn every_class_compiles() {
		for class in [
			LINKED,
			PAGE,
			CARD,
			CARD_HEADER,
			CARD_TITLE,
			PAGE_TITLE,
			BODY,
			SECONDARY,
			MUTED,
			LABEL,
			GROUP_LABEL,
			HERO_NUMBER,
			CODE,
			BUTTON_PRIMARY,
			BUTTON_PRIMARY_BLOCK,
			BUTTON_SECONDARY,
			BUTTON_QUIET,
			BUTTON_DANGER,
			BUTTON_DANGER_FILLED,
			MINT_TAB,
			MINT_PIECE,
			MINT_SOURCE,
			MINT_TAB_QUIET,
			MINT_TAB_OPEN,
			MINT_PIECE_OPEN,
			MINT_SOURCE_OPEN,
			CARD_OPEN,
			UNDERSIDE,
			CODE_BLOCK,
			CODE_BLOCK_PAPER,
			NOTE,
			NOTE_TEXT,
			CONTROL,
			BUTTON_SMALL,
			RADIO,
			RADIO_CHOSEN,
			CHIP,
		] {
			Tailwind::parse(class).unwrap_or_else(|error| panic!("{error}"));
		}

		for slot in 0..=7 {
			Tailwind::parse(series(slot)).unwrap();
		}
	}

	#[test]
	fn tokens_have_both_appearances() {
		let css = tokens_css();
		assert!(css.contains("--admin-paper:#ffffff;"));
		assert!(css.contains("--admin-paper:#181232;"));
		assert!(css.contains(":root[data-lk-appearance=dark]"));
	}
}
