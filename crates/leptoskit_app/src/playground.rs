//! Static playground shell. Its browser controller is a separate, page-only
//! module.
#[cfg(feature = "server")]
use leptoskit::web::HtmlElement;
#[cfg(feature = "server")]
use leptoskit::web::html;

#[cfg(feature = "server")]
pub fn html(origin: &str) -> String {
	let page = html::html()
		.attr("lang", "en")
		.child(page_head(origin))
		.child(
			html::body().child(
				html::main()
					.id("playground")
					.attr("data-service", SERVICE)
					// A way back to the site and on into the docs, so a reader
					// who liked what they made has somewhere to go next.
					.child(
						html::nav()
							.class("play-nav")
							.attr("aria-label", "Site")
							.child(html::a().attr("href", "/").text("← leptoskit"))
							.child(html::a().attr("href", "/docs/").text("Docs"))
							.child(
								html::a()
									.attr("href", "/docs/guide/01-installation.html")
									.text("Get started →"),
							),
					)
					.child(html::p().class("eyebrow").text("YOUR NEXT SMALL IDEA"))
					.child(html::h1().text("Make something move."))
					.child(
						html::p().text("Real Rust. Real components. A little room to experiment."),
					)
					.child(toolbar())
					.child(
						html::p()
							.id("status")
							.attr("role", "status")
							.attr("aria-live", "polite")
							.text("Ready · Run with ⌘ / Ctrl + Enter"),
					)
					.child(
						html::div()
							.class("play-panels")
							.child(source_panel())
							.child(output_panel()),
					)
					.child(
						html::section()
							.id("diagnostics")
							.attr("aria-label", "Compiler diagnostics"),
					)
					.child(html::p().class("play-note").text(
						"The server compiles your code without network access. The preview runs \
						 in a sandbox with network access blocked. Share links store code in the \
						 URL, not a database.",
					))
					.child(
						html::noscript().text("Enable JavaScript to compile and run this source."),
					),
			),
		);
	format!("<!doctype html>{}", page.to_html_string())
}

#[cfg(feature = "server")]
fn page_head(origin: &str) -> HtmlElement {
	html::head()
		.child(html::meta().attr("charset", "utf-8"))
		.child(
			html::meta()
				.attr("name", "viewport")
				.attr("content", "width=device-width, initial-scale=1"),
		)
		.child(html::meta().attr("name", "description").attr(
			"content",
			"Write real Rust, compile leptoskit components, and run them in your browser.",
		))
		.child(html::title().text("leptoskit playground · Make something move"))
		.child(
			html::link()
				.attr("rel", "canonical")
				.attr("href", format!("{}/play/", origin.trim_end_matches('/'))),
		)
		.child(
			html::link()
				.attr("rel", "icon")
				.attr("href", "/docs/assets/mark.svg"),
		)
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
fn source_panel() -> HtmlElement {
	html::section()
		.attr("aria-labelledby", "source-label")
		.child(
			html::label()
				.id("source-label")
				.attr("for", "source")
				.text("Your Rust code"),
		)
		.child(
			html::textarea()
				.id("source")
				.attr("spellcheck", "false")
				.attr("autocapitalize", "off")
				.attr("autocomplete", "off")
				.attr("aria-describedby", "editor-help")
				.text(STARTER),
		)
		.child(
			html::p()
				.id("editor-help")
				.text("Tab indents. Escape, then Tab moves to the next control."),
		)
}

#[cfg(feature = "server")]
fn output_panel() -> HtmlElement {
	html::section()
		.attr("aria-label", "Live output")
		.child(
			html::div()
				.class("play-tools")
				.child(html::h2().text("Live web app"))
				.child(html::button().id("reload").text("Reload"))
				.child(html::button().id("stop").text("Stop")),
		)
		// Until the first run, the pane says what will appear in it rather
		// than standing as an empty box.
		.child(
			html::div().id("output").child(
				html::p()
					.class("play-empty")
					.text("Press Run and your app appears here."),
			),
		)
}

#[cfg(feature = "server")]
fn toolbar() -> HtmlElement {
	html::div()
		.class("play-tools")
		.child(html::label().attr("for", "starter").text("Start with"))
		.child(
			html::select().id("starter").children(
				["Counter", "Form", "List", "Motion", "Layout"]
					.map(|name| html::option().attr("value", name).text(name)),
			),
		)
		// "▶" runs it here; "↗" would say it leaves the site.
		.child(html::button().id("run").text("Run ▶"))
		.child(html::button().id("share").text("Share link"))
}

pub const SERVICE: &str = match option_env!("LEPTOSKIT_PLAY_SERVICE") {
	Some(value) => value,
	None => "https://play-api.leptoskit.dev",
};

pub const STARTER: &str = include_str!("../web/play-counter.rs");
