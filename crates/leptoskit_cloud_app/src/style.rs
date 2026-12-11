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

/// Every colour token. The values are the shared leptoskit palette
/// (`docs/agents/design-language.md`, Colour), the same paper, ink, coral,
/// sun and mint the website and docs draw with, under the console's own
/// names (`docs/agents/cloud-design.md` §4 maps one to the other).
pub const TOKENS: &[Token] = &[
	// Paper, from the page to the wells in it.
	token("paper", "#fffaf0", "#1b1720"),
	token("surface", "#fdf3e4", "#241e2b"),
	token("sunken", "#f6e6d8", "#32283a"),
	// The desk a sheet lies on: a shade under the sheet in light, the page
	// itself in dark, where the sheet is lifted toward the reader instead.
	token("desk", "#fdf3e4", "#1b1720"),
	// The desk's dot grid: ink at 13% in light and 8% in dark, as the
	// shared paper's.
	token("dot", "#34283f21", "#f3ebdf14"),
	// Rules: decorative hairlines, then edges a person must see.
	token("line", "#d9cdc1", "#463c4d"),
	token("control-line", "#8a7f96", "#827591"),
	// Ink: text, then secondary text (ink at 80% in paper, mixed in OKLab,
	// as the shared language mixes it), then quiet.
	token("ink", "#34283f", "#f3ebdf"),
	token("ink-2", "#584d60", "#c3bbb5"),
	token("ink-3", "#6f6273", "#b9adbd"),
	// Coral, the shared accent. Coral itself
	// is for marks and large text; coral text is for words at body size.
	// Light coral text is a shade under the shared `#b8432b` (4.45:1 on
	// sunken), so a link or ring holds 4.5:1 on every tint it sits on.
	token("coral", "#e2674d", "#f08e76"),
	token("coral-text", "#b2412a", "#f08e76"),
	// A link's line under the pointer: stronger, never weaker, as the
	// shared language has it: coral text in light, sun in dark.
	token("link-hover", "#b2412a", "#f2c14e"),
	// The focus ring: coral text in light, coral in dark, at least 3:1 on
	// every tint it can sit on.
	token("focus", "#b2412a", "#f08e76"),
	// Sun: the primary button's fill (`button`, lettered in `button-text`).
	token("sun", "#ffcc4d", "#f2c14e"),
	// A tap's wash on a touch screen: sun at 10%, painted under the words
	// (`TAP`), never over them as a browser's tap highlight is, so every
	// word on paper, surface or sunken keeps 4.5:1 while held (the least,
	// `good` on sunken in light, is 4.52:1).
	token("tap", "#ffcc4d1a", "#f2c14e1a"),
	// Lilac: a margin note's edge rule, never text.
	token("lilac", "#9c7bd4", "#b89ce6"),
	// Mint: machinery. The wash is for what just changed: mint at 18% in
	// the paper, mixed in OKLab (in OKLCH a pale mix takes the paper's hue,
	// not mint's), so a control's line keeps 3:1 on it.
	token("mint", "#3fb3a4", "#5cc8b8"),
	token("mint-wash", "#e0ede2", "#293338"),
	// The back of a card stays ink in both appearances.
	token("underside", "#34283f", "#34283f"),
	// What dims the page behind a dialog, in the palette's own values,
	// never a grey: the ink at 55% in light, the dark paper at 85% in dark.
	token("scrim", "#34283f8c", "#1b1720d9"),
	// Its edge: the ink itself on light paper; in dark, where the ink is
	// near the page, a line that shows the card is turned over.
	token("underside-edge", "#34283f", "#827591"),
	token("underside-line", "#827591", "#827591"),
	token("underside-well", "#2a2033", "#2a2033"),
	token("underside-hover", "#463c4d", "#463c4d"),
	token("on-underside", "#f3ebdf", "#f3ebdf"),
	token("on-underside-2", "#b9adbd", "#b9adbd"),
	// The primary button: sun, framed and lettered in ink.
	token("button", "#ffcc4d", "#f2c14e"),
	token("button-text", "#2a2033", "#1d1722"),
	token("button-line", "#34283f", "#f3ebdf"),
	// The release sheet and the sign-in sheets.
	token("sheet", "#fffaf0", "#241e2b"),
	token("rule", "#d9cdc1", "#463c4d"),
	token("block", "#34283f", "#f3ebdf"),
	token("pen", "#27348b", "#a9b4ff"),
	// State, always with an icon and a word. In light, a shade darker than
	// the shared language's, so a word holds 4.5:1 on sunken too (a row's
	// hover, a chosen option), not only on paper.
	token("good", "#1e7643", "#5fd08a"),
	token("warn", "#955800", "#e3b341"),
	token("bad", "#b8233f", "#ff8a9e"),
	token("info", "#6f6273", "#b9adbd"),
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
	("border", "line"),
	("input", "control-line"),
];

/// The faces: Skribble Noto Sketch for everything you read, and Skribble
/// Mono for code, identifiers, figures, capitals labels and stamps. The
/// sketch face draws no arrows, so its stack borrows the mono's (Skribble
/// Arrows) rather than the system's. Each falls back to the system's face
/// for the characters its files leave out, and while it loads.
const FONTS: &str = "--cloud-font-sketch:\"Skribble \
                     Sketch\",\"Skribble Arrows\",ui-sans-serif,system-ui,-apple-system,\"Segoe \
                     UI\",Roboto,\"Helvetica Neue\",sans-serif;--cloud-font-mono:\"Skribble \
                     Mono\",ui-monospace,\"SF Mono\",Menlo,monospace;";

/// Where the server serves the two faces, which [`fonts_css`] names.
pub const FONT_PATH: &str = "/_leptoskit/fonts";

/// The mono face's file name under [`FONT_PATH`].
pub const MONO_FONT: &str = "skribble-mono.woff2";

/// The sketch face's file name under [`FONT_PATH`].
pub const SKETCH_FONT: &str = "skribble-sketch.woff2";

/// The full mono face's file name under [`FONT_PATH`].
pub const MONO_FONT_FULL: &str = "skribble-mono-full.woff2";

/// The full sketch face's file name under [`FONT_PATH`].
pub const SKETCH_FONT_FULL: &str = "skribble-sketch-full.woff2";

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

/// The surface colour in `appearance`: the top bar's, which a phone's
/// browser bar takes.
#[must_use]
pub fn surface(appearance: Appearance) -> &'static str {
	TOKENS
		.iter()
		.find(|token| token.name == "surface")
		.map_or("#fdf3e4", |token| token.value(appearance))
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
		":root{{{FONTS}{roles}{light}color-scheme:light}}@media \
		 (prefers-color-scheme:dark){{:root:not([data-lk-appearance=light]){{{dark}color-scheme:\
		 dark}}}}:root[data-lk-appearance=dark]{{{dark}color-scheme:dark}}"
	)
}

/// The two Skribble faces, served by the console's server.
#[must_use]
pub fn fonts_css() -> String {
	format!(
		"@font-face{{font-family:\"Skribble Mono\";src:url({FONT_PATH}/{MONO_FONT}) \
		 format(\"woff2\");font-display:swap;unicode-range:{LATIN}}}@font-face{{font-family:\
		 \"Skribble Mono\";src:url({FONT_PATH}/{MONO_FONT_FULL}) format(\"woff2\");\
		 font-display:swap;unicode-range:{BEYOND_LATIN}}}@font-face{{font-family:\"Skribble \
		 Sketch\";src:url({FONT_PATH}/{SKETCH_FONT}) format(\"woff2\");font-display:swap;\
		 unicode-range:{SKETCH_LATIN}}}@font-face{{font-family:\"Skribble Sketch\";src:url(\
		 {FONT_PATH}/{SKETCH_FONT_FULL}) format(\"woff2\");font-display:swap;\
		 unicode-range:{BEYOND_LATIN}}}@font-face{{font-family:\"Skribble Arrows\";src:url(\
		 {FONT_PATH}/{MONO_FONT}) format(\"woff2\");font-display:swap;unicode-range:{ARROWS}}}"
	)
}

/// The characters the Latin cuts hold (`docs/src/assets/fonts/skribble/
/// readme.md`), which every page preloads.
const LATIN: &str = "U+0020-007E,U+00A0,U+00B7,U+2013-2014,U+2018-201D,U+2022,U+2026,U+2190-2199";

/// The sketch face's Latin cut: [`LATIN`] but the arrows, which it doesn't
/// draw.
const SKETCH_LATIN: &str = "U+0020-007E,U+00A0,U+00B7,U+2013-2014,U+2018-201D,U+2022,U+2026";

/// The arrows, which the sketch face's stack takes from the mono's cut.
const ARROWS: &str = "U+2190-2199";

/// Every other character, which the full faces draw and a page fetches
/// only when it shows one.
const BEYOND_LATIN: &str = "U+0000-001F,U+007F-009F,U+00A1-00B6,U+00B8-2012,U+2015-2017,\
                            U+201E-2021,U+2023-2025,U+2027-218F,U+219A-10FFFF";

/// Everything the document's head carries: the tokens, the faces, and the
/// page itself on paper, so nothing flashes white before the console draws.
/// The faces ship one weight each, and the browser never fakes a bolder one:
/// hierarchy is size, ink and face (`docs/agents/cloud-design.md` §4, Type).
///
/// It also holds the few rules a class can't say, each for the browser only:
///
/// - **Focus.** Every control shows the shared ring after keyboard
///   navigation: a dashed 2.5px coral line 4px outside it, which never moves
///   the layout (`docs/agents/design-language.md`, Components). A sun
///   button's ring sits 8px out, clear of its offset block, and the heading
///   the console moves focus to after a page change shows none. A rounded
///   control is clipped to its corners (leptoskit's `rounded-*` adds a
///   `clip-path`), which would cut the ring away: focused, it isn't, and
///   nor is the command well around a focused Copy, whose 44px target
///   reaches past the well's line. Below 768px the top bar and the tab bar
///   hold their targets edge to edge, so there the ring is drawn inside
///   the control, where the screen's edge can't cut it. The rail's 8px
///   sides hold the 4px ring, as everywhere. Copy's ring is drawn round
///   its face, 4px out, as a pill's is, rather than round its 44px target.
/// - **Height.** A full-height frame is the dynamic viewport where the
///   browser knows it, so a phone's toolbars don't hide the tab bar. On a
///   short, wide screen (a phone held sideways, or a desktop zoomed far
///   in) the page scrolls as a whole, its bars with it; the page keeps the
///   screen's width. Wide means 5:4 or wider, and on a touch screen at
///   least 35rem across too, so a portrait phone whose keyboard leaves it
///   wider than tall still doesn't count, whatever the keyboard's height;
///   under 17rem tall beside a mouse (a 1280×1024 screen at 400%, WCAG's
///   320×256) any shape does, so a field taking focus never trips it. While it's on,
///   the rail stays in view beside the page (`position: sticky`), so a
///   phone held sideways always has its sections; where it has more above
///   or below than the screen shows, that edge fades in the ink, and the
///   fade goes once it's scrolled to that end.
/// - **Typing on a short phone.** With a field focused on a touch screen
///   under 768px wide and 40rem tall (a keyboard is up), the tab bar folds
///   to no height, as a native app's steps aside, so the field and its
///   words have the room. It stays in the page: a screen reader still
///   reaches it, and Tab into it opens it again, since the field it
///   folded for no longer has focus.
/// - **Reduced motion.** A press keeps its move but not its 75ms ease.
/// - **Text size.** A phone held sideways keeps the text at its size
///   (`text-size-adjust`), as the shared language sets it.
/// - **Fields on a touch screen** are 16px at every width, so iOS never
///   zooms in on one, a phone held sideways or a tablet included.
/// - **Placeholders** are quiet ink, at 4.5:1 on a sunken field.
/// - **Forced colours.** A cue drawn as a background (a link's coral line,
///   the tab marks) is drawn in the system's colours instead, a link's as
///   a link; the current page's outline gives way to the focus ring; a
///   clear border stays clear; and a disabled button is GrayText.
#[must_use]
pub fn document_css() -> String {
	let drop_in = drop_in_css();
	format!(
		"{}{}html{{-webkit-text-size-adjust:100%;text-size-adjust:100%}}html,body{{-webkit-tap-highlight-color:transparent;margin:0;background:var(--cloud-paper);color:var(--cloud-ink);font-family:\
		 var(--cloud-font-sketch);font-synthesis:none;overflow-wrap:break-word}}:focus-visible{{outline:2.5px dashed \
		 var(--cloud-focus);outline-offset:4px;clip-path:none!important}}[class~=\"bg-[var(--cloud-button)]\"]:\
		 focus-visible{{outline-offset:8px}}h1[tabindex=\"-1\"]:focus-visible,#page:focus-visible{{outline:none}}:is(input,textarea)[aria-invalid=true]:focus-visible{{outline-color:var(--cloud-ink)}}h1[data-landed]:focus{{outline:\
		 2.5px dashed var(--cloud-focus);outline-offset:4px}}[data-testid=lands-here]:focus{{outline:2.5px dashed \
		 var(--cloud-focus);outline-offset:0;clip-path:none}}:is(#organization-full,#new-project-full-group)[data-testid=lands-here]:focus{{border-radius:8px}}[data-testid=create-row]{{scroll-margin-block:16px}}[data-testid=resend-wait]:not([class~=\"absolute\"]){{margin-top:-6px}}[data-testid=lands-here]{{scroll-margin-block:24px}}[class~=\"w-px\"][class~=\"h-px\"][class~=\"overflow-hidden\"],[class~=\"w-px\"][class~=\"h-px\"][class~=\"overflow-hidden\"] *{{white-space:nowrap!important}}#organizations-full-line{{text-wrap:balance}}[data-testid=rail-filter]:focus-within{{outline:2.5px \
		 dashed var(--cloud-focus);outline-offset:4px;clip-path:none!important}}[data-testid=rail-filter] \
		 :focus-visible{{outline:none}}:is([data-testid=command-line],[data-testid=command-block],[data-testid=\
		 underside-command]):has(:focus-visible){{clip-path:none!important}}button:focus-visible:has(>[data-testid=copy-face]){{outline:none!important}}button:focus-visible>[data-testid=copy-face]{{outline:2.5px dashed var(--cloud-focus);outline-offset:4px;clip-path:none!important}}:is(a,button):focus-visible:has(>[class~=rounded-full]:is([class~=border],[class~=border-2]):only-child){{outline:none!important}}:is(a,button):focus-visible>[class~=rounded-full]:is([class~=border],[class~=border-2]):only-child{{outline:2.5px dashed var(--cloud-focus);outline-offset:4px;clip-path:none!important}}:is([data-testid=command-line],[data-testid=command-block],[data-testid=underside-command]) button:focus-visible{{outline-offset:-4px}}[data-testid=scale-facts]>*{{align-items:baseline!important}}@media (max-width:639px){{[role=radiogroup][class~=grid] [role=radio]{{justify-content:center}}}}@media (max-width:339px){{[role=radiogroup][class~=grid]{{grid-template-columns:minmax(0,1fr)!important}}[role=radiogroup][class~=grid] [role=radio]{{justify-content:flex-start}}}}@media (min-width:640px){{[data-testid=scale-facts]{{display:grid!important;grid-template-rows:auto auto;grid-auto-flow:column;grid-auto-columns:minmax(120px,max-content);column-gap:2rem;row-gap:2px}}[data-testid=scale-facts]>*{{display:grid!important;grid-row:span 2;grid-template-rows:subgrid;align-items:baseline!important}}}}@media (max-width:767px){{\
		 :is([data-testid=top-bar],[data-testid=tab-bar]) :focus-visible{{outline-offset:-4px}}[data-testid=top-bar]{{height:auto!important;min-height:3rem}}}}@media (max-width:639px){{[data-testid=crumb-text]{{font-size:16px!important;white-space:normal!important;text-wrap:balance;text-overflow:clip!important;display:-webkit-box!important;-webkit-line-clamp:3;-webkit-box-orient:vertical;overflow-wrap:anywhere;margin-top:4px;padding-bottom:4px}}}}@media (min-width:640px) and (max-width:1279px){{[data-testid=crumb-org]{{min-width:min-content!important;flex-shrink:0!important;max-width:calc(100% - 11rem)!important}}a [data-testid=crumb-text]{{white-space:normal!important;text-wrap:balance;text-overflow:clip!important;display:-webkit-box!important;-webkit-line-clamp:2;-webkit-box-orient:vertical;overflow-wrap:break-word;padding-bottom:4px}}a[aria-current=page] [data-testid=crumb-text]{{-webkit-line-clamp:3}}[aria-label=\"Where you are\"]{{align-items:flex-start!important}}[aria-label=\"Where you are\"]>*,[data-testid=crumb-text]:has(+[aria-label=\"Where you are\"]){{align-items:flex-start!important;padding-top:10px!important;padding-bottom:6px!important}}}}@media (min-width:640px) and (max-width:1279px){{[data-testid=top-bar]:has([aria-label=\"Where you are\"]){{align-items:flex-start!important;padding-top:2px}}[data-testid=top-bar]:has([aria-label=\"Where you are\"])>*{{align-self:flex-start!important}}}}@media (min-width:768px) and (max-width:1279px){{[data-testid=top-bar]{{height:auto!important;min-height:3.5rem}}[data-testid=top-bar]:has([aria-label=\"Where you are\"]){{padding-top:6px}}}}[data-testid=crumb-line]{{display:none!important}}[data-testid=crumb-text]:has(+[data-testid=crumb-line]){{text-decoration-line:underline;text-decoration-thickness:1px;text-decoration-color:var(--cloud-control-line);text-underline-offset:.22em}}@supports \
		 (height:100dvh){{.h-screen{{height:100dvh!important}}.min-h-screen{{min-height:100dvh!\
		 important}}}}@media (max-height:34rem) and (min-aspect-ratio:5/4) and (min-width:35rem),(max-height:34rem) and (min-aspect-ratio:5/4) and (pointer:fine),(max-height:17rem) and (pointer:fine){{[data-testid=console].h-screen{{height:auto!important;min-height:100dvh}}[data-testid=page-scroll]{{overflow:visible!important;min-width:0!important}}[aria-label^=\"Console:\"]{{position:sticky;top:0;align-self:flex-start;max-height:100dvh;background-image:linear-gradient(var(--cloud-surface),var(--cloud-surface)),linear-gradient(var(--cloud-surface),var(--cloud-surface)),linear-gradient(color-mix(in oklch,var(--cloud-ink) 18%,transparent),transparent),linear-gradient(to top,color-mix(in oklch,var(--cloud-ink) 18%,transparent),transparent);background-position:center top,center bottom,center top,center bottom;background-size:100% 20px,100% 20px,100% 16px,100% 16px;background-repeat:no-repeat;background-attachment:local,local,scroll,scroll}}}}@media (pointer:coarse) and (max-width:767px) and (max-height:40rem){{[data-testid=console]:has(:is(input,textarea,select):focus) :is([data-testid=tab-bar],[data-testid=tab-rule]){{height:0!important;min-height:0!important;padding:0!important;overflow:hidden!important}}}}@media (prefers-reduced-motion:reduce){{[class~=transition-transform],:is([data-testid=account],[data-testid=organization-settings],[data-testid=app-users],[data-testid=join],[data-testid=organization-setup]) button[class~=\"bg-[var(--cloud-button)]\"]{{transition:none!important}}}}::placeholder{{color:var(--cloud-ink-3);opacity:1}}@media (pointer:coarse){{input,textarea,select{{font-size:16px!important}}}}@media \
		 (forced-colors:active){{:focus-visible,:focus-visible>[data-testid=copy-face],:focus-visible>[class~=rounded-full]:is([class~=border],[class~=border-2]):only-child{{outline-color:Highlight}}:is([aria-current]:not(\
		 [aria-current=false]),[role=tab][aria-selected=true]):not(:focus-visible){{outline:2px solid CanvasText;outline-offset:-2px}}[class~=rounded-full]\
		 [class~=\"h-0.5\"],[class~=rounded-full][class~=\"h-[3px]\"]{{forced-color-adjust:\
		 none;background:CanvasText!important}}[class~=rounded-full][class~=\"h-0.5\"][class~=\
		 \"bg-[var(--cloud-coral)]\"]{{background:LinkText!important}}[data-testid=crumb-text]:has(+[data-testid=crumb-line]){{text-decoration-color:LinkText!important}}[class~=\
		 border-transparent]{{border-color:Canvas!important}}button[disabled]:not([aria-busy=\
		 true]),button[disabled]:not([aria-busy=true]) span{{color:GrayText!important;\
		 border-color:GrayText!important}}}}{DISABLED}{UNDERSIDE_FOCUS}{SKIP}{LINKS}{drop_in}{WRAP}{CHOSEN}{TAP}",
		tokens_css(),
		fonts_css()
	)
}

/// A link's words are underlined line by line in coral, at the shared
/// language's 0.22em, so a label that wraps is underlined on each of its
/// lines; the drawn line under them (`LINK_LINE`) is for platforms without
/// text decoration. A link's words and its arrow are one run of text, the
/// arrow held to the last word. Hovered, they go coral only where there's
/// a pointer that hovers, so a tapped link on a touch screen doesn't keep
/// the colour. A link has the console's 8px corners at rest, as a button
/// has, so its ring and its tap wash are rounded; a tab's are rounded
/// above and square at its foot, on its bar.
const LINKS: &str = "[data-testid=link-line]{display:none!important}[data-testid=link-words]{text-\
                     decoration-line:underline;text-decoration-color:var(--cloud-coral);text-deco\
                     ration-thickness:2px;text-underline-offset:.22em}[data-testid=link-row]{displa\
                     y:block!important;line-height:1.5}[data-testid=link-row] :not(svg,svg *,span:\
                     has(>svg)){display:inline!important}[data-testid=link-row] span:has(>svg){dis\
                     play:inline-block!important;vertical-align:-.2em}[data-testid=link-tail]{whit\
                     e-space:nowrap}[data-testid=link-words]{white-space:normal!important}[data-testid=link-row]>span:has(>svg):first-child{margin-right:\
                     4px}[data-testid=link-tail] span:has(>svg){margin-left:4px}@media (hover:hover){:is(a,button):hov\
                     er :is([data-testid=link-row],[data-testid=link-words]){color:var(--cloud-co\
                     ral-text)!important}:is(a,button):hover [data-testid=link-words]{text-decoration-color:var(--cloud-link-hover);text-decoration-thickness:3px}}[data-testid=spoken]{position:absolute!important;width:1px!\
                     important;height:1px!important;overflow:hidden!important;clip-path:inset(5\
                     0%)!important;white-space:nowrap!important}:is(a,button):has(>[data-testid=link-row],>[data-testid=link-words],>*>[data-testid=link-words],>*>*>[data-testid=link-words]){border-radius:8px}[data-testid=link-row]{text-wrap:balance}";

/// A drop-in's chosen toggle: its 1px ink line and a second pixel inside
/// it, so it reads as the console's 2px chosen outline without moving.
const CHOSEN: &str = ":is([data-testid=account],[data-testid=organization-settings],[data-testid=\
                      app-users],[data-testid=join],[data-testid=organization-setup]) \
                      :is([aria-pressed=true],[aria-checked=true]){box-shadow:inset 0 0 0 1px var(--cloud-ink)}[data-test\
                      id=pick-one]>:is([aria-pressed=false],[aria-checked=false])>:first-child::before{content:\"\";disp\
                      lay:inline-block;box-sizing:border-box;width:14px;height:14px;margin-right\
                      :8px;vertical-align:-2px;border:1px solid var(--cloud-control-line);border\
                      -radius:9999px}";

/// The desk under a sheet (first run, signing in, a terminal's sign-in)
/// carries the shared paper's dot grid, every 24px, plain where more
/// contrast is asked for; the working pages stay plain, as the quieter
/// register. Under 400px a sheet's plan card drops its frame for a rule
/// above it, as the sheet's steps are set apart, so its words keep the
/// sheet's measure. Tab rows (the environment's sections, the drop-ins' tabs) lie on a
/// dashed rule, as the shared language draws tabs. Lines break as a person
/// would set them: no word left alone on a paragraph's last line (a
/// terminal row's label too, so it fills the well's measure above it), and
/// headings and a state card's one-sentence lead in even lines. Capitals labels are written
/// in sentence case and set in capitals here, so a screen reader reads
/// words rather than spelling them out, and spaced at the shared
/// language's 0.08em (the class compiler has no arbitrary tracking, so
/// `tracking-widest` is set to it here).
/// Identifiers in the drop-in's organisation form are set in mono, as the
/// console's own are. Asked for more contrast, the drawn faces give way to
/// the system's, as everywhere in the shared language.
const WRAP: &str = "[class~=\"bg-[var(--cloud-desk)]\"]{background-image:radial-gradient(circle,var(--cloud-dot) 1px,transparent 1.5px);background-size:24px 24px;background-position:12px 12px}@media (max-width:399px){[data-testid=plan-terms]{border-width:1px 0 0!important;border-color:var(--cloud-rule)!important;border-radius:0!important;clip-path:none!important;background:transparent!important;padding:16px 0 0!important}}:is([data-testid=section-tabs],[data-testid=account] [role=tablist],[data-testid=organization-settings] [role=tablist]){border-bottom-style:dashed!important}[data-testid=balanced]>*{text-wrap:balance}body{text-wrap:pretty}h1,h2{text-wrap:balance}@media (max-width:359px){[data-testid=state-header]{flex-wrap:wrap-reverse!important;align-items:center!important}}[data-testid=state-title]{display:block!important;text-wrap:pretty}[data-testid=state-title]>*{display:inline!important}[data-testid=state-title]>[data-testid=held]{display:inline-block!important}:where([class~=tracking-widest]){letter-\
                    spacing:.08em!important}:where([class~=tracking-widest]:not(input)){text-transform:uppercase}[data-testid=organization-settin\
                    gs] input:is([aria-describedby~=organization-slug-hint],[aria-describedby~=\
                    organization-logo-hint]){font-family:var(--cloud-font-mono)}@media (prefers-co\
                    ntrast:more){[class~=\"bg-[var(--cloud-desk)]\"]{background-image:none!important}:root{--cloud-font-sketch:system-ui,-apple-system,\"Segoe UI\",Rob\
                    oto,sans-serif;--cloud-font-mono:ui-monospace,SFMono-Regular,Menlo,Consolas,mon\
                    ospace}}";

/// A button that can't be pressed yet looks it: quiet words, and a framed
/// one goes flat, a hairline on the paper, and leaves its offset block. A
/// busy button isn't disabled (it keeps focus, and ignores a press): it
/// keeps its look, shows a progress cursor and takes no press, the
/// console's and the drop-ins' alike (a drop-in primary keeps its drawn
/// block, `DROP_IN`).
///
/// The browser's client draws no `data-` attributes but the test id, so
/// these rules find their elements by a class they always carry, an
/// accessible name or a test id.
const DISABLED: &str = ":is(button,[role=button])[aria-busy=true]{cursor:progress!important}:is(\
                        button,[role=button])[aria-busy=true]:active{transform:none!important;\
                        filter:none!important}button[disabled]:not([aria-busy=true]){cursor:not-allowed!important;\
                        color:var(--cloud-ink-3)!important}button[disabled]:not([aria-busy=true]) \
                        span{color:var(--cloud-ink-3)!important}button[disabled]:not([aria-busy=\
                        true])[class~=border],button[disabled]:not([aria-busy=true])[class~=\
                        border-2]{background:transparent!important;border-color:var(\
                        --cloud-line)!important}button[disabled] [class~=\"h-0.5\"][class~=\
                        rounded-full]{background:var(--cloud-line)!important}[class~=relative]:\
                        has(>button[disabled]:not([aria-busy=true]))>[class~=absolute][class~=\
                        \"bg-[var(--cloud-button-line)]\"]{display:none}";

/// A tap on a touch screen: whatever is pressed takes the `tap` wash as
/// a background while held, under its words, in place of the browser's
/// tap highlight, which is painted over them (`document_css` turns it
/// off). A control whose face is smaller than its 44px target, such as
/// Copy or an environment's pill, washes its face instead, at 35%, rather
/// than its target's box round it, and its words and edge go to ink while
/// pressed, so they hold 4.5:1 on that wash in dark too (a card's back
/// keeps its own light words).
const TAP: &str = "@media (any-pointer:coarse){:is(a,button,[role=button],[role=tab],[role=radio],[rol\
                   e=checkbox],label):active{background-image:linear-gradient(var(--cloud-tap),var(--cl\
                   oud-tap))}:is(a,button):is(:has(>[data-testid=copy-face]),:has(>[class~=rounded-full]\
                   :is([class~=border],[class~=border-2]):only-child)):active{background-image:none}:is(a,button):active>:is([data-testid=copy-face],[class~=roun\
                   ded-full]:is([class~=border],[class~=border-2]):only-child){background-image:linear-gr\
                   adient(color-mix(in oklch,var(--cloud-sun) 35%,transparent),color-mix(in oklch,var(--\
                   cloud-sun) 35%,transparent))}:is(a,button):not([class~=\"bg-[var(--cloud-underside)]\"\
                   ] *):active>:is([data-testid=copy-face],[class~=rounded-full]:is([class~=border],[clas\
                   s~=border-2]):only-child){border-color:var(--cloud-ink)!important}:is(a,button):not([\
                   class~=\"bg-[var(--cloud-underside)]\"] *):active>:is([data-testid=copy-face],[class~=r\
                   ounded-full]:is([class~=border],[class~=border-2]):only-child) *{color:var(--cloud-ink\
                   )!important}[class~=\"bg-[var(--cloud-underside)]\"] :is(a,button):active>:is([data-t\
                   estid=copy-face],[class~=rounded-full]:is([class~=border],[class~=border-2]):only-chil\
                   d){border-color:var(--cloud-on-underside)!important}}";

/// The back of a card is ink in both themes: the focus ring there is the
/// lighter coral, at 3:1 or more against it.
const UNDERSIDE_FOCUS: &str =
	"[class~=\"bg-[var(--cloud-underside)]\"]{--cloud-focus:var(--cloud-coral)}";

/// "Skip to the page" stays off screen until keyboard focus reaches it, and
/// a few words are for screen readers only: a "Copied" note, whose button
/// already says so, and the offline chip's state, said without its
/// countdown. A sentence with code or figures in it (`components::prose`,
/// `figured`, `amount_line`) is one paragraph of runs in a browser rather
/// than boxes in a row: its own size is nothing, so only the runs' sizes
/// set its lines; a chip's sunken ground follows it onto each line it
/// breaks across. A command's tokens, and a once-shown code's pieces, are
/// runs of one line of text in the same way, so a selection copies them as
/// one line and a screen reader reads them as one. A status with nothing
/// to say yet takes no room: it's there early so that what it says later is
/// announced. A link in the top bar has the 8px ring corners every link
/// has. From 768px a crumb's ring, and the mark's, sit on their own edge,
/// clear of the "/" and the first crumb beside them; on a phone a crumb's
/// ring is 2px inside its edge, clear of its back arrow. A terminal card
/// whose last row is a note ending in a link sets "Day-to-day commands"
/// right under that link, two links in one stack, rather than a row's gap
/// below it.
const SKIP: &str = "[data-testid=skip-to-page]{position:absolute!important;left:-10000px!\
                    important;top:8px!important;z-index:50}[data-testid=skip-to-page]:focus{left:\
                    8px!important}[data-testid=skip-to-page]:focus-visible{outline-offset:4px}\
                    [data-testid=copied-note],[data-testid=refresh-note],[data-testid=said]{position:absolute!important;width:1px!important;\
                    height:1px!important;overflow:hidden!important;clip-path:inset(50%);\
                    white-space:nowrap}[data-testid=prose]{display:block!important;font-size:0}[data-testid=prose] *{d\
                    isplay:inline!important}[data-testid=led]{white-space:nowrap}[data-testid^=chip]{\
                    -webkit-box-decoration-break:clone;box-decoration-break:clone;clip-path:none!imp\
                    ortant;border-radius:4px}\
                    [data-testid=chip],[data-testid=address]{overflow-wrap:anywhere}[data-testid=chip-whole]{white-space:nowrap!important}:is([data-testid=command-words],[data-testi\
                    d=code-pieces]){display:block!important}:is([data-testid=command-words],[data-test\
                    id=code-pieces])>*{display:inline-block!important;max-width:100%;overflow-wrap:any\
                    where;vertical-align:baseline}[data-testid=command-words]>:nth-child(even){display:\
                    inline!important}[data-testid=command-words]>:nth-child(odd){padding-left:2ch;text-indent:-2ch}[data-testid=command-words]>:first-child{padding-left:0;text-indent:0}[data-testid=command-words]>:nth-child(even){white-space:normal}@media (max-width:639px){[data-testid=failed-logs]{padding-left:0!important}}@media (max-width:389px){[data-testid=more-links]:has(>:nth-child(3)){flex-direction:column!important;align-items:flex-start!important}}[data-testid=rail-words]{display:-webkit-box!important;-webkit-line-clamp:3;-webkit-box-orient:vertical;overflow:hidden;overflow-wrap:anywhere}[data-testid=tab-label]{text-align:center;overflow-wrap:break-word;-webkit-hyphens:auto;hyphens:auto}[data-testid=receipt-row],[data-testid=receipt-row]>:first-child,[data-testid=facts],[data-testid=facts]>*,[data-testid=pair]{align-items:baseline!important}[data-testid=baseline]{align-self:baseline!important}[role=status]:empty,[role=status]:has(>span:only-child:empty){position:absolute!important;width:1px!\
                    important;height:1px!important;overflow:hidden!important;clip-path:inset(50%)}[data-testid=top-bar] a{border-radius:8px}@media (min-width:768px){:is([aria-label=\"Where you are\"] a,[data-testid=top-bar] a[aria-label^=\"LeptosKit Cloud\"]):focus-visible{outline-offset:0}}@media (max-width:767px){[aria-label=\"Where you are\"] a:focus-visible{outline-offset:-2px}}ul[aria-label=Commands]:has(>[data-testid=row-note]:last-child>a:last-child)+a{margin-top:-1.5rem}";

/// The account and organisation drop-ins: their links underlined line by
/// line, as the console's own are (`LINKS`), their page heading at the
/// console's page-title size, kept whole on a narrow screen, their main
/// button on its offset block, their links a 44px target around the words,
/// a ✓ on a toggle that's on, as on the console's own choices, a
/// chevron on a button that opens a menu (one width for every such
/// chooser, so a column of them lines up, and a role that can't be changed
/// set in a chooser's place, its words where a chooser's words start; below
/// 640px every row's role takes its own line under the member, as the
/// choosers do), and two links side by side 24px
/// apart, as sign-in sets its pair (the second keeps no indent when it
/// wraps, as the space is the first's): none of which their own classes
/// can draw.
const DROP_IN: &str = ":where([data-testid=account] h1,[data-testid=organization-settings] h1){font-size:\
                       30px!important;line-height:1.25!important;overflow-wrap:normal!important}[\
                       data-testid=account] button[class~=\"bg-[var(--cloud-button)]\"]:not([disa\
                       bled]),[data-testid=organization-settings] button[class~=\"bg-[var(--cloud\
                       -button)]\"]:not([disabled]){box-shadow:4px 4px 0 0 var(--cloud-button-lin\
                       e);clip-path:none!important;transition:transform 75ms,box-shadow 75ms}[data-testid=account] button[class~=\"bg-[var(\
                       --cloud-button)]\"]:not([disabled]):active,[data-testid=organization-setti\
                       ngs] button[class~=\"bg-[var(--cloud-button)]\"]:not([disabled]):active{bo\
                       x-shadow:none;transform:translate(4px,4px)}[data-testid=account] [class~=\"\
                       border-[var(--cloud-coral)]\"][class~=\"border-b-2\"],[data-testid=organization-settings] [class~\
                       =\"border-[var(--cloud-coral)]\"][class~=\"border-b-2\"]{position:relative}[data-testid=account] \
                       [class~=\"border-[var(--cloud-coral)]\"][class~=\"border-b-2\"]::after,[data-testid=organization-\
                       settings] [class~=\"border-[var(--cloud-coral)]\"][class~=\"border-b-2\"]::after{content:\"\";pos\
                       ition:absolute;left:0;right:0;top:-12px;bottom:-12px}[data-testid=account] \
                       :is([aria-pressed=true],[aria-checked=true])>:first-child::before,[data-testid=organization-setting\
                       s] :is([aria-pressed=true],[aria-checked=true])>:first-child::before{content:\"\";display:inline-bl\
                       ock;width:16px;height:16px;margin-right:6px;vertical-align:-3px;background\
                       -color:currentColor;forced-color-adjust:none;-webkit-mask:var(--cloud-chec\
                       k) center/contain no-repeat;mask:var(--cloud-check) center/contain no-repe\
                       at}[data-testid=account] button[aria-controls$=\"-menu\"]::after,[data-tes\
                       tid=organization-settings] button[aria-controls$=\"-menu\"]::after{content\
                       :\"\";width:16px;height:16px;margin-left:8px;background-color:currentColor\
                       ;forced-color-adjust:none;-webkit-mask:var(--cloud-chevron) center/contain \
                       no-repeat;mask:var(--cloud-chevron) center/contain no-repeat}[data-testid=\
                       account] :is(section,[role=tabpanel])>h2:first-child,[data-testid=organization-settings] \
                       :is(section,[role=tabpanel])>h2:first-child{position:absolute!important;width:1px!importa\
                       nt;height:1px!important;margin:-1px!important;padding:0!important;overflow\
                       :hidden!important;clip:rect(0 0 0 0)!important;white-space:nowrap!importan\
                       t;border:0!important}:root{--cloud-check:url(\"data:image/svg+xml,%3Csvg x\
                       mlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24' fill='none' stroke='\
                       %23000' stroke-width='1.75' stroke-linecap='round' stroke-linejoin='round'\
                       %3E%3Cpath d='M5 12.5l4.5 4.5L19 7'/%3E%3C/svg%3E\");--cloud-chevron:url(\"\
                       data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 \
                       24 24' fill='none' stroke='%23000' stroke-width='1.75' stroke-linecap='rou\
                       nd' stroke-linejoin='round'%3E%3Cpath d='M6 9l6 6 6-6'/%3E%3C/svg%3E\")}\
                       :is([data-testid=account],[data-testid=organization-settings]) [class~=\"bord\
                       er-b-2\"][class~=\"border-[var(--cloud-coral)]\"]{border-bottom-width:0!impo\
                       rtant;text-decoration-line:underline;text-decoration-color:var(--cloud-coral);t\
                       ext-decoration-thickness:2px;text-underline-offset:.22em}@media (hover:hover){\
                       :is([data-testid=account],[data-testid=organization-settings]) [class~=\"bo\
                       rder-b-2\"][class~=\"border-[var(--cloud-coral)]\"]:hover{text-decoration\
                       -color:var(--cloud-link-hover);text-decoration-thickness:3px}}:is([data-testid=account],[data-testid=organization-settings]) [class~=flex-row]>[class~=\"border-b-2\"][class~=\"border-[var(--cloud-coral)]\"]{align-self:center!important}:is([data-testid=account],[data-testid=organization-settings]) [class~=\"border-b-2\"][class~=\"border-[var(--cloud-coral)]\"]{border-radius:8px}:is([data-testid=account],[data-testid=organization-settings]) [role=status][class~=\"border-0\"]::before{content:\"\";flex-shrink:0;width:16px;height:16px;margin-top:4px;background-color:var(--cloud-ink-3);forced-color-adjust:none;-webkit-mask:var(--cloud-ring) center/contain no-repeat;mask:var(--cloud-ring) center/contain no-repeat}@media (forced-colors:active){:is([data-testid=account],[data-testid=organization-settings]) [role=status][class~=\"border-0\"]::before{background-color:CanvasText}}:is([data-testid=account],[data-testid=organization-settings]) [role=status][class~=\"border-0\"]>*{flex:1 1 0%;min-width:0}:is([data-testid=account],[data-testid=organization-settings]) input[aria-invalid=true]{border:2px solid var(--cloud-bad)!important}:is([data-testid=account],[data-testid=organization-settings]) input[autocomplete=one-time-code]{text-align:left!important}:is([data-tes\
                       tid=account],[data-testid=organization-settings]) [class~=\"text-[var(--cloud-bad)]\"][class~=\"bord\
                       er-0\"]::before{content:\"\";flex-shrink:0;width:16px;height:16px;margin-t\
                       op:4px;background-color:currentColor;forced-color-adjust:none;-webkit-mask:\
                       var(--cloud-cross) center/contain no-repeat;mask:var(--cloud-cross) center\
                       /contain no-repeat}:is([data-testid=account],[data-testid=organization-settings]) [class~=\"text-[var(--cloud-bad)]\"][class~=\"border-0\"]>*{flex:1 1 0%;min-width:0}:is([data-testid=account],[data-testid=organization-settings]) button[class~=\"bg-[var(--cloud-button)]\"][aria-busy=true]:active{box-shadow:4px 4px 0 0 var(--cloud-button-line)!important}:root{--cloud-cross:url(\"data:image/svg+xml,%3Csvg xml\
                       ns='http://www.w3.org/2000/svg' viewBox='0 0 24 24' fill='none' stroke='%2\
                       3000' stroke-width='1.75' stroke-linecap='round' stroke-linejoin='round'%3\
                       E%3Cpath d='M6 6l12 12M18 6L6 18'/%3E%3C/svg%3E\");--cloud-ring:url(\"data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24' fill='none' stroke='%23000' stroke-width='1.75'%3E%3Cpath d='M12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6z'/%3E%3C/svg%3E\")}:is([data-testid=account],[data-testid=organization-settings]) [class~=\"border-b-2\"][class~=\"border-[var(--cloud-coral)]\"]:has(+[class~=\"border-b-2\"][class~=\"border-[var(--cloud-coral)]\"]){margin-right:12px}:is([data-testid=account],[data-testid=organization-settings]) button[aria-controls$=\"-menu\"]{min-width:9.5rem;justify-content:space-between}:is([data-testid=account],[data-testid=organization-settings]) :is(section,[role=tabpanel]):has(button[aria-controls$=\"-menu\"]) [data-testid=member-role]{min-width:9.5rem;padding-left:17px;margin-right:73px;font-size:15px!important;line-height:1.4!important;color:var(--cloud-ink-2)!important}@media (max-width:639px){:is([data-testid=account],[data-testid=organization-settings]) :has(>[data-testid=member-role]),:is([data-testid=account],[data-testid=organization-settings]) :has(>button[aria-controls$=\"-menu\"]){flex-basis:100%}:is([data-testid=account],[data-testid=organization-settings]) :is(section,[role=tabpanel]):has(button[aria-controls$=\"-menu\"]) [data-testid=member-role]{margin-right:0;padding-left:0}}";

/// [`DROP_IN`] over every page a drop-in draws: the account and the
/// organisation's settings it's written for, and the app's users, an
/// invitation and a setup link, so a drop-in's links, buttons, toggles and
/// menus are the same everywhere. Only the account's and the settings' page
/// heading and their hidden panel titles stay theirs: the other pages set
/// their own headings.
fn drop_in_css() -> String {
	const OTHERS: &str = ":is([data-testid=organization-settings],[data-testid=app-users],\
	                      [data-testid=join],[data-testid=organization-setup])";
	DROP_IN
		.replace("[data-testid=organization-settings]", OTHERS)
		.replace(
			&format!("{OTHERS} h1){{font-size"),
			"[data-testid=organization-settings] h1){font-size",
		)
		.replace(
			&format!("{OTHERS} :is(section,[role=tabpanel])>h2:first-child"),
			"[data-testid=organization-settings] :is(section,[role=tabpanel])>h2:first-child",
		)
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
/// A card: surface, hairline border, rounded, padded.
pub const CARD: &str = "flex-col gap-3 rounded-xl border border-[var(--cloud-line)] \
                        bg-[var(--cloud-surface)] p-4 md:p-5";
/// A page's head: its title and the sentence or facts under it, 4px
/// apart on every page, so moving between pages the lede never jumps.
pub const PAGE_HEAD: &str = "flex-col gap-1";
/// A field that takes a count, such as uses or days: a few digits wide at
/// every width, its hint keeping its column's measure.
pub const NUMBER_INPUT: &str = "max-w-[8rem]";
/// A card's head: its title and what it's for, close together, on every
/// card that says what it's for (a form, From your terminal, an empty
/// state's card, and the drop-ins' sections, through `own_look`).
pub const CARD_HEAD: &str = "flex-col gap-1";
/// A form card's head: [`CARD_HEAD`], then half again the space between its
/// fields before the first, so the purpose reads as the card's and not as
/// the first field's caption.
pub const FORM_HEAD: &str = "flex-col gap-1 mb-4";
/// Words for a screen reader alone, such as a status said once: a pixel
/// square, out of the flow. `document_css` keeps its words on one line,
/// so a reader that reads wrapped hidden text runs no words together.
pub const SR_ONLY: &str = "absolute h-px w-px overflow-hidden";
/// A form's warning at a limit, which a refused press's way back sends
/// focus to: eight pixels of room on every side for the ring that marks
/// it, set out into the card's margin so its words keep the form's edge,
/// and clear of the sentence above. New organisation's form draws it; New
/// project's page draws [`AT_LIMIT_PAGE`].
pub const AT_LIMIT: &str = "flex-col gap-3 -mx-2 mt-2 p-2";
/// [`AT_LIMIT`] on a page rather than in a card: set out on the left only,
/// so its words keep the page's edge and its right edge never passes the
/// cards under it, and as wide as its words (the 560px measure and its
/// room), not the column.
pub const AT_LIMIT_PAGE: &str = "flex-col gap-3 -ml-2 mt-2 p-2 self-start max-w-[576px]";
/// Under the warning's first line: why, then where to make room, at the
/// line's indent, the links' tap height taken back below them.
pub const AT_LIMIT_WAY: &str = "pl-[22px] flex-col items-start gap-1";
/// The warning's links, in a row that wraps.
pub const AT_LIMIT_LINKS: &str = "flex-row flex-wrap gap-x-6 -mb-2.5";
/// A card's header row, which wraps so a long Workings label drops a line.
pub const CARD_HEADER: &str = "flex-row flex-wrap items-center gap-2";
/// A card that turns over: its title and its Workings tab, the tab level
/// with the title's first line however many lines the title takes.
pub const TURN_HEADER: &str = "flex-row flex-wrap items-start gap-2";
/// [`TURN_HEADER`] for a title that says a state: the tab keeps beside the
/// title and the title wraps beside it, at its colon, with the card's lead
/// close under it. Under 360px, where that would leave the title a narrow
/// column, a title that doesn't fit beside the tab takes the card's width
/// and the tab sits above it, at the top right, so the lead still follows
/// the title (`[data-testid=state-header]` in `WRAP`).
pub const TURN_HEADER_STATE: &str = "flex-row items-start gap-2";
/// The face everything that isn't code is set in, on each frame's root.
pub const SKETCH: &str = "font-[var(--cloud-font-sketch)]";
/// The face for code and identifiers, such as a field that takes a code.
pub const MONO: &str = "font-[var(--cloud-font-mono)]";
/// A card's headline under its small heading, such as a plan's name: a step
/// above a card title.
pub const CARD_HEADLINE: &str = "text-xl leading-[1.3] text-[var(--cloud-ink)]";
/// A card's title: a step up in size, in ink.
pub const CARD_TITLE: &str = "text-lg leading-[1.3] text-[var(--cloud-ink)]";
/// A step's title inside a card, such as "Make an app": the body's size in
/// ink, after its number ([`STEP_NUMBER`]), a level under the card's title.
pub const STEP_TITLE: &str = "text-[15px] leading-[1.3] text-[var(--cloud-ink)]";
/// A step's number, in the mono face in a small ring, before its title.
pub const STEP_NUMBER: &str = "h-6 w-6 shrink-0 flex-row items-center justify-center \
                               rounded-full border border-[var(--cloud-control-line)]";
/// The figure in [`STEP_NUMBER`].
pub const STEP_FIGURE: &str =
	"font-[var(--cloud-font-mono)] text-[12px] leading-none text-[var(--cloud-ink-2)]";
/// A page title.
pub const PAGE_TITLE: &str = "text-3xl leading-tight text-[var(--cloud-ink)]";
/// Body text. The sketch face's strokes need 15px to stay crisp.
pub const BODY: &str = "text-[15px] leading-normal text-[var(--cloud-ink)]";
/// Secondary text.
/// It keeps to a reading measure (about 70 characters), however wide the
/// page.
pub const SECONDARY: &str = "max-w-[560px] text-[15px] leading-normal text-[var(--cloud-ink-2)]";
/// Muted text: timestamps, captions.
pub const MUTED: &str = "max-w-[560px] text-[15px] leading-normal text-[var(--cloud-ink-3)]";
/// A field's label: the reading size in ink, a step above the hint under
/// the field, which is the same size in the quieter ink.
pub const FIELD_LABEL: &str = "text-[15px] leading-snug text-[var(--cloud-ink)]";
/// [`FIELD_LABEL`] over its field: 2px further from it than the column's
/// gap, so a focused field's ring, 4px out, clears the label's words. Every
/// label over a field takes it: the console's fields, the invite code, the
/// plan chooser and the drop-ins'.
pub const FIELD_LABEL_ABOVE: &str = "text-[15px] leading-snug text-[var(--cloud-ink)] pb-0.5";
/// A small label: timestamps, labels of facts, fine print. 13px is the smallest
/// the sketch face is set at.
pub const LABEL: &str = "text-[13px] leading-[1.4] text-[var(--cloud-ink-2)]";
/// The note under a row's commands: [`LABEL`]'s size in the quieter ink,
/// so it reads as fine print after the command, not as another label.
pub const ROW_NOTE: &str = "text-[13px] leading-[1.4] text-[var(--cloud-ink-3)]";
/// [`GROUP_LABEL`] over what can't be undone, in the bad ink.
pub const GROUP_LABEL_DANGER: &str = "font-[var(--cloud-font-mono)] text-[13px] md:text-[12px] \
                                      leading-[1.3] tracking-widest text-[var(--cloud-bad)]";
/// A group label in capitals, as the rail uses: the mono face, like a stamp,
/// at 12px, the smallest the mono face is set at for words a person reads,
/// and 13px on a phone, as the shared language sets capitals there; in the
/// secondary ink, which holds 7:1 on the rail's and a card's tint, past
/// the 5.5:1 the shared language asks of small mono captions on a tint.
pub const GROUP_LABEL: &str = "font-[var(--cloud-font-mono)] text-[13px] md:text-[12px] \
                               leading-[1.3] tracking-widest text-[var(--cloud-ink-2)]";
/// A hero number, in the mono face, whose figures always line up.
pub const HERO_NUMBER: &str =
	"font-[var(--cloud-font-mono)] text-3xl leading-none tabular-nums text-[var(--cloud-ink)]";
/// Inline code on paper.
pub const CODE: &str =
	"font-[var(--cloud-font-mono)] text-[13px] leading-[1.65] text-[var(--cloud-ink)]";
/// A machine value among facts, such as a size, a path or a region: the
/// mono face at the reading size, as a figure inside words is
/// ([`FIGURE_BODY`]), so "xs, 128 MiB", "/ana/notes" and "eu-central" are
/// one size wherever they're shown, beside words or alone. 13px mono is
/// for code: a chip in a sentence, a command.
pub const FIGURE: &str =
	"font-[var(--cloud-font-mono)] text-[15px] leading-normal text-[var(--cloud-ink)]";
/// [`FIGURE`] among secondary words, in their quieter ink.
pub const FIGURE_QUIET: &str =
	"font-[var(--cloud-font-mono)] text-[15px] leading-normal text-[var(--cloud-ink-2)]";
/// A figure inside a [`SECONDARY`] sentence, such as the "4" of "restarted
/// 4 times": [`FIGURE_QUIET`], mono at the sentence's size in its ink, as
/// money in a sentence is ([`AMOUNT`]).
pub const FIGURE_INLINE: &str = FIGURE_QUIET;
/// A figure inside a [`BODY`] sentence or fact, such as the "30" of "In the
/// last 30 days": [`FIGURE`].
pub const FIGURE_BODY: &str = FIGURE;
/// [`FIGURE_INLINE`] in a [`MUTED`] sentence, such as the time in
/// "Reported 10 December 2026, 00:18 UTC.".
pub const FIGURE_MUTED: &str =
	"font-[var(--cloud-font-mono)] text-[15px] leading-normal text-[var(--cloud-ink-3)]";
/// A figure in a field's problem or a form's refusal ([`FIELD_ERROR`]),
/// such as the "7" of "deployment #7": mono at its size, in its red, so
/// the whole problem reads in one colour.
pub const FIGURE_BAD: &str =
	"font-[var(--cloud-font-mono)] text-[15px] leading-normal text-[var(--cloud-bad)]";
/// A state's lead words, such as "app failed:": the reading size, in the
/// colour of the state around them.
pub const STATE_WORDS: &str = "text-[15px] leading-normal";
/// A name in a state's lead, such as a process's: the mono face at the
/// sentence's size, as its figures are, in the colour of the state around
/// it.
pub const STATE_CODE: &str = "font-[var(--cloud-font-mono)] text-[15px] leading-normal";

/// The figure class for figures in words set in `words`: the mono face at
/// the words' size and in their ink, so a number in a sentence is never a
/// size smaller than the sentence ([`FIGURE_BODY`], [`FIGURE_INLINE`],
/// [`FIGURE_MUTED`], [`FIGURE_BAD`]).
#[must_use]
pub fn figure_for(words: &str) -> &'static str {
	if words.contains("--cloud-bad") {
		FIGURE_BAD
	} else if words.contains("--cloud-ink-3") {
		FIGURE_MUTED
	} else if words.contains("--cloud-ink-2") {
		FIGURE_INLINE
	} else {
		FIGURE_BODY
	}
}
/// An amount of money in a sentence or a receipt's column: the mono face
/// at the reading size, its figures lined up.
pub const AMOUNT: &str =
	"font-[var(--cloud-font-mono)] text-[15px] tabular-nums text-[var(--cloud-ink)]";
/// A price in a card's headline, such as Billing's "Pro, $20.00 a month":
/// [`AMOUNT`] at the headline's size.
pub const AMOUNT_HEADLINE: &str =
	"font-[var(--cloud-font-mono)] text-xl leading-[1.3] tabular-nums text-[var(--cloud-ink)]";
/// A receipt's total, a size up from [`AMOUNT`].
pub const AMOUNT_TOTAL: &str =
	"font-[var(--cloud-font-mono)] text-lg tabular-nums text-[var(--cloud-ink)]";
/// Code inside a sentence: the mono face on the sunken chip, as the shared
/// language sets inline code, so the change of face reads as meant, at
/// 14px, 0.94 of the 15px words around it, where the mono's lower case
/// stands as tall as the sketch face's.
pub const CODE_CHIP: &str = "font-[var(--cloud-font-mono)] text-[14px] leading-none \
                             text-[var(--cloud-ink)] rounded bg-[var(--cloud-sunken)] px-[3px]";
/// [`CODE_CHIP`] in a 13px sentence, such as a terminal row's label: 13px,
/// the shared language's least for code, so here the chip is its words'
/// size rather than 0.94 of it.
pub const CODE_CHIP_SMALL: &str = "font-[var(--cloud-font-mono)] text-[13px] leading-none \
                                   text-[var(--cloud-ink)] rounded bg-[var(--cloud-sunken)] px-[3px]";
/// [`CODE_CHIP_SMALL`] in fine print ([`ROW_NOTE`]): its code in ink-2, a
/// step over the note's ink-3 words, so the note stays quieter than the
/// row's commands above it.
pub const CODE_CHIP_NOTE: &str = "font-[var(--cloud-font-mono)] text-[13px] leading-none \
                                  text-[var(--cloud-ink-2)] rounded bg-[var(--cloud-sunken)] px-[3px]";

/// The chip for code in a sentence set in `words`: [`CODE_CHIP`], 0.94 of
/// 15px words, or [`CODE_CHIP_SMALL`] at the size of 13px ones, the least
/// the shared language sets code at.
#[must_use]
pub fn chip_for(words: &str) -> &'static str {
	if words == ROW_NOTE {
		CODE_CHIP_NOTE
	} else if words.contains("text-[13px]") {
		CODE_CHIP_SMALL
	} else {
		CODE_CHIP
	}
}

/// The primary button, as on the website and in the docs: sun, framed and
/// lettered in ink. Sits on [`BUTTON_PRIMARY_BLOCK`]; one per view.
pub const BUTTON_PRIMARY: &str = "relative min-h-11 flex-row items-center justify-center gap-2 rounded-lg border-2 \
	 border-[var(--cloud-button-line)] bg-[var(--cloud-button)] px-4 py-2 text-[15px] \
	 text-[var(--cloud-button-text)] cursor-pointer transition-transform duration-75 \
	 active:translate-x-1 active:translate-y-1";
/// The hard offset block behind a primary button, in ink.
pub const BUTTON_PRIMARY_BLOCK: &str =
	"absolute inset-0 translate-x-1 translate-y-1 rounded-lg bg-[var(--cloud-button-line)]";
/// A secondary button: surface with a control-contrast hairline.
pub const BUTTON_SECONDARY: &str = "min-h-11 flex-row items-center justify-center gap-2 rounded-lg border \
	 border-[var(--cloud-control-line)] bg-[var(--cloud-surface)] px-4 py-2 text-[15px] \
	 text-[var(--cloud-ink)] cursor-pointer hover:bg-[var(--cloud-sunken)] active:translate-y-px";
/// A quiet button: text only, in ink, so it reads as an action beside
/// secondary text. Pressed, it gives way a pixel ([`PRESS`]), as a link
/// does.
pub const BUTTON_QUIET: &str =
	"min-h-11 min-w-11 flex-row items-center justify-center gap-2 self-start rounded-lg \
	 text-[15px] text-[var(--cloud-ink)] cursor-pointer";
/// Copy's 44px target, in a code block's title strip or at a command's
/// end: wide enough for "Copied", its widest word, under wider text spacing
/// too, so the command beside it never reflows as it changes; its face
/// ([`COPY_FACE`]) keeps to the well's right edge, 12px in, as its `$`
/// keeps to the left. Pressed, it gives way a pixel ([`PRESS`]).
pub const COPY_BUTTON: &str = "min-h-11 min-w-[5rem] flex-row items-center justify-end gap-1.5 rounded-lg px-3 text-[13px] \
                               text-[var(--cloud-ink)] cursor-pointer";
/// Copy's face, as the shared language draws every Copy: an ink frame on
/// paper in the body face, one width whether it says "Copy" or "Copied"
/// (5.2em), so nothing beside it moves.
pub const COPY_FACE: &str = "min-w-[68px] flex-row items-center justify-center rounded-lg border \
                             border-[var(--cloud-ink)] bg-[var(--cloud-paper)] px-2 py-0.5 \
                             hover:bg-[var(--cloud-surface)]";
/// One command in a line of prose: the paper tint, its words, and a small
/// Copy at the top of a column of its own at the end. Under 640px, Copy goes
/// under the words at the right when the command takes the whole line, so
/// its words never wrap to make room for it; from 640px it keeps beside
/// them. The row gap clears Copy's 44px
/// target, which reaches past its line.
pub const COMMAND_LINE: &str = "w-full flex-row flex-wrap sm:flex-nowrap items-start gap-x-2 \
                                gap-y-3 rounded-lg bg-[var(--cloud-sunken)] pl-3 pr-0 py-1.5";
/// [`COMMAND_LINE`] on the back of a card: the well in the ink.
pub const UNDERSIDE_COMMAND_LINE: &str = "w-full flex-row flex-wrap sm:flex-nowrap items-start \
                                          gap-x-2 gap-y-3 rounded-lg border \
                                          border-[var(--cloud-underside-line)] \
                                          bg-[var(--cloud-underside-well)] pl-3 pr-0 py-1.5";
/// A command's `$` and words inside [`COMMAND_LINE`]: as wide as the
/// command, and no wider than the line. The line has no right padding of
/// its own, so Copy's own 12px sets its word's inset as the `$`'s is set
/// at the left; the words keep that 12px themselves when Copy wraps under
/// them.
pub const COMMAND_WORDS: &str = "flex-row gap-2 grow shrink min-w-0 pr-3";
/// A danger button: bad text and border.
pub const BUTTON_DANGER: &str = "min-h-11 flex-row items-center justify-center gap-2 rounded-lg \
                                 border border-[var(--cloud-bad)] bg-[var(--cloud-surface)] px-4 \
                                 py-2 text-[15px] text-[var(--cloud-bad)] cursor-pointer \
                                 hover:bg-[var(--cloud-sunken)] active:translate-y-px";
/// A quiet danger button: bad text only, such as "Not me, deny".
pub const BUTTON_DANGER_QUIET: &str = "min-h-11 flex-row items-center gap-2 rounded-lg px-3 py-2 \
                                       text-[15px] text-[var(--cloud-bad)] cursor-pointer \
                                       hover:bg-[var(--cloud-sunken)] active:translate-y-px";

/// The mint tab's target: the door to a card's back, 44px tall so a thumb
/// finds it, around a face that stays the size of its words. It reaches
/// into the space around the header rather than making it taller, so a
/// card with a tab starts its title where one without does.
pub const MINT_TAB: &str =
	"min-h-11 -my-2.5 shrink-0 flex-row items-center rounded-full cursor-pointer max-w-full";
/// The mint tab's visible face: a small pill that sits level with a card
/// title rather than towering over it.
/// Quiet, so it's never read as the card's status: a control's line (3:1,
/// as it's pressable) and the secondary ink, the mint piece its one colour.
pub const MINT_TAB_FACE: &str = "flex-row items-center gap-1.5 rounded-full border \
                                 border-[var(--cloud-control-line)] py-0.5 \
                                 hover:bg-[var(--cloud-mint-wash)] pl-1.5 pr-2.5 text-[13px] \
                                 text-[var(--cloud-ink-2)] overflow-hidden";
/// The tilted mint piece inside a tab.
pub const MINT_PIECE: &str = "h-3 w-3 shrink-0 rounded-[3px] bg-[var(--cloud-mint)] -rotate-12";

/// The back of a card: always ink.
pub const UNDERSIDE: &str = "flex-col gap-3 rounded-xl border \
                             border-[var(--cloud-underside-edge)] bg-[var(--cloud-underside)] p-4 \
                             md:p-5";
/// Text on the back of a card.
pub const UNDERSIDE_TEXT: &str = "text-[15px] leading-normal text-[var(--cloud-on-underside)]";
/// What the back of a card is for, under its title: [`UNDERSIDE_TEXT`] at the
/// front's purpose measure, in the back's quieter ink, as `SECONDARY` is on
/// the front.
pub const UNDERSIDE_LEAD: &str =
	"max-w-[560px] text-[15px] leading-normal text-[var(--cloud-on-underside-2)]";
/// A code, a name or a figure in a fact on the back of a card: the mono
/// face at the reading size, as [`FIGURE`] is on the front, so a value
/// keeps its size as the card turns over.
pub const UNDERSIDE_DATA: &str =
	"font-[var(--cloud-font-mono)] text-[15px] leading-normal text-[var(--cloud-on-underside)]";
/// A label on the back of a card.
pub const UNDERSIDE_LABEL: &str =
	"text-[13px] leading-snug text-[var(--cloud-on-underside-2)]";
/// A title on the back of a card.
pub const UNDERSIDE_TITLE: &str = "text-lg leading-[1.3] text-[var(--cloud-on-underside)]";
/// A button on the back of a card: light text on ink, with a boundary
/// that reads against it.
pub const UNDERSIDE_BUTTON: &str = "min-h-11 flex-row items-center justify-center gap-2 \
                                    rounded-lg border border-[var(--cloud-underside-line)] px-4 \
                                    py-2 text-[15px] text-[var(--cloud-on-underside)] \
                                    cursor-pointer hover:bg-[var(--cloud-underside-hover)] \
                                    hover:border-[var(--cloud-on-underside-2)] active:translate-y-px";
/// The face of "Turn back", the mint tab's twin on the back of a card: a
/// small pill in a 44px target ([`MINT_TAB`]).
pub const UNDERSIDE_TAB_FACE: &str = "flex-row items-center rounded-full border \
                                      border-[var(--cloud-underside-line)] px-2.5 py-0.5 \
                                      text-[13px] text-[var(--cloud-on-underside)] \
                                      hover:bg-[var(--cloud-underside-hover)] \
                                      hover:border-[var(--cloud-on-underside-2)]";
/// Copy on the back of a card: light words on ink, its 44px target
/// reaching past the line it sits on, as wide as "Copied", its face at the
/// right ([`UNDERSIDE_COPY_FACE`]).
pub const UNDERSIDE_COPY: &str = "min-h-11 min-w-[5rem] -my-3 ml-auto shrink-0 flex-row items-center justify-end rounded-lg px-3 \
                                  text-[13px] text-[var(--cloud-on-underside)] cursor-pointer";
/// [`COPY_FACE`] on a card's ink back: the light ink's frame on the ink.
pub const UNDERSIDE_COPY_FACE: &str = "min-w-[68px] flex-row items-center justify-center \
                                       rounded-lg border border-[var(--cloud-on-underside)] px-2 \
                                       py-0.5 hover:bg-[var(--cloud-underside-hover)]";
/// A value in the mono face on the back of a card, such as a code shown
/// once: [`UNDERSIDE_DATA`], one size for a value on the back.
pub const UNDERSIDE_CODE: &str = UNDERSIDE_DATA;
/// A sunken well on paper or a card, for a group that reads apart from
/// what's around it, such as a granted plan.
pub const WELL: &str = "rounded-lg bg-[var(--cloud-sunken)] p-3 md:p-4";
/// A code block on paper.
pub const CODE_BLOCK_PAPER: &str = "relative flex-col rounded-lg bg-[var(--cloud-sunken)] py-2.5";

/// A pill-shaped chip.
pub const CHIP: &str = "min-h-11 flex-row items-center gap-1.5 rounded-full px-1 text-[13px] \
                        text-[var(--cloud-ink-2)]";
/// The visible pill inside a [`CHIP`]'s target.
pub const CHIP_FACE: &str = "flex-row items-center gap-1.5 rounded-full border \
                             border-[var(--cloud-control-line)] bg-[var(--cloud-surface)] px-2.5 \
                             py-0.5";
/// [`CHIP_FACE`] for the page you're on (the plan chip on Billing): the one
/// "current" look, a 2px ink edge on sunken, in ink; its padding is a pixel
/// less, so it doesn't grow.
pub const CHIP_FACE_CURRENT: &str = "flex-row items-center gap-1.5 rounded-full border-2 \
                                     border-[var(--cloud-ink)] bg-[var(--cloud-sunken)] px-[9px] \
                                     py-px text-[var(--cloud-ink)]";

// New in the cloud.

/// The whole console: the top bar, the rail and content, the tab bar.
pub const SHELL: &str = "h-screen flex-col bg-[var(--cloud-paper)] text-[var(--cloud-ink)] \
                         font-[var(--cloud-font-sketch)]";
/// The top bar.
/// The mark's 44px target starts 6px in on a phone, so the mark lines up
/// with the page's 16px edge, and 12px in beside the rail, over its icons;
/// both edges clear a landscape phone's sensor housing.
pub const TOP_BAR: &str = "h-12 md:h-14 flex-row items-center gap-3 pl-safe-offset-1.5 \
                           sm:pl-safe-offset-4 md:pl-safe-offset-3 pr-safe-offset-4 \
                           sm:pr-safe-offset-6 md:pr-safe-offset-4 bg-[var(--cloud-surface)]";
/// A 1px rule across the page.
pub const RULE_ACROSS: &str = "h-px w-full bg-[var(--cloud-line)]";
/// The rule over a receipt's subtotal ("All usage"): 1px of ink, so the
/// meters it adds up end above it.
pub const RULE_SUBTOTAL: &str = "h-px w-full bg-[var(--cloud-ink)]";
/// The rule over a receipt's total: 2px of ink, a view like every rule.
pub const RULE_TOTAL: &str = "h-[2px] w-full bg-[var(--cloud-ink)]";
/// A 1px rule down the page.
pub const RULE_DOWN: &str = "w-px self-stretch shrink-0 bg-[var(--cloud-line)]";
/// The rail, from 768px: below that, phones and small tablets have the tab
/// bar, so no width shows the rail as bare icons. Its left edge clears a
/// landscape phone's sensor housing.
pub const RAIL: &str =
	"hidden md:flex w-56 lg:w-60 min-h-0 overflow-y-scroll flex-col gap-1 pl-safe-offset-2 pr-2 \
	 pt-3 pb-safe-offset-3 bg-[var(--cloud-surface)]";
/// A rail entry. Its border is there but clear, so the current one's
/// outline shifts nothing.
pub const RAIL_ITEM: &str = "min-h-11 flex-row items-center gap-3 rounded-lg border-2 \
                             border-transparent px-[11px] py-1.5 text-[15px] text-[var(--cloud-ink-2)] \
                             hover:bg-[var(--cloud-sunken)] active:text-[var(--cloud-ink)] \
                             active:translate-y-px";
/// The rail entry for the page you're on: outlined and filled, in ink, not
/// colour alone.
pub const RAIL_ITEM_CURRENT: &str = "min-h-11 flex-row items-center gap-3 rounded-lg border-2 \
                                     border-[var(--cloud-ink)] bg-[var(--cloud-sunken)] \
                                     px-[11px] py-1.5 text-[15px] text-[var(--cloud-ink)] \
                                     active:translate-y-px";
/// A rail entry's words: up to three lines, so a long name is read whole
/// beside the page rather than cut (`[data-testid=rail-words]` in
/// [`document_css`]).
pub const RAIL_WORDS: &str = "flex-1 min-w-0";
/// The rail's filter: its search icon in the quiet ink, inside the field's
/// frame ([`INPUT`]).
pub const RAIL_FILTER: &str = "flex-row items-center gap-2 text-[var(--cloud-ink-3)]";
/// The filter's own input, borderless inside [`RAIL_FILTER`]'s frame.
pub const RAIL_FILTER_INPUT: &str = "flex-1 min-w-0 min-h-11 border border-transparent \
                                     bg-transparent text-[15px] text-[var(--cloud-ink)]";
/// A rail project's initial, in a small tile in the control ink.
pub const RAIL_TILE: &str =
	"h-5 w-5 shrink-0 items-center justify-center rounded-[4px] border border-[var(--cloud-control-line)]";
/// The initial in [`RAIL_TILE`].
pub const RAIL_INITIAL: &str = "text-[13px] leading-none";
/// A page's section tabs, as words on a dashed rule (the border is drawn
/// dashed in [`document_css`], as the shared language draws a tab row):
/// an environment's Overview, App users and App organisations.
pub const SECTION_TABS: &str = "flex-row flex-wrap items-end gap-1 border-b border-[var(--cloud-line)]";
/// A value set in the reading size in the mono face, in ink, such as a
/// username: what's copied, not read.
pub const CODE_READING: &str = FIGURE;
/// "✓ Current" among an organisation's facts: the check and the word in ink.
pub const CURRENT_FACT: &str = "flex-row items-center gap-1 text-[var(--cloud-ink)]";
/// A bullet's mark in a list of points, on the first line's height, in
/// the secondary ink: a ✓ or a dot.
pub const LIST_MARK: &str = "h-6 justify-center text-[var(--cloud-ink-2)]";
/// A terminal's code to type, large, in the mono face.
pub const DEVICE_CODE: &str =
	"font-[var(--cloud-font-mono)] text-3xl tracking-wider text-[var(--cloud-ink)]";
/// The words of the environment being looked at, in its [`SWITCH_CURRENT`]
/// pill.
pub const SWITCH_WORDS: &str = "text-[13px] text-[var(--cloud-ink)]";
/// The quieter ink of a command's `$` and of the flags that only say where
/// it acts, on paper: the secondary ink, which holds 6:1 on the sunken
/// well, past the 5.5:1 the shared language asks of small mono on a tint.
pub const COMMAND_QUIET: &str = "text-[var(--cloud-ink-2)]";
/// [`COMMAND_QUIET`] on a card's ink underside.
pub const UNDERSIDE_QUIET: &str = "text-[var(--cloud-on-underside-2)]";
/// A command's words on a card's ink underside.
pub const UNDERSIDE_INK: &str = "text-[var(--cloud-on-underside)]";
/// What Copy did, said under the command when it couldn't: fine print in
/// the secondary ink, on the well's inset.
pub const COPY_NOTE: &str = "w-full px-3 text-[13px] leading-snug text-[var(--cloud-ink-2)]";
/// [`COPY_NOTE`] on a card's ink underside.
pub const UNDERSIDE_COPY_NOTE: &str =
	"w-full px-3 text-[13px] leading-snug text-[var(--cloud-on-underside-2)]";
/// An icon's button: its 44px target ([`TARGET`]) rounded, sunken under
/// the pointer, giving way a pixel when pressed ([`PRESS`]).
pub const ICON_BUTTON: &str = "rounded-lg cursor-pointer hover:bg-[var(--cloud-sunken)] \
                               active:translate-y-px";
/// An icon in the secondary ink.
pub const ICON_INK: &str = "text-[var(--cloud-ink-2)]";
/// A pressable's press: it gives way a pixel while held, as the shared
/// language presses (a raised button moves onto its block; nothing dims
/// or fills), the same everywhere it's pressed (links, crumbs, chips,
/// buttons, the rail, the section tabs, the tab bar, choices), and only on
/// a pressable. A touch screen's tap also shows a sun wash under the
/// words (`TAP`).
pub const PRESS: &str = "active:translate-y-px";
/// A round target, such as the avatar's link, so its focus ring is round.
pub const ROUND: &str = "rounded-full";
/// The drawn mark an empty or missing page opens with: a 48px well, the
/// mark in the secondary ink.
pub const EMPTY_TILE: &str = "h-12 w-12 shrink-0 items-center justify-center rounded-xl \
                              bg-[var(--cloud-sunken)] text-[var(--cloud-ink-2)]";
/// The offline chip's words: the chip's own small size.
pub const CHIP_WORDS: &str = "text-[13px]";
/// A tab bar label: tight lines, so two fit the tab under larger text.
pub const TAB_LABEL: &str = "max-w-full leading-tight";
/// The QR code's tile: white in both appearances, its modules black
/// (`components::qr`), as a phone's camera reads a code best at full
/// contrast: the console's two colours outside the palette
/// (`cloud-design.md` §4).
pub const QR_TILE: &str = "h-40 w-40 rounded-lg bg-[#ffffff]";
/// The QR code's modules: black on [`QR_TILE`]'s white, the other colour
/// Cloud keeps outside the palette, as scanners read it best.
pub const QR_INK: Color = Color::rgba(0, 0, 0, 255);
/// A tone's colour, for its words and marks: good, warn, bad, info.
pub const TONE_GOOD: &str = "text-[var(--cloud-good)]";
/// [`TONE_GOOD`] for a warning.
pub const TONE_WARN: &str = "text-[var(--cloud-warn)]";
/// [`TONE_GOOD`] for what failed or stopped.
pub const TONE_BAD: &str = "text-[var(--cloud-bad)]";
/// [`TONE_GOOD`] for news.
pub const TONE_INFO: &str = "text-[var(--cloud-info)]";
/// A tone's edge, for stamps: good, warn, bad, info.
pub const TONE_GOOD_EDGE: &str = "border-[var(--cloud-good)]";
/// [`TONE_GOOD_EDGE`] for a warning.
pub const TONE_WARN_EDGE: &str = "border-[var(--cloud-warn)]";
/// [`TONE_GOOD_EDGE`] for what failed or stopped.
pub const TONE_BAD_EDGE: &str = "border-[var(--cloud-bad)]";
/// [`TONE_GOOD_EDGE`] for news.
pub const TONE_INFO_EDGE: &str = "border-[var(--cloud-info)]";
/// An icon that does what can't be undone, in the bad ink.
pub const ICON_DANGER: &str = "text-[var(--cloud-bad)]";
/// Code in the secondary ink, such as the address beside a QR code.
pub const CODE_QUIET: &str =
	"font-[var(--cloud-font-mono)] text-[13px] leading-relaxed text-[var(--cloud-ink-2)]";
/// A link's row of words and arrows, in ink.
pub const LINK_ROW: &str =
	"min-w-0 max-w-full flex-row flex-wrap self-start items-center gap-1 text-[var(--cloud-ink)]";
/// A margin note's head: its icon and its label, in the secondary ink.
pub const NOTE_HEAD: &str = "flex-row items-center gap-1.5 text-[var(--cloud-ink-2)]";
/// A slug or a path under a name, such as an organisation's "/acme" or a
/// project's "/ana/blog": [`FIGURE_QUIET`].
pub const SLUG_PATH: &str = FIGURE_QUIET;
/// A section of a page, as a tab on the dashed rule: an environment's
/// Overview, App users and App organisations.
pub const SECTION_TAB: &str = "min-h-11 -mb-px flex-col justify-center rounded-t-lg \
                               border-b-[3px] border-transparent px-2 text-[15px] \
                               text-[var(--cloud-ink-3)] hover:text-[var(--cloud-ink)] \
                               active:text-[var(--cloud-ink)] active:translate-y-px \
                               cursor-pointer";
/// The section you're on: ink words over a square-ended 3px coral bar,
/// as wide as the tab and lying on the dashed rule, as the shared language
/// marks a chosen tab and the drop-ins' tabs draw theirs (`own_look`).
pub const SECTION_TAB_CURRENT: &str = "min-h-11 -mb-px flex-col justify-center rounded-t-lg \
                                       border-b-[3px] border-[var(--cloud-coral)] px-2 \
                                       text-[15px] text-[var(--cloud-ink)] cursor-pointer \
                                       active:translate-y-px";
/// The phones' tab bar, clear of the home indicator below and of a
/// sideways phone's notch at the sides, as the bars above it are.
pub const TAB_BAR: &str =
	"flex md:hidden flex-row items-stretch bg-[var(--cloud-surface)] pb-safe px-safe";
/// A tab.
pub const TAB: &str = "min-h-14 min-w-0 flex-1 flex-col items-center justify-center gap-0.5 px-1 \
                       text-[13px] text-[var(--cloud-ink-3)] active:text-[var(--cloud-ink)] \
                       active:translate-y-px";
/// The tab for the page you're on: ink, under the bar.
pub const TAB_CURRENT: &str = "min-h-14 min-w-0 flex-1 flex-col items-center justify-center gap-0.5 \
                               px-1 text-[13px] text-[var(--cloud-ink)] active:translate-y-px";
/// The 3px ink bar above the current tab's icon. It keeps its height when
/// a long label squeezes the tab.
pub const TAB_BAR_MARK: &str = "h-[3px] w-6 shrink-0 rounded-full bg-[var(--cloud-ink)]";
/// The same space above the other tabs' icons, so nothing shifts.
pub const TAB_BAR_SPACE: &str = "h-[3px] w-6 shrink-0";
/// The page's own column. Its edges clear a landscape phone's sensor
/// housing; beside the rail, the rail does on the left.
pub const CONTENT: &str = "flex-1 pl-safe-offset-4 pr-safe-offset-4 sm:pl-safe-offset-6 \
                           sm:pr-safe-offset-6 md:pl-6 md:pr-safe-offset-6 \
                           xl:pl-8 xl:pr-safe-offset-8 py-6 gap-6 max-w-[1200px] w-full";
/// A page of one column (an organisation list, a form, the account): 720px
/// at most, so every such page shares one measure and its title's action
/// sits on one edge. Grids of cards take the content's full width.
pub const PAGE_NARROW: &str = "w-full max-w-[720px]";
/// A text field.
///
/// Its words are 15px, the body size, beside a mouse at every width; on a
/// touch screen every field is 16px (`(pointer:coarse)` in
/// [`document_css`]), below which iOS zooms the page in when a field takes
/// focus.
pub const INPUT: &str = "min-h-11 rounded-lg border border-[var(--cloud-control-line)] \
                         bg-[var(--cloud-sunken)] px-3 text-[15px] text-[var(--cloud-ink)]";
/// A text field whose value is wrong.
pub const INPUT_ERROR: &str = "min-h-11 rounded-lg border-2 border-[var(--cloud-bad)] \
                               bg-[var(--cloud-sunken)] px-3 text-[15px] text-[var(--cloud-ink)]";
/// An environment in the switcher row: alike whatever its kind.
pub const SWITCH: &str = "rounded-full border border-[var(--cloud-control-line)] px-3 py-1 \
                          text-[13px] text-[var(--cloud-ink)] hover:bg-[var(--cloud-sunken)]";
/// The environment being looked at: a 2px ink frame, sunken, with a check
/// before its name, as every chosen choice is marked.
pub const SWITCH_CURRENT: &str = "flex-row items-center gap-1 rounded-full border-2 \
                                  border-[var(--cloud-ink)] bg-[var(--cloud-sunken)] pl-2 pr-[11px] \
                                  py-[3px] text-[13px] text-[var(--cloud-ink)]";
/// A margin note, the shared callout: an opaque surface with a hairline,
/// a 3px lilac pencil line as its first child, then a pencil and NOTE over
/// its words.
pub const NOTE: &str = "flex-row items-stretch gap-3 rounded-xl border border-[var(--cloud-line)] \
                        bg-[var(--cloud-surface)] p-3";
/// The word over a margin note.
pub const NOTE_LABEL: &str = "font-[var(--cloud-font-mono)] text-[13px] md:text-[12px] \
                              leading-[1.3] tracking-widest text-[var(--cloud-ink-2)]";
/// A margin note's pencil line, in lilac, the hand's colour: mint is kept
/// for the machinery and for what ran.
pub const NOTE_LINE: &str = "w-[3px] rounded-full bg-[var(--cloud-lilac)]";
/// The hand inside a margin note.
pub const NOTE_TEXT: &str = "text-[15px] leading-normal text-[var(--cloud-ink-2)]";
/// A placeholder while something loads. It never shimmers.
pub const SKELETON: &str = "rounded-xl border border-[var(--cloud-line)] bg-[var(--cloud-sunken)]";
/// The wrapper around a control whose focus the console follows. In the
/// browser the ring itself is the document's `:focus-visible` outline
/// ([`document_css`]): a dashed coral ring 4px outside the control, as on every surface, drawn
/// only after keyboard navigation and never moving the layout.
pub const FOCUS_RING: &str = "";
/// The same wrapper while its control isn't focused.
pub const FOCUS_RING_OFF: &str = "";
/// The smallest a pressable gets.
pub const TARGET: &str = "min-h-11 min-w-11 items-center justify-center";
/// First-run display: the sketch face, large.
pub const DISPLAY: &str = "text-[32px] sm:text-[36px] leading-[1.15] text-[var(--cloud-ink)]";
/// A plain text link, drawn with [`LINK_LINE`] under it: ink words that,
/// with their arrow, turn coral together under the pointer (`LINKS`), as
/// on the website and in the docs.
pub const LINK: &str = "text-[15px] text-[var(--cloud-ink)]";
/// A link's words when they're a machine's, such as a hostname: in mono,
/// at [`FIGURE`]'s size, as the same words read unlinked.
pub const LINK_CODE: &str = FIGURE;
/// A link's hover: coral, as every link's words turn, card titles and
/// crumbs included.
pub const LINK_HOVER: &str = "hover:text-[var(--cloud-coral-text)]";
/// The coral pen line under a link: the cue that isn't colour alone.
pub const LINK_LINE: &str = "h-0.5 w-full rounded-full bg-[var(--cloud-coral)]";
/// The faint line under a breadcrumb that leads up, at rest.
pub const CRUMB_LINE: &str = "h-px w-full bg-[var(--cloud-control-line)]";
/// What went wrong with a field, under it.
pub const FIELD_ERROR: &str = "text-[15px] leading-normal text-[var(--cloud-bad)]";
/// A choice in a radio group, at rest.
pub const CHOICE: &str = "min-h-11 flex-row items-center gap-2 rounded-lg border \
                          border-[var(--cloud-control-line)] bg-[var(--cloud-surface)] px-4 \
                          text-[15px] text-[var(--cloud-ink-2)] active:text-[var(--cloud-ink)] \
                          active:translate-y-px";
/// The empty ring before an unchosen choice's name, where the chosen one's
/// ✓ goes: the radio's cue, in the control line.
pub const CHOICE_RING: &str = "h-3.5 w-3.5 rounded-full border border-[var(--cloud-control-line)]";
/// The chosen one: a heavier ink outline and a ✓, not colour alone.
/// The one chosen style across the console and the drop-ins: 2px ink on
/// sunken, with a check before the name. (The drop-ins draw the second
/// pixel inside their 1px line, [`CHOSEN`], so their rows don't shift.)
pub const CHOICE_SELECTED: &str = "min-h-11 flex-row items-center gap-2 rounded-lg border-2 \
                                   border-[var(--cloud-ink)] bg-[var(--cloud-sunken)] px-[15px] \
                                   text-[15px] text-[var(--cloud-ink)]";
/// The account's initial in a circle at the top bar's end.
pub const AVATAR: &str = "h-8 w-8 items-center justify-center rounded-full border \
                          border-[var(--cloud-control-line)] bg-[var(--cloud-sunken)]";
/// [`AVATAR`] on the account page: the top bar's one "current" look, an
/// ink edge on the sunken fill, as the plan chip has on Billing and the
/// rail's current page.
pub const AVATAR_CURRENT: &str = "h-8 w-8 items-center justify-center rounded-full border-2 \
                                  border-[var(--cloud-ink)] bg-[var(--cloud-sunken)]";
/// The initial in [`AVATAR`].
pub const AVATAR_INITIAL: &str = "text-base leading-none text-[var(--cloud-ink)]";
/// The initial in [`AVATAR_CURRENT`].
pub const AVATAR_INITIAL_CURRENT: &str = AVATAR_INITIAL;
/// The product's name beside the mark.
pub const WORDMARK: &str = "text-lg leading-none text-[var(--cloud-ink)]";

// The sheet (§9.2).

/// The page a sheet sits on: the paper, centred.
pub const DESK: &str = "min-h-screen w-full items-center bg-[var(--cloud-desk)] \
                        px-safe-offset-3 pt-8 pb-safe-offset-8 sm:pt-16 sm:pb-safe-offset-16 \
                        text-[var(--cloud-ink)]";
/// The sheet's frame: the paper and its offset block.
pub const SHEET_FRAME: &str = "relative w-full max-w-md";
/// A sheet as wide as the console's one-column pages ([`PAGE_NARROW`]), for
/// a sheet inside the console rather than on its own.
pub const SHEET_FRAME_WIDE: &str = "relative w-full max-w-[720px]";
/// A sheet of paper.
pub const SHEET: &str = "relative flex-col gap-5 rounded-[6px] border \
                         border-[var(--cloud-block)] bg-[var(--cloud-sheet)] px-4 py-6 \
                         sm:px-5 md:px-8 md:py-8";
/// The hard offset block under a sheet.
pub const SHEET_BLOCK: &str =
	"absolute inset-0 translate-x-1 translate-y-1 rounded-[6px] bg-[var(--cloud-block)]";
/// A ruled line across a sheet.
pub const SHEET_RULE: &str = "h-px w-full bg-[var(--cloud-rule)]";
/// A stamp: mono capitals in a tilted box. Add a tone and a rotation.
pub const STAMP: &str = "flex-row items-center self-start rounded-[4px] border-2 px-1.5 py-0.5";
/// A stamp's words. The 2px box gives them their weight.
pub const STAMP_TEXT: &str =
	"font-[var(--cloud-font-mono)] text-[13px] md:text-[12px] tracking-widest leading-none";
/// A sheet's large stamp's words.
pub const STAMP_TEXT_LARGE: &str =
	"font-[var(--cloud-font-mono)] text-[20px] tracking-widest leading-none";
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

#[cfg(test)]
mod tests {
	use super::TOKENS;

	fn value(name: &str) -> (&'static str, &'static str) {
		let token = TOKENS
			.iter()
			.find(|token| token.name == name)
			.unwrap_or_else(|| panic!("no token {name}"));
		(token.light, token.dark)
	}

	/// A token named for its role that shares another's value keeps it, so
	/// a change to one reaches both: the button is the sun, its frame and a
	/// raised sheet's block are the ink, and a sheet's rules are the line.
	#[test]
	fn role_tokens_keep_the_values_they_share() {
		assert_eq!(value("button"), value("sun"));
		assert_eq!(value("button-line"), value("ink"));
		assert_eq!(value("block"), value("ink"));
		assert_eq!(value("rule"), value("line"));
		assert_eq!(value("underside").0, value("ink").0);
		assert_eq!(value("on-underside").0, value("ink").1);
		assert_eq!(value("link-hover").0, value("coral-text").0);
		assert_eq!(value("link-hover").1, value("sun").1);
	}

	/// Every token is named once.
	#[test]
	fn tokens_are_named_once() {
		for (index, token) in TOKENS.iter().enumerate() {
			assert!(
				TOKENS[..index].iter().all(|other| other.name != token.name),
				"{} is named twice",
				token.name
			);
		}
	}
}
