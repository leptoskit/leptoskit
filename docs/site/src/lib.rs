//! The leptoskit documentation site: the book in `docs/src`, built with
//! `leptoskit_docs`, plus the handful of components only these docs use.

pub mod ink;
pub mod play;

use std::path::Path;
use std::path::PathBuf;

use leptoskit_docs::Children;
use leptoskit_docs::Components;
use leptoskit_docs::HtmlNode;
use leptoskit_docs::PropError;
use leptoskit_docs::Props;
use leptoskit_docs::Server;
use leptoskit_docs::Site;
use leptoskit_web::HtmlElement;
use leptoskit_web::html;

/// Where the site is published: the public domain's documentation root.
pub const URL: &str = "https://leptoskit.dev/docs/";

/// The repository the docs live in.
pub const REPOSITORY: &str = "https://github.com/leptoskit/leptoskit";

/// The book: `docs/src`, beside this crate.
pub fn book() -> PathBuf {
	Path::new(env!("CARGO_MANIFEST_DIR")).join("../src")
}

/// The release the docs describe: the workspace's version without its
/// patch number, such as `0.4`, as the landing page shows it.
fn release() -> &'static str {
	let version = env!("CARGO_PKG_VERSION");
	version
		.match_indices('.')
		.nth(1)
		.map_or(version, |(at, _)| &version[..at])
}

/// The leptoskit site for the book in `root`.
pub fn site(root: impl Into<PathBuf>) -> Site {
	let mut site = Site::new(root)
		.title("leptoskit")
		.description(
			"One Rust component tree for the web and real native widgets on every platform.",
		)
		.url(URL)
		.repository(REPOSITORY)
		.version(release())
		.edit_url(format!("{REPOSITORY}/edit/main/docs/src/{{path}}"))
		.favicon("assets/mark.svg")
		.social_image("https://f002.backblazeb2.com/file/leptoskit/docs/social.png")
		.stylesheet("theme/leptoskit.css")
		.stylesheet("theme/skribble.css")
		.stylesheet("theme/play.css")
		.script("theme/play.js")
		.external_fonts(false)
		// The Latin subsets the first screen draws in, fetched beside the
		// stylesheets instead of after them, so text never waits on them.
		.preload_font("assets/fonts/skribble/SkribbleNotoSketch-Latin.woff2")
		.preload_font("assets/fonts/skribble/SkribbleMonoPlayful-Latin.woff2")
		.components(components());

	for (name, bytes) in ink::files() {
		site = site.generated_asset(name, bytes);
	}

	site
}

/// The built-in components and the ones only these docs use:
///
/// - `<Hero start="…" next="…" next-label="…">` opens the home page: the
///   mark, whose mint piece lands as the page loads, beside the Markdown it
///   wraps, a call to action, and a second link (the source on GitHub
///   unless `next` names another page).
/// - `<Gallery>` holding `<Shot src="…" alt="…" title="…" wide>`: rendered
///   screens with captions.
/// - `<Play app="…" title="…" description="…" start="?…" width="…" height="…"
///   native="…">`: an example's real web build in a framed player, with back,
///   reload, and open-in-a-new-tab controls and, given `native`, a switch to
///   the AppKit render (see [`play`]). Works inside a `<Gallery>`.
/// - `<Swatches>` holding `<Swatch name="…" color="#…" />`: the brand colours.
/// - `<Logos>` holding `<Logo src="…" label="…" ink />`: logo files on paper or
///   ink.
pub fn components() -> Components {
	Components::new()
		.with("Hero", |props, children| {
			let start = props
				.url("start")
				.ok_or_else(|| PropError::new("<Hero> needs a `start` link"))??;
			let next = match props.url("next").transpose()? {
				Some(href) => Some((
					href,
					leptoskit_docs::smart_quotes(props.require("next-label")?),
				)),
				None => None,
			};
			Ok(hero(start, next, children))
		})
		.with("Gallery", |_props, children| {
			Ok(html::div().class("lk-gallery").child(children()).into())
		})
		.with("Shot", shot)
		.with("Play", player)
		.with("Swatches", |_props, children| {
			Ok(html::div().class("lk-swatches").child(children()).into())
		})
		.with("Swatch", |props, _children| {
			let name = props.require("name")?;
			let color = props.require("color")?;
			Ok(swatch(name, color))
		})
		.with("Logos", |_props, children| {
			Ok(html::div().class("lk-logos").child(children()).into())
		})
		.with("Logo", |props, _children| {
			let src = props
				.url("src")
				.ok_or_else(|| PropError::new("<Logo> needs a `src` image"))??;
			let label = props.require("label")?;
			let alt = props.require("alt")?;
			let ink = props.parse("ink")?.unwrap_or(false);
			Ok(logo(src, label, alt, ink))
		})
}

/// The arrow every call to action on the site ends with: `→` stays on the
/// site, `↗` leaves it. Hidden from screen readers, which hear the words
/// alone.
fn arrow(external: bool) -> HtmlElement {
	html::span()
		.attr("aria-hidden", "true")
		.text(if external { "\u{a0}↗" } else { "\u{a0}→" })
}

fn hero(start: String, next: Option<(String, String)>, children: Children) -> HtmlNode {
	let (next, label) =
		next.unwrap_or_else(|| (REPOSITORY.to_owned(), "Source on GitHub".to_owned()));
	let external = next.starts_with("http");
	html::section()
		.class("lk-hero")
		.child(
			html::div()
				.class("lk-hero-mark")
				.attr("aria-hidden", "true")
				.child(html::span().class("lk-box lk-box-tall"))
				.child(html::span().class("lk-box lk-box-square"))
				.child(html::span().class("lk-box lk-box-slot"))
				.child(html::span().class("lk-box lk-box-ota")),
		)
		.child(
			html::div().class("lk-hero-copy").child(children()).child(
				html::p()
					.class("lk-hero-actions")
					.child(
						html::a()
							.attr("href", start)
							.class("lk-button lk-button-primary")
							.text("Get started")
							.child(arrow(false)),
					)
					.child(
						html::a()
							.attr("href", next)
							.class("lk-button")
							.text(label)
							.child(arrow(external)),
					),
			),
		)
		.into()
}

fn shot(props: &Props<'_>, children: Children) -> Result<HtmlNode, PropError> {
	let src = props
		.url("src")
		.ok_or_else(|| PropError::new("<Shot> needs a `src` image"))??;
	let alt = props.require("alt")?;
	let title = leptoskit_docs::smart_quotes(props.require("title")?);
	let wide = props.parse("wide")?.unwrap_or(false);
	let (width, height) = if wide {
		("1200", "800")
	} else {
		("390", "844")
	};

	Ok(html::figure()
		.class(if wide {
			"lk-shot lk-shot-wide"
		} else {
			"lk-shot"
		})
		.child(
			html::img()
				.attr("src", src)
				.attr("alt", alt)
				.attr("loading", "lazy")
				.attr("width", width)
				.attr("height", height),
		)
		.child(
			html::figcaption()
				.child(html::strong().text(title))
				.child(children()),
		)
		.into())
}

/// The phone viewport, in CSS pixels, that players use unless told
/// otherwise: the gallery's phone screens and Field are laid out for it.
const PHONE: (u32, u32) = (390, 844);

struct PlayerStage<'a> {
	title: &'a str,
	description: &'a str,
	description_id: &'a str,
	source: String,
	sandbox: &'static str,
	width: u32,
	height: u32,
	native: Option<String>,
}

/// A player: the example's web build, loaded into a sandboxed frame by
/// `theme/play.js` as it nears the viewport, laid out at its own `width` and
/// `height` and scaled to the column, so it never shifts the page. Without
/// JavaScript, which the apps need anyway, the native render shows instead.
fn player(props: &Props<'_>, children: Children) -> Result<HtmlNode, PropError> {
	let name = props.require("app")?;
	let example = play::example(name).ok_or_else(|| {
		PropError::new(format!(
			"<Play app=\"{name}\"> is not an example the docs build; add it to `play::EXAMPLES`"
		))
	})?;
	let start = props.get("start").unwrap_or_default();
	if !(start.is_empty()
		|| start.starts_with('?')
			&& start[1..]
				.bytes()
				.all(|byte| byte.is_ascii_alphanumeric() || b"=&-_.".contains(&byte)))
	{
		return Err(PropError::new(format!(
			"`start=\"{start}\"` on <Play> must be a query string such as `?screen=chat`"
		)));
	}
	let raw_title = props.require("title")?;
	let title = leptoskit_docs::smart_quotes(raw_title);
	let description = props.require("description")?;

	let width = props.parse::<u32>("width")?.unwrap_or(PHONE.0);
	let height = props.parse::<u32>("height")?.unwrap_or(PHONE.1);

	if width == 0 || height == 0 {
		return Err(PropError::new(
			"<Play> needs a `width` and `height` above zero",
		));
	}

	let native = props.url("native").transpose()?;
	let bar = player_bar(&title, native.is_some());

	let id = format!(
		"lk-play-{}",
		raw_title
			.chars()
			.map(|character| {
				if character.is_ascii_alphanumeric() {
					character.to_ascii_lowercase()
				} else {
					'-'
				}
			})
			.collect::<String>()
	);
	let description_id = format!("{id}-description");
	let class = if width > height {
		"lk-play lk-play-wide"
	} else {
		"lk-play"
	};

	let stage = player_stage(PlayerStage {
		title: &title,
		description,
		description_id: &description_id,
		source: format!("{}/{}/{start}", play::DIRECTORY, example.name),
		sandbox: example.sandbox(),
		width,
		height,
		native,
	});

	// The figure is named by its title alone: the whole caption would read
	// the description twice, once here and once from the frame.
	let title_id = format!("{id}-title");
	// A keyboard can pass the app by: a gallery's apps were 75 tab stops,
	// one alone 38. The link leads to the caption, after the app.
	let end_id = format!("{id}-end");
	Ok(html::figure()
		.id(id)
		.attr("aria-labelledby", &title_id)
		.attr("data-lk-play", "")
		.attr("data-width", width.to_string())
		.attr("data-height", height.to_string())
		// The ratio lets play.css narrow a phone-shaped device when its
		// height is capped, so the frame hugs the screen.
		.attr(
			"style",
			format!("--lk-play-width: {width}px; --lk-play-ratio: {width} / {height};"),
		)
		.class(class)
		.child(
			html::a()
				.attr("href", format!("#{end_id}"))
				.class("lk-play-skip")
				.text(format!("Skip past the {title} example")),
		)
		.child(html::div().class("lk-play-device").child(bar).child(stage))
		.child(
			html::figcaption()
				.id(end_id)
				.attr("tabindex", "-1")
				.child(html::strong().id(title_id).text(title))
				.text(" ")
				// The description is for `aria-describedby` and the
				// screenshot's alt text; the caption's own words say the
				// rest, so it isn't shown twice.
				.child(
					html::span()
						.id(description_id)
						.class("lk-visually-hidden")
						.text(description),
				)
				.text(" ")
				.child(children()),
		)
		.into())
}

fn player_stage(stage: PlayerStage<'_>) -> HtmlElement {
	let width_str = stage.width.to_string();
	let height_str = stage.height.to_string();
	let native_image = stage.native.as_deref().map(|source| {
		html::img()
			.attr("data-src", source)
			.attr("alt", stage.description)
			.attr("width", &width_str)
			.attr("height", &height_str)
			.bool_attr("hidden", true)
			.class("lk-play-native")
	});
	// The apps need JavaScript, so without it the native render stands in.
	let fallback = match stage.native {
		Some(source) => html::noscript().child(
			html::img()
				.attr("src", source)
				.attr("alt", stage.description)
				.attr("width", &width_str)
				.attr("height", &height_str)
				.class("lk-play-native"),
		),
		None => html::noscript().child(
			html::p()
				.class("lk-play-message")
				.text(format!("{} plays here with JavaScript on.", stage.title)),
		),
	};

	html::div()
		.attr(
			"style",
			format!("aspect-ratio: {} / {};", stage.width, stage.height),
		)
		.class("lk-play-stage")
		.child(
			html::div()
				.class("lk-play-skeleton")
				.attr("aria-hidden", "true")
				.child(html::span())
				.child(html::span())
				.child(html::span())
				.child(html::span()),
		)
		.child(
			html::iframe()
				.attr("title", format!("{}, playable", stage.title))
				.attr("aria-describedby", stage.description_id)
				.attr("data-src", stage.source)
				.attr("sandbox", stage.sandbox)
				.attr("referrerpolicy", "no-referrer")
				.attr("width", width_str)
				.attr("height", height_str)
				.class("lk-play-frame"),
		)
		.child_opt(native_image)
		.child(fallback)
		.child(
			html::p()
				.class("lk-play-status")
				.attr("role", "status")
				.attr("data-lk-play-status", ""),
		)
}

fn icon_svg(path_d: &'static str) -> HtmlElement {
	html::svg()
		.attr("viewBox", "0 0 24 24")
		.attr("width", "18")
		.attr("height", "18")
		.attr("aria-hidden", "true")
		.child(html::path().attr("d", path_d))
}

/// A player's toolbar: back through the app's own history, what renders it
/// and, with a native render, the switch to it, then reload and open in a new
/// tab. `theme/play.js` enables the controls once it runs.
fn player_bar(title: &str, native: bool) -> HtmlElement {
	let switch = native.then(|| {
		html::span()
			.attr("role", "group")
			.attr("aria-label", format!("{title}: renderer"))
			.class("lk-play-switch")
			.child(
				html::button()
					.attr("type", "button")
					.attr("data-lk-play-view", "web")
					.attr("aria-pressed", "true")
					.bool_attr("disabled", true)
					.text("Web"),
			)
			.child(
				html::button()
					.attr("type", "button")
					.attr("data-lk-play-view", "native")
					.attr("aria-pressed", "false")
					.bool_attr("disabled", true)
					.text("AppKit"),
			)
	});

	html::div()
		.class("lk-play-bar")
		.child(
			html::button()
				.attr("type", "button")
				.attr("data-lk-play-back", "")
				.attr("aria-label", format!("Back in {title}"))
				.attr("title", "Back")
				.bool_attr("disabled", true)
				.class("lk-icon-button")
				.child(icon_svg("M15 5l-7 7 7 7")),
		)
		.child(
			html::span()
				.class("lk-play-label")
				.attr("data-lk-play-label", "")
				.text("Web build, in your browser"),
		)
		.child_opt(switch)
		.child(
			html::button()
				.attr("type", "button")
				.attr("data-lk-play-reload", "")
				.attr("aria-label", format!("Reload {title}"))
				.attr("title", "Reload")
				.bool_attr("disabled", true)
				.class("lk-icon-button")
				.child(icon_svg("M19 12a7 7 0 1 1-2.05-4.95M19 4v4h-4")),
		)
		.child(
			html::a()
				.attr("data-lk-play-open", "")
				.attr("target", "_blank")
				.attr("rel", "noopener")
				.attr("aria-label", format!("Open {title} in a new tab"))
				.attr("title", "Open in a new tab")
				.class("lk-icon-button")
				.child(icon_svg("M14 5h5v5M19 5l-8 8M17 14v5H5V7h5")),
		)
}

fn swatch(name: &str, color: &str) -> HtmlNode {
	html::div()
		.class("lk-swatch")
		.child(
			html::span()
				.attr("style", format!("background: {color};"))
				.class("lk-swatch-chip"),
		)
		.child(html::strong().text(name))
		.child(html::code().text(color))
		.into()
}

/// A logo file on the brand page: on that page the logos are the content,
/// so each says what it shows (`alt`), and its caption names its file.
fn logo(src: String, label: &str, alt: &str, ink: bool) -> HtmlNode {
	html::figure()
		.class(if ink {
			"lk-logo-tile lk-on-ink"
		} else {
			"lk-logo-tile"
		})
		.child(html::img().attr("src", src).attr("alt", alt))
		.child(html::figcaption().text(label))
		.into()
}

/// Build or serve the leptoskit documentation site.
#[derive(Debug, clap::Parser)]
#[command(name = "leptoskit_docs_site")]
pub enum Cli {
	/// Build the site.
	Build {
		/// Where to write the site. Defaults to `docs/dist`.
		#[arg(long)]
		out: Option<PathBuf>,
	},
	/// Build the site, serve it, and rebuild and reload on every edit.
	Serve {
		/// Where to write the site. Defaults to `docs/dist`.
		#[arg(long)]
		out: Option<PathBuf>,
		/// The port to listen on, on 127.0.0.1.
		#[arg(long, default_value_t = 4400)]
		port: u16,
	},
}

impl Cli {
	/// Runs the command. `build` returns `None` once the site is written;
	/// `serve` returns the running server, which the caller waits on.
	pub fn run(self) -> Result<Option<Server>, leptoskit_docs::Error> {
		let default_out = || book().join("../dist");

		match self {
			Self::Build { out } => {
				let out = out.unwrap_or_else(default_out);
				let build = site(book()).build(&out)?;
				eprintln!(
					"built {} pages and copied {} files into {}",
					build.pages,
					build.files,
					out.display()
				);
				Ok(None)
			}
			Self::Serve { out, port } => {
				let server =
					site(book()).serve(out.unwrap_or_else(default_out), ("127.0.0.1", port))?;
				eprintln!("serving the docs at http://{}/", server.address());
				Ok(Some(server))
			}
		}
	}
}
