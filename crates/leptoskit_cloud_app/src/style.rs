//! The console's tokens and the classes every screen is built from
//! (`docs/agents/cloud-design.md` §4).
//!
//! Screens never spell a colour: they use these constants, which read the
//! `--cloud-*` custom properties. In the browser [`tokens_css`] defines each
//! property once for the light appearance and once for the dark one,
//! following leptoskit's rule: the device's setting, unless the root element
//! carries `data-lk-appearance`. Off the web, and in tests, [`install`] puts
//! one appearance's values in leptoskit's [`Theme`], which is all a native
//! surface reads.
//!
//! The constants that carry over from `leptoskit_admin::style` keep its names
//! and classes with `--admin-` renamed to `--cloud-`, so moving both into a
//! shared crate later is mechanical.

use std::fmt::Write as _;

use leptoskit::native::Color;
use leptoskit::prelude::Theme;

/// One colour token: its name and its light and dark values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token {
	/// The property's name after `--cloud-`.
	pub name: &'static str,
	/// The value in the light appearance.
	pub light: &'static str,
	/// The value in the dark appearance.
	pub dark: &'static str,
}

const fn token(name: &'static str, light: &'static str, dark: &'static str) -> Token {
	Token { name, light, dark }
}

/// Cloud roles in the shared paper and ink palette, Skribble's Notebook look
/// (see `docs/agents/design-language.md`, Colour).
pub const TOKENS: &[Token] = &[
	// Mixes are worked out ahead, for native too. Secondary ink is 80% ink on
	// paper, and the Workings wash is the shared mint tint: 20% mint on paper
	// in light, Skribble's own night tint in dark.
	token("paper", "#ffffff", "#181232"),
	token("surface", "#fef0fc", "#211a41"),
	token("sunken", "#ffddef", "#342556"),
	// The three pens' lines, after the decorative hairline: a surface's edge
	// (46% ink, 1px), a control's (70%, 1.5px), and a secondary button's (85%,
	// 1.5px). A primary action and a selection are 2px, in full ink.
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
	token("mint-text", "#007048", "#2feda1"),
	token("mint-wash", "#e1fcec", "#152d52"),
	// The mark keeps the brand's own colours, as on the website and in the
	// browser's tab (`assets/favicon.svg`).
	token("mark-ember", "#e5304f", "#ff5a73"),
	token("mark-warm", "#ff7a45", "#ff8a5c"),
	token("mark-mint", "#14bf9b", "#5ef2c2"),
	// The back of a card always uses the dark face, even in daylight.
	token("underside", "#2a1a40", "#2a1a40"),
	token("underside-line", "#474266", "#474266"),
	token("underside-well", "#181232", "#181232"),
	token("on-underside", "#ffffff", "#ffffff"),
	token("on-underside-2", "#bcb1d3", "#bcb1d3"),
	token("button", "#fadb2c", "#fadb2c"),
	token("button-text", "#2a1a40", "#181232"),
	token("sheet", "#ffffff", "#211a41"),
	token("rule", "#dfcde3", "#474266"),
	token("block", "#2a1a40", "#ffffff"),
	token("pen", "#27348b", "#a9b4ff"),
	token("good", "#007048", "#4ad496"),
	token("warn", "#86520c", "#fadb2c"),
	token("bad", "#ba3535", "#f7857d"),
	token("info", "#6c5984", "#bcb1d3"),
];

/// The sign-in screens' colours (`leptoskit::auth_ui`'s roles, read from
/// `--lk-auth-<role>`) as the console's tokens, so the account page's
/// drop-in panel is drawn in the console's paper and ink, and follows its
/// light and dark switch.
pub const AUTH_ROLES: &[(&str, &str)] = &[
	("background", "paper"),
	("foreground", "ink"),
	("card", "surface"),
	("card-foreground", "ink"),
	("muted", "sunken"),
	("muted-foreground", "ink-2"),
	("primary", "button"),
	("primary-foreground", "button-text"),
	("secondary", "sunken"),
	("secondary-foreground", "ink"),
	("destructive", "bad"),
	("destructive-foreground", "surface"),
	("success", "good"),
	("border", "line-strong"),
	("input", "control-line"),
];

/// The faces: Skribble Noto for everything you read, and Skribble Mono for
/// code, identifiers, figures, capitals labels and stamps. The text face
/// draws no arrows, so its stack borrows the mono's. Each falls back to the
/// system's face for the characters its subset leaves out, and while it
/// loads.
const FONTS: &str = r#"
--cloud-sans:-apple-system,BlinkMacSystemFont,"Segoe UI",Roboto,"Noto Sans","Helvetica Neue",Arial,system-ui,sans-serif;
--cloud-mono:ui-monospace,"SFMono-Regular",Menlo,"DejaVu Sans Mono",Consolas,monospace;
--cloud-font-text:"Skribble Noto","Skribble Arrows",var(--cloud-sans);
--cloud-font-mono:"Skribble Mono",var(--cloud-mono);
"#;

/// Where the server serves the two faces, which [`fonts_css`] names.
pub const FONT_PATH: &str = "/_leptoskit/fonts";

/// The mono face's file name under [`FONT_PATH`]. Browsers keep a face for a
/// year, so a new cut of either takes a new name.
pub const MONO_FONT: &str = "skribble-mono-playful.woff2";

/// The text face's file name under [`FONT_PATH`].
pub const TEXT_FONT: &str = "skribble-noto.woff2";

/// Where the server serves the console's mark, the browser's tab icon.
pub const FAVICON_PATH: &str = "/_leptoskit/favicon.svg";

/// Which appearance's values to use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Appearance {
	/// Paper and ink.
	Light,
	/// Ink and paper.
	Dark,
}

impl Token {
	/// The value in `appearance`.
	#[must_use]
	pub const fn value(&self, appearance: Appearance) -> &'static str {
		match appearance {
			Appearance::Light => self.light,
			Appearance::Dark => self.dark,
		}
	}
}

fn declarations(appearance: Appearance) -> String {
	TOKENS.iter().fold(String::new(), |mut css, token| {
		let _ = write!(css, "--cloud-{}:{};", token.name, token.value(appearance));
		css
	})
}

/// The custom properties for both appearances, for the document's head.
#[must_use]
pub fn tokens_css() -> String {
	let light = declarations(Appearance::Light);
	let dark = declarations(Appearance::Dark);
	// The sign-in screens' roles name the console's tokens, which change
	// with the appearance, so they're declared once.
	let roles = AUTH_ROLES
		.iter()
		.fold(String::new(), |mut css, (role, token)| {
			let _ = write!(css, "--lk-auth-{role}:var(--cloud-{token});");
			css
		});
	format!(
		":root{{{FONTS}{roles}{light}--cloud-dots:13%;color-scheme:light}}@media \
		 (prefers-color-scheme:dark){{:root:not([data-lk-appearance=light]){{{dark}\
		 --cloud-dots:8%;color-scheme:dark}}}}:root[data-lk-appearance=dark]{{{dark}\
		 --cloud-dots:8%;color-scheme:dark}}"
	)
}

/// The two Skribble faces, served by the console's server.
#[must_use]
pub fn fonts_css() -> String {
	format!(
		"@font-face{{font-family:\"Skribble Mono\";src:url({FONT_PATH}/{MONO_FONT}) \
		 format(\"woff2\");font-display:swap}}@font-face{{font-family:\"Skribble \
		 Noto\";src:url({FONT_PATH}/{TEXT_FONT}) \
		 format(\"woff2\");font-display:swap}}@font-face{{font-family:\"Skribble \
		 Arrows\";src:url({FONT_PATH}/{MONO_FONT}) \
		 format(\"woff2\");font-display:swap;unicode-range:U+2190-2199}}"
	)
}

/// Everything the document's head carries: the tokens, the faces, and the
/// page itself on paper, so nothing flashes white before the console draws.
/// The faces ship one weight each, and the browser never fakes a bolder one:
/// hierarchy is size, ink and face (`docs/agents/cloud-design.md` §4, Type).
///
/// A rounded control is clipped to its corners, which would cut its focus
/// ring away, so a focused one and what holds it aren't. The ring takes the place of
/// [`FOCUS_RING`]'s, which other platforms draw.
#[must_use]
pub fn document_css() -> String {
	const PAGE_CSS: &str = r#"
html,body {
	margin:0;
	background:var(--cloud-paper);
	color:var(--cloud-ink);
	font-family:var(--cloud-font-text);
	font-synthesis:none;
}
:is(#cloud-paper,#cloud-desk) {
	background-image:radial-gradient(color-mix(in srgb,var(--cloud-ink) var(--cloud-dots),transparent) 1px,transparent 1px);
	background-size:24px 24px;
}
@supports (height:100dvh) {
	#cloud-paper,#cloud-viewport { height:100dvh }
	#cloud-desk { min-height:100dvh }
}
::placeholder { color:var(--cloud-ink-3); opacity:1 }
[data-lk-style]:focus-visible {
	outline:3px dashed var(--cloud-ember-text);
	outline-offset:4px;
	clip-path:none!important;
}
[data-lk-style]:has(>:focus-visible) { clip-path:none!important }
[class~="rounded-[10px]"][class~="border-[var(--cloud-ember-text)]"] { border-color:transparent!important }
:root[data-lettering=plain] {
	--cloud-font-text:var(--cloud-sans);
	--cloud-font-mono:var(--cloud-mono);
}
:root[data-lettering=plain] :is(#cloud-paper,#cloud-desk) { background-image:none }
@media (prefers-contrast:more),(forced-colors:active) {
	:root {
		--cloud-font-text:var(--cloud-sans);
		--cloud-font-mono:var(--cloud-mono);
	}
	:is(#cloud-paper,#cloud-desk) { background-image:none }
}
"#;

	format!("{}{}{PAGE_CSS}", tokens_css(), fonts_css())
}

/// Puts `appearance`'s values in leptoskit's [`Theme`], for a native surface
/// or a test. The browser reads [`tokens_css`] instead, which follows the
/// device's setting.
pub fn install(appearance: Appearance) {
	for token in TOKENS {
		if let Some(color) = Color::hex(token.value(appearance)) {
			Theme::set_color(format!("--cloud-{}", token.name), color);
		}
	}

	for (role, name) in AUTH_ROLES {
		if let Some(color) = TOKENS
			.iter()
			.find(|token| token.name == *name)
			.and_then(|token| Color::hex(token.value(appearance)))
		{
			Theme::set_color(format!("--lk-auth-{role}"), color);
		}
	}
}

// Carried over from the admin, renamed.

/// The page behind everything.
pub const PAGE: &str = "bg-[var(--cloud-paper)] text-[var(--cloud-ink)]";
/// A card: surface, the surface pen's edge, rounded, padded.
pub const CARD: &str = "flex-col gap-3 rounded-xl border border-[var(--cloud-line-strong)] \
                        bg-[var(--cloud-surface)] p-4 md:p-5";
/// A card's header row, which wraps so a long Workings label drops a line.
pub const CARD_HEADER: &str = "flex-row flex-wrap items-center gap-2";
/// The face everything that isn't code is set in, on each frame's root.
pub const TEXT_FACE: &str = "font-[var(--cloud-font-text)]";
/// The face for code and identifiers, such as a field that takes a code.
pub const MONO: &str = "font-[var(--cloud-font-mono)]";
/// A card's title: a step up in size, in ink.
pub const CARD_TITLE: &str = "text-lg leading-snug text-[var(--cloud-ink)]";
/// A page title.
pub const PAGE_TITLE: &str = "text-3xl leading-tight text-[var(--cloud-ink)]";
/// Body text. The drawn face's strokes need 15px to stay crisp.
pub const BODY: &str = "text-[15px] leading-normal text-[var(--cloud-ink)]";
/// Secondary text.
pub const SECONDARY: &str = "text-[15px] leading-normal text-[var(--cloud-ink-2)]";
/// Muted text: timestamps, captions.
pub const MUTED: &str = "text-[15px] leading-normal text-[var(--cloud-ink-3)]";
/// A small label for timestamps, field labels and fine print.
pub const LABEL: &str = "text-[14px] leading-snug text-[var(--cloud-ink-2)]";
/// A group label in capitals, as the rail uses: the mono face, like a stamp.
pub const GROUP_LABEL: &str = "font-[var(--cloud-font-mono)] text-[13px] sm:text-[12px] \
                               tracking-wider text-[var(--cloud-ink-3)]";
/// A hero number, in the mono face, whose figures always line up.
pub const HERO_NUMBER: &str =
	"font-[var(--cloud-font-mono)] text-3xl leading-none tabular-nums text-[var(--cloud-ink)]";
/// Inline code on paper.
pub const CODE: &str =
	"font-[var(--cloud-font-mono)] text-[13px] leading-relaxed text-[var(--cloud-ink)]";

/// The primary button: sun in an ink frame. Sits on
/// [`BUTTON_PRIMARY_BLOCK`].
pub const BUTTON_PRIMARY: &str = "relative min-h-11 flex-row items-center justify-center gap-2 rounded-lg border-2 \
	 border-[var(--cloud-ink)] bg-[var(--cloud-button)] px-4 py-2 text-[15px] \
	 text-[var(--cloud-button-text)] cursor-pointer transition-transform duration-75 \
	 active:translate-x-1 active:translate-y-1";
/// The hard offset block behind a primary button.
pub const BUTTON_PRIMARY_BLOCK: &str =
	"absolute inset-0 translate-x-1 translate-y-1 rounded-lg bg-[var(--cloud-block)]";
/// A secondary button: surface in the action pen.
pub const BUTTON_SECONDARY: &str = "min-h-11 flex-row items-center justify-center gap-2 rounded-lg border-[1.5px] \
	 border-[var(--cloud-action-line)] bg-[var(--cloud-surface)] px-4 py-2 text-[15px] \
	 text-[var(--cloud-ink)] cursor-pointer hover:bg-[var(--cloud-sunken)]";
/// A compact outlined action for inline controls and alternative sign-in methods.
pub const BUTTON_QUIET: &str = "min-h-11 min-w-11 flex-row items-center justify-center gap-2 \
                                rounded-lg border-[1.5px] border-[var(--cloud-control-line)] px-2.5 py-2 \
                                text-[15px] text-[var(--cloud-pen)] cursor-pointer \
                                hover:bg-[var(--cloud-sunken)]";
/// A danger button: bad text and border.
pub const BUTTON_DANGER: &str = "min-h-11 flex-row items-center justify-center gap-2 rounded-lg \
                                 border-[1.5px] border-[var(--cloud-bad)] bg-[var(--cloud-surface)] px-4 \
                                 py-2 text-[15px] text-[var(--cloud-bad)] cursor-pointer";
/// A quiet danger button: bad text only, such as "Not me, deny".
pub const BUTTON_DANGER_QUIET: &str = "min-h-11 flex-row items-center gap-2 rounded-lg px-3 py-2 \
                                       text-[15px] text-[var(--cloud-bad)] cursor-pointer \
                                       hover:bg-[var(--cloud-sunken)]";

/// The mint tab at rest: the door to a card's back.
pub const MINT_TAB: &str = "min-h-11 justify-center rounded-full cursor-pointer max-w-full \
                            hover:bg-[var(--cloud-mint-wash)]";
/// The visible tab stays compact inside the full touch target.
pub const MINT_FACE: &str = "flex-row items-center gap-1.5 rounded-full border \
                             border-[var(--cloud-mint-text)] bg-[var(--cloud-mint-wash)] py-1 \
                             pl-2 pr-2.5 text-[13px] text-[var(--cloud-mint-text)]";
/// The tilted mint piece inside a tab.
pub const MINT_PIECE: &str = "h-3 w-3 shrink-0 rounded-[3px] bg-[var(--cloud-mint)] -rotate-12";

/// The back of a card: always ink.
pub const UNDERSIDE: &str = "flex-col gap-3 rounded-xl bg-[var(--cloud-underside)] p-4 md:p-5";
/// Text on the back of a card.
pub const UNDERSIDE_TEXT: &str = "text-[15px] leading-normal text-[var(--cloud-on-underside)]";
/// A label on the back of a card.
pub const UNDERSIDE_LABEL: &str = "text-[13px] leading-snug text-[var(--cloud-on-underside-2)]";
/// A title on the back of a card.
pub const UNDERSIDE_TITLE: &str = "text-lg leading-snug text-[var(--cloud-on-underside)]";
/// A button on the back of a card: light text on ink, with a boundary
/// that reads against it.
pub const UNDERSIDE_BUTTON: &str = "min-h-11 flex-row items-center justify-center gap-2 \
                                    rounded-lg border-[1.5px] border-[var(--cloud-on-underside-2)] px-4 py-2 text-[15px] \
                                    text-[var(--cloud-on-underside)] cursor-pointer hover:bg-[var(--cloud-underside-line)]";
/// A row in a list after the first: a hairline above it.
pub const ROW_RULE: &str = "border-t border-[var(--cloud-line)] pt-3";
/// A value in the mono face on the back of a card, such as a code shown
/// once.
pub const UNDERSIDE_CODE: &str =
	"font-[var(--cloud-font-mono)] text-[15px] leading-relaxed text-[var(--cloud-on-underside)]";
/// A code block on the back of a card.
pub const CODE_BLOCK: &str = "relative flex-col rounded-[10px] border \
                              border-[var(--cloud-underside-line)] bg-[var(--cloud-underside-well)] py-2.5 \
                              overflow-hidden";
/// A code block on paper.
pub const CODE_BLOCK_PAPER: &str = "relative flex-col gap-2 rounded-[10px] border \
                                    border-[var(--cloud-line-strong)] bg-[var(--cloud-sunken)] p-3";

/// A pill-shaped chip.
pub const CHIP: &str = "min-h-11 flex-row items-center gap-1.5 rounded-full px-1 text-[13px] \
                        text-[var(--cloud-ink-2)]";
/// The visible pill inside a [`CHIP`]'s target.
pub const CHIP_FACE: &str = "flex-row items-center gap-1.5 rounded-full border \
                             border-[var(--cloud-line-strong)] bg-[var(--cloud-surface)] px-2.5 \
                             py-0.5";

// New in the cloud.

/// The whole console: the top bar, the rail and content, the tab bar.
pub const SHELL: &str = "h-screen flex-col bg-[var(--cloud-paper)] text-[var(--cloud-ink)] \
                         font-[var(--cloud-font-text)]";
/// The top bar.
pub const TOP_BAR: &str = "h-12 sm:h-14 shrink-0 flex-row items-center gap-1 sm:gap-2 \
                           px-2 sm:px-4 bg-[var(--cloud-surface)]";
/// A link up to the project or organisation. Long names yield to the controls.
pub const BREADCRUMB: &str = "min-h-11 min-w-11 flex-row items-center shrink rounded-lg px-1 \
                              cursor-pointer hover:bg-[var(--cloud-sunken)]";
/// A 1px rule across the page.
pub const RULE_ACROSS: &str = "h-px w-full shrink-0 bg-[var(--cloud-line)]";
/// A 1px rule down the page.
pub const RULE_DOWN: &str = "w-px h-full shrink-0 bg-[var(--cloud-line)]";
/// The rail: icons on tablets, full width on desktops, hidden on phones.
pub const RAIL: &str =
	"hidden sm:flex w-16 lg:w-60 shrink-0 flex-col gap-1 px-2 py-3 bg-[var(--cloud-surface)]";
/// A rail entry. Its border is there but clear, so the current one's
/// outline shifts nothing.
pub const RAIL_ITEM: &str = "min-h-11 shrink-0 flex-row items-center gap-3 rounded-lg border-2 cursor-pointer \
                             border-transparent px-3 text-[15px] text-[var(--cloud-ink-2)] \
                             hover:bg-[var(--cloud-sunken)]";
/// The rail entry for the page you're on: outlined and filled, in ink, not
/// colour alone.
pub const RAIL_ITEM_CURRENT: &str = "min-h-11 shrink-0 flex-row items-center gap-3 rounded-lg border-2 cursor-pointer \
                                     border-[var(--cloud-ink)] bg-[var(--cloud-sunken)] \
                                     px-3 text-[15px] text-[var(--cloud-ink)]";
/// A rail entry's words, hidden on tablets where the rail is icons.
pub const RAIL_WORDS: &str = "hidden lg:flex flex-1 truncate";
/// The phones' tab bar.
pub const TAB_BAR: &str =
	"flex sm:hidden min-h-16 shrink-0 flex-row items-stretch bg-[var(--cloud-surface)] pb-safe";
/// A tab.
pub const TAB: &str = "flex-1 min-h-16 flex-col items-center justify-center gap-1 text-[13px] \
	 cursor-pointer text-[var(--cloud-ink-3)]";
/// The tab for the page you're on: ink, under the bar.
pub const TAB_CURRENT: &str = "flex-1 min-h-16 flex-col items-center justify-center gap-1 text-[13px] \
	 cursor-pointer text-[var(--cloud-ink)]";
/// The 2px ink bar above the current tab's icon.
pub const TAB_BAR_MARK: &str = "h-0.5 w-8 rounded-full bg-[var(--cloud-ink)]";
/// The same space above the other tabs' icons, so nothing shifts.
pub const TAB_BAR_SPACE: &str = "h-0.5 w-8";
/// The content column.
pub const CONTENT: &str =
	"self-center px-4 md:px-6 xl:px-8 py-6 lg:py-8 gap-8 max-w-[1200px] w-full";
/// A text field.
pub const INPUT: &str = "min-h-11 rounded-lg border-[1.5px] border-[var(--cloud-control-line)] \
                         bg-[var(--cloud-sunken)] px-3 text-base sm:text-[15px] text-[var(--cloud-ink)]";
/// A text field whose value is wrong.
pub const INPUT_ERROR: &str = "min-h-11 rounded-lg border-2 border-[var(--cloud-bad)] \
                               bg-[var(--cloud-sunken)] px-3 text-base sm:text-[15px] text-[var(--cloud-ink)]";
/// The production pill.
pub const PILL_PRODUCTION: &str = "rounded-full px-2 py-0.5 text-[13px] \
                                   bg-[var(--cloud-ember-fill)] text-[var(--cloud-on-ember)]";
/// The staging pill.
pub const PILL_STAGING: &str = "rounded-full px-2 py-0.5 text-[13px] border \
                                border-[var(--cloud-ember-text)] text-[var(--cloud-ember-text)]";
/// A preview environment's pill.
pub const PILL_PREVIEW: &str =
	"rounded-full px-2 py-0.5 text-[13px] bg-[var(--cloud-sunken)] text-[var(--cloud-ink-2)]";
/// A margin note: mint wash with a 3px mint pencil line as its first child.
pub const NOTE: &str =
	"flex-row items-stretch gap-3 rounded-[10px] bg-[var(--cloud-mint-wash)] p-3";
/// A margin note's pencil line.
pub const NOTE_LINE: &str = "w-[3px] rounded-full bg-[var(--cloud-mint)]";
/// The hand inside a margin note.
pub const NOTE_TEXT: &str = "flex-1 text-[16px] leading-snug text-[var(--cloud-ink-2)]";
/// A placeholder while something loads. It never shimmers.
pub const SKELETON: &str = "rounded-lg bg-[var(--cloud-sunken)]";
/// The focus ring's wrapper while its control is focused.
pub const FOCUS_RING: &str = "rounded-[10px] border-2 border-[var(--cloud-ember-text)]";
/// The focus ring's wrapper otherwise: the same width, so nothing shifts.
pub const FOCUS_RING_OFF: &str = "rounded-[10px] border-2 border-transparent";
/// The smallest a pressable gets.
pub const TARGET: &str = "min-h-11 min-w-11 shrink-0 items-center justify-center";
/// First-run display: the text face, large.
pub const DISPLAY: &str = "text-[28px] sm:text-[36px] leading-[1.15] text-[var(--cloud-ink)]";
/// A plain text link, drawn with [`LINK_LINE`] under it.
pub const LINK: &str = "text-[15px] text-[var(--cloud-ink)] hover:text-[var(--cloud-ember-text)]";
/// The pencil line under a link: the cue that isn't colour.
pub const LINK_LINE: &str = "h-[1.5px] w-full rounded-full bg-[var(--cloud-ink-2)]";
/// What went wrong with a field, under it.
pub const FIELD_ERROR: &str = "text-[15px] leading-normal text-[var(--cloud-bad)]";
/// A choice in a radio group, at rest.
pub const CHOICE: &str = "min-h-11 flex-row items-center gap-2 rounded-lg border-[1.5px] \
                          border-[var(--cloud-control-line)] bg-[var(--cloud-surface)] px-4 \
                          text-[15px] text-[var(--cloud-ink-2)]";
/// The chosen one: a heavier ink outline and a ✓, not colour alone.
pub const CHOICE_SELECTED: &str = "min-h-11 flex-row items-center gap-2 rounded-lg border-2 \
                                   border-[var(--cloud-ink)] bg-[var(--cloud-surface)] px-4 \
                                   text-[15px] text-[var(--cloud-ink)]";
/// A keyboard key, such as the `/` beside the rail's filter.
pub const KEY: &str = "rounded-[4px] border border-[var(--cloud-line-strong)] bg-[var(--cloud-paper)] px-1.5 py-0.5 \
                       font-[var(--cloud-font-mono)] text-[13px] text-[var(--cloud-ink-3)]";
/// The product's name beside the mark.
pub const WORDMARK: &str = "text-lg leading-none text-[var(--cloud-ink)]";

// The sheet (§9.2).

/// The page a sheet sits on: the paper, centred.
pub const DESK: &str = "min-h-screen w-full items-center bg-[var(--cloud-paper)] px-4 py-8 \
                        sm:py-16 text-[var(--cloud-ink)]";
/// Reserve the block's 6px offset inside the frame, even on a full-width sheet.
pub const SHEET_FRAME: &str = "relative w-full max-w-md pr-1.5 pb-1.5";
/// A sheet of paper.
pub const SHEET: &str = "relative flex-col gap-5 rounded-[6px] border \
                         border-[var(--cloud-ink)] bg-[var(--cloud-sheet)] px-5 py-6 \
                         md:px-8 md:py-8";
/// The hard offset block under a sheet.
pub const SHEET_BLOCK: &str =
	"absolute top-1.5 left-1.5 right-0 bottom-0 rounded-[6px] bg-[var(--cloud-block)]";
/// A ruled line across a sheet.
pub const SHEET_RULE: &str = "h-px w-full bg-[var(--cloud-rule)]";
/// A stamp: mono capitals in a tilted box. Add a tone and a rotation.
pub const STAMP: &str = "flex-row items-center self-start rounded-[4px] border-2 px-1.5 py-0.5";
/// A stamp's words. The 2px box gives them their weight.
pub const STAMP_TEXT: &str =
	"font-[var(--cloud-font-mono)] text-[13px] sm:text-[12px] tracking-wider leading-none";
/// A sheet's large stamp's words.
pub const STAMP_TEXT_LARGE: &str =
	"font-[var(--cloud-font-mono)] text-[20px] tracking-wider leading-none";
/// The sheet's large stamp box.
pub const STAMP_LARGE: &str = "flex-row items-center self-start rounded-[4px] border-2 px-3 py-2";
/// A signature, in pen.
pub const SIGNATURE: &str = "text-[30px] leading-none text-[var(--cloud-pen)]";

/// A stamp's resting rotation, picked from `seed` so it never jiggles
/// between renders.
#[must_use]
pub fn stamp_rotation(seed: &str) -> &'static str {
	const ROTATIONS: [&str; 5] = [
		"-rotate-6",
		"-rotate-3",
		"-rotate-2",
		"rotate-2",
		"rotate-3",
	];
	let sum = seed.bytes().fold(0_usize, |sum, byte| {
		sum.wrapping_mul(31).wrapping_add(usize::from(byte))
	});
	ROTATIONS[sum % ROTATIONS.len()]
}

/// The resting rotation in degrees for the class [`stamp_rotation`] picks.
#[must_use]
pub fn stamp_degrees(class: &str) -> f32 {
	match class {
		"-rotate-6" => -6.0,
		"-rotate-3" => -3.0,
		"-rotate-2" => -2.0,
		"rotate-2" => 2.0,
		"rotate-3" => 3.0,
		_ => 0.0,
	}
}
