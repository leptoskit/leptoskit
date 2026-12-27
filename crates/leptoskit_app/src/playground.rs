//! Static playground shell. Its browser controller is a separate, page-only
//! module.
#[cfg(feature = "server")]
use leptoskit::web::HtmlElement;
#[cfg(feature = "server")]
use leptoskit::web::RawHtml;
#[cfg(feature = "server")]
use leptoskit::web::html;

#[cfg(feature = "server")]
pub fn html(origin: &str) -> String {
	let page = html::html()
		.attr("lang", "en")
		.child(page_head(origin))
		.child(
			html::body()
				.class("play-page")
				.child(
					html::a()
						.id("skip")
						.attr("href", "#playground")
						.text("Skip to playground"),
				)
				.child(site_header())
				.child(
					html::main()
						.id("playground")
						.attr("tabindex", "-1")
						.attr("data-service", SERVICE)
						.child(
							html::noscript().class("play-noscript").child(
								html::p()
									.text(
										"Enable JavaScript to compile and run Rust code in the \
										 playground. You can still read the starter code below or ",
									)
									.child(
										html::a()
											.attr("href", "/docs/guide/01-installation.html")
											.text("install leptoskit locally"),
									)
									.text("."),
							),
						)
						.child(
							html::div()
								.class("play-intro")
								.child(html::p().class("play-eyebrow").text("Your next small idea"))
								.child(html::h1().text("Make something move."))
								.child(html::p().class("play-lede").text(
									"Real Rust. Real components. A little room to experiment.",
								)),
						)
						.child(toolbar())
						.child(status_bar())
						.child(
							html::div()
								.class("play-panels")
								.child(source_panel())
								.child(output_panel()),
						)
						.child(html::p().id("editor-help").class("play-help").text(
							"Tab indents. Press Escape, then Tab to move to the next control.",
						))
						.child(
							html::section()
								.id("diagnostics")
								.attr("aria-labelledby", "diagnostics-heading")
								.bool_attr("hidden", true),
						)
						.child(html::p().class("play-note").text(
							"The server compiles your code without network access. The preview runs \
							 in a sandbox with network access blocked. Share links store code in the \
							 URL, not a database.",
						)),
				)
				.child(site_footer()),
		);
	format!("<!doctype html>{}", page.to_html_string())
}

#[cfg(feature = "server")]
fn open_graph(property: &'static str, content: impl Into<String>) -> HtmlElement {
	html::meta()
		.attr("property", property)
		.attr("content", content)
}

#[cfg(feature = "server")]
fn page_head(origin: &str) -> HtmlElement {
	let title = "leptoskit playground · Make something move";
	let description =
		"Write real Rust, compile leptoskit components, and run them in your browser.";
	let canonical = format!("{}/play/", origin.trim_end_matches('/'));
	html::head()
		.child(html::meta().attr("charset", "utf-8"))
		.child(
			html::meta()
				.attr("name", "viewport")
				.attr("content", "width=device-width, initial-scale=1"),
		)
		.child(
			html::meta()
				.attr("name", "description")
				.attr("content", description),
		)
		.child(
			html::meta()
				.attr("name", "color-scheme")
				.attr("content", "light dark"),
		)
		.child(html::script().attr("src", "/docs/_leptoskit/theme.js"))
		.child(html::noscript().raw_html(RawHtml::trusted(
			"<style>.play-toolbar,.play-status-bar,.play-panel-actions,#play-theme,#play-lettering,#editor-help,.play-empty{display:none!important}.play-noscript,.play-empty-nojs{display:block!important}</style>",
		)))
		.child(html::title().text(title))
		.child(html::link().attr("rel", "canonical").attr("href", &canonical))
		.child(open_graph("og:type", "website"))
		.child(open_graph("og:site_name", "leptoskit"))
		.child(open_graph("og:title", title))
		.child(open_graph("og:description", description))
		.child(open_graph("og:url", canonical))
		.child(open_graph("og:image", crate::site::SOCIAL_IMAGE))
		.child(
			html::meta()
				.attr("name", "twitter:card")
				.attr("content", "summary_large_image"),
		)
		.child(
			html::link()
				.attr("rel", "icon")
				.attr("href", "/docs/assets/mark.svg"),
		)
		.children(crate::site::LANDING_FONTS.map(|font| {
			html::link()
				.attr("rel", "preload")
				.attr("href", font)
				.attr("as", "font")
				.attr("type", "font/woff2")
				.attr("crossorigin", "")
		}))
		.child(
			html::link()
				.attr("rel", "stylesheet")
				.attr("href", "/docs/theme/skribble.css"),
		)
		.child(
			html::link()
				.attr("rel", "stylesheet")
				.attr("href", "/landing.css"),
		)
		.child(
			html::link()
				.attr("rel", "stylesheet")
				.attr("href", "/playground.css"),
		)
		.child(
			html::script()
				.attr("type", "module")
				.attr("src", "/play/playground.mjs"),
		)
}

#[cfg(feature = "server")]
fn site_header() -> HtmlElement {
	html::header()
		.class("play-header")
		.child(
			html::div()
				.class("play-header-start")
				.child(
					html::a()
						.class("play-brand")
						.attr("href", "/")
						.attr("aria-label", "leptoskit home")
						.child(
							html::img()
								.attr("src", "/docs/assets/mark.svg")
								.attr("alt", "")
								.attr("width", "36")
								.attr("height", "36"),
						)
						.child(html::span().class("play-brand-name").text("leptoskit")),
				)
				.child(html::span().class("play-section-tag").text("Playground")),
		)
		.child(
			html::nav()
				.class("play-nav")
				.attr("aria-label", "Site")
				.child(html::a().attr("href", "/docs/").text("Docs"))
				.child(
					html::a()
						.attr("href", "/docs/examples.html")
						.text("Examples"),
				),
		)
		.child(
			html::div()
				.class("play-header-actions")
				.child(
					html::a()
						.class("play-github")
						.attr("href", crate::landing::REPOSITORY)
						.attr("aria-label", "GitHub, external")
						.text("GitHub")
						.child(html::span().attr("aria-hidden", "true").text("\u{a0}↗")),
				)
				.child(
					html::button()
						.id("play-lettering")
						.attr("type", "button")
						// Named for what it does, as the theme switch is
						// (playground.mjs keeps the name in step);
						// playground.css writes the lettering it switches to
						// beside "Aa".
						.attr("aria-label", "Switch to plain lettering")
						.attr("title", "Switch to plain lettering")
						.child(html::span().attr("aria-hidden", "true").text("Aa"))
						.child(
							html::span()
								.attr("aria-hidden", "true")
								.class("play-lettering-word"),
						),
				)
				.child(
					html::button()
						.id("play-theme")
						.attr("type", "button")
						.attr("aria-label", "Switch between light and dark"),
				),
		)
		.child(
			html::a()
				.class("play-cta")
				.attr("href", "/docs/guide/01-installation.html")
				.text("Get started")
				.child(html::span().attr("aria-hidden", "true").text("\u{a0}→")),
		)
}

#[cfg(feature = "server")]
fn toolbar() -> HtmlElement {
	html::div()
		.class("play-tools play-toolbar")
		.child(
			html::div()
				.class("play-starter-wrap")
				.child(html::label().attr("for", "starter").text("Start with"))
				.child(
					html::div().class("play-select-box").child(
						html::select().id("starter").children(
							["Counter", "Form", "List", "Motion", "Layout"]
								.map(|name| html::option().attr("value", name).text(name)),
						),
					),
				),
		)
		.child(
			html::div()
				.class("play-toolbar-actions")
				// "▶" runs it here; "↗" would say it leaves the site.
				.child(
					html::button()
						.id("run")
						.attr("type", "button")
						.attr("aria-keyshortcuts", "Control+Enter Meta+Enter")
						.text("Run")
						.child(html::span().attr("aria-hidden", "true").text("\u{a0}▶")),
				)
				.child(
					html::button()
						.id("share")
						.attr("type", "button")
						.text("Share link"),
				),
		)
}

#[cfg(feature = "server")]
fn status_bar() -> HtmlElement {
	html::div()
		.class("play-status-bar")
		.child(
			html::p()
				.id("status")
				.attr("role", "status")
				.attr("aria-live", "polite")
				.text("Ready"),
		)
		.child(
			html::span()
				.id("elapsed")
				.class("play-elapsed")
				.attr("aria-hidden", "true"),
		)
		.child(
			html::span()
				.id("shortcut-hint")
				.class("play-shortcut")
				.attr("aria-hidden", "true")
				.text("Press ")
				.child(html::kbd().id("shortcut-mod").text("Ctrl"))
				.text(" + ")
				.child(html::kbd().text("Enter"))
				.text(" to run"),
		)
		.child(
			html::span()
				.id("editor-announce")
				.class("lk-visually-hidden")
				.attr("role", "status")
				.attr("aria-live", "polite"),
		)
}

#[cfg(feature = "server")]
fn source_panel() -> HtmlElement {
	html::section()
		.class("play-panel")
		.attr("aria-labelledby", "source-label")
		.child(
			html::div()
				.class("play-panel-head")
				.child(
					html::h2()
						.id("source-label")
						.child(html::label().attr("for", "source").text("Your Rust code")),
				)
				.child(
					html::span()
						.class("play-panel-meta")
						.attr("aria-hidden", "true")
						.text("Rust"),
				),
		)
		.child(
			html::div().class("play-editor-frame").child(
				html::textarea()
					.id("source")
					.attr("spellcheck", "false")
					.attr("autocapitalize", "off")
					.attr("autocomplete", "off")
					.attr("aria-describedby", "editor-help")
					.text(STARTER),
			),
		)
}

#[cfg(feature = "server")]
fn output_panel() -> HtmlElement {
	html::section()
		.class("play-panel")
		.attr("aria-labelledby", "output-label")
		.child(
			html::div()
				.class("play-panel-head")
				.child(html::h2().id("output-label").text("Live web app"))
				.child(
					html::div()
						.class("play-panel-actions")
						.child(
							html::button()
								.id("reload")
								.attr("type", "button")
								.bool_attr("disabled", true)
								.text("Reload"),
						)
						.child(
							html::button()
								.id("stop")
								.attr("type", "button")
								.bool_attr("disabled", true)
								.text("Stop"),
						),
				),
		)
		// Until the first run, the pane says what will appear in it rather
		// than standing as an empty box.
		.child(
			html::div()
				.id("output")
				.class("play-output-frame")
				.child(
					html::p()
						.class("play-empty")
						.text("Press Run and your app appears here."),
				)
				.child(
					html::p()
						.class("play-empty play-empty-nojs")
						.text("JavaScript is required to compile and run the live preview."),
				),
		)
}

#[cfg(feature = "server")]
fn site_footer() -> HtmlElement {
	html::footer()
		.class("play-footer")
		.child(
			html::div()
				.class("play-footer-brand")
				.child(
					html::a()
						.attr("href", "/")
						.class("play-footer-name")
						.child(
							html::img()
								.attr("src", "/docs/assets/mark.svg")
								.attr("alt", "")
								.attr("width", "24")
								.attr("height", "24"),
						)
						.child(html::span().text("leptoskit")),
				)
				.child(
					html::p()
						.class("play-footer-tagline")
						.text("One Rust codebase for web, mobile, desktop, and terminal apps."),
				),
		)
		.child(
			html::nav().attr("aria-label", "Footer").child(
				html::ul()
					.class("play-footer-links")
					.child(html::li().child(html::a().attr("href", "/").text("Home")))
					.child(html::li().child(html::a().attr("href", "/docs/").text("Docs")))
					.child(
						html::li().child(
							html::a()
								.attr("href", "/docs/examples.html")
								.text("Examples"),
						),
					)
					.child(
						html::li().child(
							html::a()
								.attr("href", crate::landing::REPOSITORY)
								.attr("aria-label", "Source code, external")
								.text("Source code")
								.child(html::span().attr("aria-hidden", "true").text("\u{a0}↗")),
						),
					)
					.child(
						html::li().child(
							html::a()
								.attr("href", format!("{}/releases", crate::landing::REPOSITORY))
								.attr("aria-label", "Releases, external")
								.text("Releases")
								.child(html::span().attr("aria-hidden", "true").text("\u{a0}↗")),
						),
					)
					.child(
						html::li().child(
							html::a()
								.attr("href", format!("{}/issues", crate::landing::REPOSITORY))
								.attr("aria-label", "Report an issue, external")
								.text("Report an issue")
								.child(html::span().attr("aria-hidden", "true").text("\u{a0}↗")),
						),
					)
					.child(
						html::li().child(
							html::a()
								.attr("href", "/docs/llms.txt")
								.class("play-footer-file")
								.text("llms.txt"),
						),
					),
			),
		)
}

pub const SERVICE: &str = match option_env!("LEPTOSKIT_PLAY_SERVICE") {
	Some(value) => value,
	None => "https://play-api.leptoskit.dev",
};

pub const STARTER: &str = include_str!("../web/play-counter.rs");
