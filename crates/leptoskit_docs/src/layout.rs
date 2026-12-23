//! The page around every chapter: header, chapter navigation, table of
//! contents, pager, and search dialog.

use leptoskit_web::HtmlElement;
use leptoskit_web::HtmlNode;
use leptoskit_web::RawHtml;
use leptoskit_web::html;

use crate::Heading;
use crate::Site;
use crate::Summary;
use crate::SummaryItem;
use crate::site::ASSETS;
use crate::site::output_path;
use crate::summary::Chapter;

const FONTS: &str = "https://fonts.googleapis.com/css2?family=Bricolage+Grotesque:opsz,wght@12..96,500;12..96,700;12..96,800&family=Instrument+Sans:ital,wght@0,400;0,500;0,600;1,400&family=JetBrains+Mono:wght@400;500&display=swap";

const MENU_ICON: &str = r#"<svg class="lk-menu-open" viewBox="0 0 24 24" width="20" height="20" aria-hidden="true"><path d="M4 7h16M4 12h16M4 17h10" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"/></svg><svg class="lk-menu-close" viewBox="0 0 24 24" width="20" height="20" aria-hidden="true"><path d="M6 6l12 12M18 6 6 18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"/></svg>"#;
const SEARCH_ICON: &str = r#"<svg viewBox="0 0 24 24" width="16" height="16" aria-hidden="true"><circle cx="11" cy="11" r="6.5" fill="none" stroke="currentColor" stroke-width="2"/><path d="m16 16 4 4" stroke="currentColor" stroke-width="2" stroke-linecap="round"/></svg>"#;
const THEME_ICON: &str = r#"<svg class="lk-sun" viewBox="0 0 24 24" width="20" height="20" aria-hidden="true"><circle cx="12" cy="12" r="4" fill="none" stroke="currentColor" stroke-width="2"/><path d="M12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4" stroke="currentColor" stroke-width="2" stroke-linecap="round"/></svg><svg class="lk-moon" viewBox="0 0 24 24" width="20" height="20" aria-hidden="true"><path d="M20 14.5A8 8 0 0 1 9.5 4a8 8 0 1 0 10.5 10.5Z" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round"/></svg>"#;
const REPOSITORY_ICON: &str = r#"<svg viewBox="0 0 24 24" width="20" height="20" aria-hidden="true"><path fill="currentColor" d="M12 2a10 10 0 0 0-3.16 19.49c.5.09.68-.22.68-.48v-1.7c-2.78.6-3.37-1.34-3.37-1.34-.45-1.16-1.11-1.47-1.11-1.47-.9-.62.07-.6.07-.6 1 .07 1.53 1.03 1.53 1.03.9 1.52 2.34 1.08 2.91.83.09-.65.35-1.09.63-1.34-2.22-.25-4.55-1.11-4.55-4.94 0-1.09.39-1.98 1.03-2.68-.1-.25-.45-1.27.1-2.64 0 0 .84-.27 2.75 1.02a9.6 9.6 0 0 1 5 0c1.91-1.3 2.75-1.02 2.75-1.02.55 1.37.2 2.39.1 2.64.64.7 1.03 1.59 1.03 2.68 0 3.84-2.34 4.68-4.57 4.93.36.31.68.92.68 1.85v2.75c0 .27.18.58.69.48A10 10 0 0 0 12 2Z"/></svg>"#;

/// A chapter before or after the current one.
pub(crate) struct Neighbour<'a> {
	pub(crate) title: &'a str,
	pub(crate) output: String,
}

pub(crate) struct Page<'a> {
	pub(crate) site: &'a Site,
	pub(crate) summary: &'a Summary,
	/// The chapter's source, for the edit link; `None` for generated pages.
	pub(crate) source: Option<&'a str>,
	pub(crate) output: &'a str,
	/// The relative path from this page to the site root.
	pub(crate) root: String,
	pub(crate) title: String,
	pub(crate) description: Option<String>,
	pub(crate) headings: &'a [Heading],
	pub(crate) previous: Option<&'a Neighbour<'a>>,
	pub(crate) next: Option<&'a Neighbour<'a>>,
	pub(crate) body: HtmlNode,
}

/// The whole HTML document for one page.
pub(crate) fn page(page: Page<'_>) -> String {
	let Page {
		site,
		summary,
		source,
		output,
		root,
		title,
		description,
		headings,
		previous,
		next,
		body,
	} = page;
	// Beside a brand that leads out of the docs, the trail starts at "Docs";
	// otherwise at the site's own name, as the brand does.
	let home = if site.home.is_some() {
		"Docs"
	} else {
		site.title.as_str()
	};

	let breadcrumb = breadcrumb(summary, output, &root, home);
	// The docs home opens with its own hero, so it has no contents box.
	let contents_box = (output != "index.html")
		.then(|| contents_mobile(headings))
		.flatten();
	let actions = page_actions(
		site,
		source,
		(output != "index.html").then_some(root.as_str()),
	);
	// A long chapter's Markdown is one tap away from its top, not only its end.
	let tools = (output != "index.html")
		.then(|| page_tools(source, &root))
		.flatten();

	let page_head = (breadcrumb.is_some() || tools.is_some()).then(|| {
		html::div()
			.class("lk-page-head")
			.child_opt(breadcrumb)
			.child_opt(tools)
	});
	let pages = pager(&root, (summary, output), previous, next);

	let document = html::html()
		.attr("lang", "en")
		.attr("data-root", &root)
		.attr_opt("data-live-reload", site.live_reload.then_some(""))
		.child(head(site, output, &root, &title, description))
		.child(
			html::body()
				.child(
					html::a()
						.class("lk-skip")
						.attr("href", "#content")
						.text("Skip to content"),
				)
				.child(header(site, &root))
				.child(
					html::div()
						.class("lk-layout")
						.child(
							html::div()
								.id("lk-sidebar")
								.class("lk-sidebar")
								.child(
									html::nav()
										.attr("aria-label", "Chapters")
										.child(navigation(summary, output, &root))
										// On a narrow phone the header has no room for
										// the repository icon, so the drawer carries the
										// link.
										// It leaves the site, and says so, as the footer's do.
										.child_opt(site.repository.as_ref().map(|repository| {
											let name = if repository.contains("github.com") {
												"Source on GitHub"
											} else {
												"Source code"
											};

											html::a()
												.attr("href", repository)
												.attr("aria-label", format!("{name}, external"))
												.class("lk-sidebar-repository")
												.text(name)
												.child(
													html::span()
														.attr("aria-hidden", "true")
														.text("\u{a0}↗"),
												)
										}))
										// Where the header's switch is a bare "Aa", the
										// sidebar names it in full: the theme writes the
										// lettering it switches to, and site.js keeps the
										// name in step, as the header's.
										.child(
											html::button()
												.attr("type", "button")
												.attr("aria-label", "Switch to plain lettering")
												.attr("data-lk-lettering", "")
												.class("lk-sidebar-lettering"),
										),
								)
								// Scrolls the list to where the reader left it, or to
								// the current chapter, before the first paint; the
								// deferred site.js would move it a frame late.
								.child(
									html::script()
										.attr("src", format!("{root}{ASSETS}/sidebar.js")),
								),
						)
						// The contents come before the page in reading and tab
						// order, as they are drawn at its top right (the grid
						// places them); a keyboard reaches them without
						// passing every link in the chapter.
						.child_opt(contents(headings))
						// The page's column: the page, then the site's footer,
						// a landmark of its own. The sticky sidebar runs to the
						// end of both without sliding under the header, and the
						// open drawer makes the whole column inert.
						.child(
							html::div()
								.class("lk-column")
								.child(
									html::main()
										.id("content")
										// The skip link moves focus here in every browser.
										.attr("tabindex", "-1")
										.class("lk-main")
										.child_opt(page_head)
										.child_opt(contents_box)
										.child(html::article().class("lk-article").child(body))
										.child(
											html::footer()
												.class("lk-page-footer")
												.child_opt(actions)
												.child_opt(pages),
										),
								)
								.child(site_footer(site, &root)),
						),
				)
				.child(search_dialog()),
		);

	format!("<!DOCTYPE html>{}", document.to_html_string())
}

/// The document's `<head>`: title, description, and the Open Graph tags link
/// previews read, then the site's icon, fonts, styles, and scripts.
fn head(
	site: &Site,
	output: &str,
	root: &str,
	title: &str,
	description: Option<String>,
) -> HtmlElement {
	let at = |path: &str| format!("{root}{path}");
	let is_home = output == "index.html";
	// The home page is named by its heading where that heading names the
	// site, as "leptoskit documentation" does, so its tab or history entry
	// can be told apart from the project's own home page. Otherwise the
	// site's title names it.
	let names_site = title.to_lowercase().contains(&site.title.to_lowercase());
	let document_title = if title == site.title || (is_home && !names_site) {
		site.title.clone()
	} else if is_home {
		title.to_string()
	} else {
		format!("{title} · {}", site.title)
	};

	let description = description
		.or_else(|| site.description.clone())
		.unwrap_or_default();
	let address = site.url.as_ref().map(|url| {
		let page = if is_home {
			String::new()
		} else {
			output.to_owned()
		};

		format!("{url}{page}")
	});
	// An absolute address, such as one on object storage, is used as is; a
	// path in the book is joined onto the site's published address.
	let social_image = match site.social_image.as_ref() {
		Some(image) if image.contains("://") => Some(image.clone()),
		Some(image) => site.url.as_ref().map(|url| format!("{url}{image}")),
		None => None,
	};

	let mut head = html::head()
		.child(html::meta().attr("charset", "utf-8"))
		.child(
			html::meta()
				.attr("name", "viewport")
				.attr("content", "width=device-width, initial-scale=1"),
		)
		.child(html::title().text(document_title.clone()))
		// The header's buttons and the sidebar's toggles come with the page so
		// nothing moves when the script runs; without a script they would do
		// nothing, so they hide and every branch of the sidebar opens. On a
		// phone the drawer could not open either, so the chapters follow the
		// page instead. The rules are important because the stylesheets load
		// after them.
		.child(html::noscript().raw_html(RawHtml::trusted(
			"<style>.lk-search-button,.lk-theme,.lk-lettering,.lk-sidebar-lettering,.lk-nav-toggle,\
			 .lk-menu,.lk-nav-part svg{display:none!important}.lk-sidebar ul[hidden]{display:block!important}\
			 @media (max-width:54rem){.lk-layout{display:flex!important;flex-direction:column}\
			 .lk-sidebar{order:1;position:static!important;width:auto!important;transform:none!important;\
			 visibility:visible!important;box-shadow:none!important;border-top:1.5px dashed currentColor}}</style>",
		)))
		.child(
			html::meta()
				.attr("name", "description")
				.attr("content", description.clone()),
		)
		.child(
			html::meta()
				.attr("name", "color-scheme")
				.attr("content", "light dark"),
		)
		.child(open_graph("og:type", "website"))
		.child(open_graph("og:site_name", &site.title))
		.child(open_graph("og:title", document_title))
		.child(open_graph("og:description", description));

	if let Some(address) = address {
		head = head
			.child(html::link().attr("rel", "canonical").attr("href", &address))
			.child(open_graph("og:url", address));
	}

	if let Some(image) = social_image {
		head = head.child(open_graph("og:image", image)).child(
			html::meta()
				.attr("name", "twitter:card")
				.attr("content", "summary_large_image"),
		);
	}

	if let Some(icon) = &site.favicon {
		head = head.child(html::link().attr("rel", "icon").attr("href", at(icon)));
	}

	if site.external_fonts {
		head = head
			.child(
				html::link()
					.attr("rel", "preconnect")
					.attr("href", "https://fonts.googleapis.com"),
			)
			.child(
				html::link()
					.attr("rel", "preconnect")
					.attr("href", "https://fonts.gstatic.com")
					.attr("crossorigin", ""),
			)
			.child(html::link().attr("rel", "stylesheet").attr("href", FONTS));
	}

	head.child(html::script().attr("src", at(&format!("{ASSETS}/theme.js"))))
		.children(site.fonts.iter().map(|font| {
			html::link()
				.attr("rel", "preload")
				.attr("href", at(font))
				.attr("as", "font")
				.attr("type", "font/woff2")
				.attr("crossorigin", "")
		}))
		.child(
			html::link()
				.attr("rel", "stylesheet")
				.attr("href", at(&format!("{ASSETS}/site.css"))),
		)
		.children(site.stylesheets.iter().map(|sheet| {
			html::link()
				.attr("rel", "stylesheet")
				.attr("href", at(sheet))
		}))
		.child(
			html::script()
				.attr("src", at(&format!("{ASSETS}/site.js")))
				.bool_attr("defer", true),
		)
		.children(site.scripts.iter().map(|script| {
			html::script()
				.attr("src", at(script))
				.bool_attr("defer", true)
		}))
}

/// The bar across the top: the chapter menu, the site's brand, search, the
/// repository link, and the theme switch.
fn header(site: &Site, root: &str) -> HtmlElement {
	let at = |path: &str| format!("{root}{path}");

	let brand: HtmlNode = match &site.logo {
		Some((light, dark)) => HtmlNode::fragment([
			html::img()
				.attr("src", at(light))
				.attr("alt", &site.title)
				.class("lk-logo lk-logo-light")
				.into(),
			html::img()
				.attr("src", at(dark))
				.attr("alt", &site.title)
				.class("lk-logo lk-logo-dark")
				.into(),
		]),
		None => html::span().class("lk-brand-name").text(&site.title).into(),
	};

	let home = site.home.clone().unwrap_or_else(|| at("index.html"));

	let repository = site.repository.as_ref().map(|repository| {
		html::a()
			.attr("href", repository)
			// The same name as the drawer's link to the same place, which
			// says it leaves the site.
			.attr(
				"aria-label",
				if repository.contains("github.com") {
					"Source on GitHub, external"
				} else {
					"Source code, external"
				},
			)
			.class("lk-icon-button lk-repository")
			.raw_html(RawHtml::trusted(REPOSITORY_ICON))
	});

	html::header()
		.class("lk-header")
		.child(
			html::button()
				.attr("type", "button")
				.attr("aria-label", "Chapters")
				.attr("aria-controls", "lk-sidebar")
				.attr("aria-expanded", "false")
				.attr("data-lk-menu", "")
				.class("lk-icon-button lk-menu")
				.raw_html(RawHtml::trusted(MENU_ICON)),
		)
		.child(
			html::a()
				.attr("href", &home)
				// Where the brand leads out of the docs, it says so, and a
				// "Docs" link beside it leads back to their first page.
				.attr_opt(
					"aria-label",
					site.home.as_ref().map(|_| format!("{} home", site.title)),
				)
				.class("lk-brand")
				.child(brand),
		)
		.child_opt(site.home.as_ref().map(|_| {
			html::a()
				.attr("href", at("index.html"))
				.class("lk-docs-home")
				.text("Docs")
		}))
		.child(
			html::div()
				.class("lk-header-actions")
				.child(
					html::button()
						.attr("type", "button")
						.attr("data-lk-search-open", "")
						// The name is the visible word (hidden only visually on
						// a phone); the shortcut is in aria-keyshortcuts.
						.attr("aria-keyshortcuts", "Control+K Meta+K")
						.attr("aria-haspopup", "dialog")
						.class("lk-search-button")
						.child(
							html::span()
								.class("lk-search-icon")
								.raw_html(RawHtml::trusted(SEARCH_ICON)),
						)
						.child(html::span().class("lk-search-hint").text("Search"))
						// site.js shows "⌘K" on Apple devices. A bare "/" would be
						// a one-key shortcut no reader could turn off, and would
						// take Firefox's find-in-page key.
						.child(
							html::kbd()
								.attr("aria-hidden", "true")
								.attr("data-lk-search-key", "")
								.text("Ctrl K"),
						),
				)
				.child_opt(repository)
				// Long reading in a drawn face tires some eyes: this sets the
				// page's lettering in the system's plain face, and theme.js
				// keeps the choice from page to page. Like the theme switch,
				// it is named for what it does; site.js keeps the name in
				// step.
				.child(
					html::button()
						.attr("type", "button")
						.attr("aria-label", "Switch to plain lettering")
						.attr("title", "Switch to plain lettering")
						.attr("data-lk-lettering", "")
						.class("lk-icon-button lk-lettering")
						.child(html::span().attr("aria-hidden", "true").text("Aa"))
						// Beside "Aa" where the header has room, the theme
						// writes the lettering it switches to ("Plain", or the
						// site's own), so the choice is found without hovering.
						.child(
							html::span()
								.attr("aria-hidden", "true")
								.class("lk-lettering-word"),
						),
				)
				.child(
					html::button()
						.attr("type", "button")
						.attr("aria-label", "Switch between light and dark")
						.attr("data-lk-theme", "")
						.class("lk-icon-button lk-theme")
						.raw_html(RawHtml::trusted(THEME_ICON)),
				),
		)
}

/// The page's own footer: "Edit this page" and, on a phone, where the top
/// of the page has no room for them, Copy and View Markdown.
fn page_actions(site: &Site, source: Option<&str>, markdown: Option<&str>) -> Option<HtmlElement> {
	let edit = site
		.edit_url
		.as_ref()
		.zip(source)
		.map(|(template, source)| {
			// It leaves the site for the source host, and says so, as the
			// footer's links do.
			html::a()
				.attr("href", template.replace("{path}", source))
				.attr("aria-label", "Edit this page, external")
				.class("lk-edit")
				.text("Edit this page")
				.child(html::span().attr("aria-hidden", "true").text("\u{a0}↗"))
		});

	let tools = markdown
		.and_then(|root| page_tools(source, root))
		.map(|tools| tools.class("lk-page-tools-foot"));
	(edit.is_some() || tools.is_some()).then(|| {
		html::div()
			.class("lk-page-actions")
			.child_opt(edit)
			.child_opt(tools)
	})
}

/// The foot of every page: the site's name and where else to go, so a page
/// ends on the site rather than on its last paragraph.
fn site_footer(site: &Site, root: &str) -> HtmlElement {
	let at = |path: &str| format!("{root}{path}");
	let link = |href: String, text: &str| html::li().child(html::a().attr("href", href).text(text));
	// A link that leaves the site says so, as the landing page's do: an
	// arrow for the eye, held to its last word, and ", external" in its name.
	let external = |href: String, text: &str| {
		html::li().child(
			html::a()
				.attr("href", href)
				.attr("aria-label", format!("{text}, external"))
				.text(text)
				.child(html::span().attr("aria-hidden", "true").text("\u{a0}↗")),
		)
	};
	let github = site
		.repository
		.as_ref()
		.filter(|repository| repository.contains("github.com"))
		.map(|repository| repository.trim_end_matches('/').to_owned());

	html::footer()
		.class("lk-site-footer")
		.child(
			html::a()
				.attr(
					"href",
					site.home.clone().unwrap_or_else(|| at("index.html")),
				)
				.class("lk-site-footer-name")
				.text(&site.title)
				// The version beside the name, as a lockup: "leptoskit 0.4".
				.child_opt(site.version.as_ref().map(|version| {
					html::span()
						.class("lk-site-footer-version")
						.text(format!(" {version}"))
				})),
		)
		.child(
			html::nav().attr("aria-label", "Site").child(
				html::ul()
					// The name leads to the docs' home unless it leads out of them.
					.child_opt(
						site.home
							.as_ref()
							.map(|_| link(at("index.html"), "Docs home")),
					)
					.children(
						site.footer_links
							.iter()
							.map(|(label, href)| link(href.clone(), label)),
					)
					.child_opt(
						site.repository
							.as_ref()
							.map(|repository| external(repository.clone(), "Source code")),
					)
					.child_opt(
						github
							.as_ref()
							.map(|github| external(format!("{github}/releases"), "Releases")),
					)
					.child_opt(
						github
							.as_ref()
							.map(|github| external(format!("{github}/issues"), "Report an issue")),
					)
					// A file name is code, as under the landing page: "llms.txt"
					// in a sans face can read "Ilms.txt".
					.child(
						html::li().child(
							html::a()
								.attr("href", at("llms.txt"))
								.class("lk-site-footer-file")
								.text("llms.txt"),
						),
					),
			),
		)
}

/// The page's Markdown, above the article. The copy button is part of the
/// page, holding its place unseen until the script finds a clipboard, so
/// showing it moves nothing.
fn page_tools(source: Option<&str>, root: &str) -> Option<HtmlElement> {
	source.map(|source| {
		let url = format!("{root}{source}");
		html::div()
			.class("lk-page-tools")
			.child(
				html::button()
					.attr("type", "button")
					.class("lk-edit lk-copy-md")
					.attr("data-lk-copy-md", &url)
					.bool_attr("hidden", true)
					.text("Copy Markdown"),
			)
			.child(
				html::a()
					.attr("href", &url)
					.attr("data-lk-md", url)
					.class("lk-edit lk-md-link")
					.text("View Markdown"),
			)
	})
}

/// Breadcrumb trail for pages inside a part or nested chapter.
fn breadcrumb(summary: &Summary, current: &str, root: &str, home: &str) -> Option<HtmlElement> {
	if current == "index.html" || current == "404.html" {
		return None;
	}

	// The part the page sits in.
	let mut part: Option<&str> = None;
	let mut trail: Vec<(&str, Option<String>)> = Vec::new();

	for item in &summary.items {
		match item {
			SummaryItem::Part(title) => part = Some(title.as_str()),
			SummaryItem::Separator => part = None,
			SummaryItem::Chapter(chapter) => {
				if find_trail(chapter, current, &mut trail) {
					break;
				}
			}
		}
	}

	// Only show a breadcrumb when a chapter sits under a part or parent chapter.
	if trail.is_empty() || (part.is_none() && trail.len() <= 1) {
		return None;
	}

	// The trail starts at the docs' first page, so a phone, whose header
	// has no room for that link, still has a way back to it.
	let mut items = vec![
		html::li().child(
			html::a()
				.attr("href", format!("{root}index.html"))
				.class("lk-crumb-home")
				.text(home),
		),
	];
	// A part's crumb names the part without linking: its first page is not
	// an overview of it, so a link would lead somewhere unexpected.
	if let Some(part_title) = part {
		items.push(html::li().child(html::span().class("lk-crumb-part").text(part_title)));
	}

	// Omit the leaf itself when it matches the page `<h1>` right below it, or
	// include ancestors as clickable links and the current chapter as current.
	let last = trail.len().saturating_sub(1);

	for (index, (title, href)) in trail.into_iter().enumerate() {
		if index == last {
			items.push(
				html::li().child(
					html::span()
						.attr("aria-current", "page")
						.class("lk-crumb-current")
						.text(apostrophes(title)),
				),
			);
		} else if let Some(output) = href {
			items.push(
				html::li().child(
					html::a()
						.attr("href", format!("{root}{output}"))
						.text(apostrophes(title)),
				),
			);
		} else {
			items.push(html::li().child(html::span().text(apostrophes(title))));
		}
	}

	Some(
		html::nav()
			.attr("aria-label", "Breadcrumb")
			.class("lk-breadcrumb")
			.child(html::ol().children(items)),
	)
}

fn find_trail<'a>(
	chapter: &'a Chapter,
	current: &str,
	trail: &mut Vec<(&'a str, Option<String>)>,
) -> bool {
	let output = chapter.path.as_deref().map(output_path);
	let matched = output.as_deref() == Some(current);
	trail.push((chapter.title.as_str(), output));

	if matched {
		return true;
	}

	for child in &chapter.children {
		if find_trail(child, current, trail) {
			return true;
		}
	}

	trail.pop();
	false
}

/// The part of the summary a page sits in, such as "Building UI".
fn part_of<'s>(summary: &'s Summary, output: &str) -> Option<&'s str> {
	let mut part = None;
	let mut trail = Vec::new();

	for item in &summary.items {
		match item {
			SummaryItem::Part(title) => part = Some(title.as_str()),
			SummaryItem::Separator => part = None,
			SummaryItem::Chapter(chapter) => {
				if find_trail(chapter, output, &mut trail) {
					return part;
				}
			}
		}
	}

	None
}

/// Links to the previous and next chapters, when there are any. A link
/// into another part of the docs names that part beside its direction
/// ("Next · Building UI"), so moving on doesn't land in a new part
/// unannounced.
fn pager(
	root: &str,
	(summary, current): (&Summary, &str),
	previous: Option<&Neighbour<'_>>,
	next: Option<&Neighbour<'_>>,
) -> Option<HtmlElement> {
	(previous.is_some() || next.is_some()).then(|| {
		let here = part_of(summary, current);
		let link = |neighbour: &Neighbour<'_>, class: &'static str, direction: &'static str| {
			let label = match part_of(summary, &neighbour.output) {
				Some(part) if Some(part) != here => format!("{direction} \u{b7} {part}"),
				_ => direction.to_owned(),
			};

			html::a()
				.attr("href", format!("{root}{}", neighbour.output))
				.class(class)
				.child(html::span().class("lk-pager-label").text(label))
				.child(
					html::span()
						.class("lk-pager-title")
						.text(apostrophes(neighbour.title)),
				)
		};
		html::nav()
			.attr("aria-label", "Pages")
			.class("lk-pager")
			.child_opt(previous.map(|neighbour| link(neighbour, "lk-pager-previous", "Previous")))
			.child_opt(next.map(|neighbour| link(neighbour, "lk-pager-next", "Next")))
	})
}

/// The search dialog `site.js` opens, empty until it loads the index.
fn search_dialog() -> HtmlElement {
	HtmlElement::new("dialog")
		.attr("data-lk-search", "")
		.attr("aria-label", "Search")
		.class("lk-search")
		.child(
			html::div()
				.class("lk-search-field")
				.child(
					html::span()
						.class("lk-search-icon")
						.raw_html(RawHtml::trusted(SEARCH_ICON)),
				)
				.child(
					html::input()
						.attr("type", "search")
						.attr("role", "combobox")
						.attr("aria-autocomplete", "list")
						.attr("aria-controls", "lk-search-results")
						.attr("aria-expanded", "false")
						.attr("placeholder", "Search the docs")
						.attr("aria-label", "Search the docs")
						.attr("autocomplete", "off")
						.attr("spellcheck", "false"),
				)
				// A key hint on a keyboard, a word on a touch screen; either
				// way a button a pointer, a finger or a screen reader can use.
				// Its name starts with the word shown on a touch screen and
				// holds the key a keyboard shows, so a voice user can say
				// what they see, and the key is named as its shortcut.
				.child(
					html::button()
						.attr("type", "button")
						.attr("aria-label", "Close search (esc)")
						.attr("aria-keyshortcuts", "Escape")
						.attr("data-lk-search-close", "")
						.class("lk-search-close")
						.child(html::kbd().attr("aria-hidden", "true").text("esc"))
						.child(
							html::span()
								.attr("aria-hidden", "true")
								.class("lk-search-close-word")
								.text("Close"),
						),
				),
		)
		.child(
			html::ol()
				.id("lk-search-results")
				.class("lk-search-results")
				// The field drives the list (arrow keys, `aria-activedescendant`),
				// so the list is no Tab stop of its own, which a browser would
				// otherwise make of a list that scrolls.
				.attr("tabindex", "-1")
				.attr("role", "listbox")
				.attr("aria-label", "Results"),
		)
		.child(
			html::p()
				.class("lk-visually-hidden")
				.attr("data-lk-search-status", "")
				.attr("role", "status")
				.attr("aria-live", "polite"),
		)
		// The keys the list answers to, for a keyboard; a screen reader
		// hears the list as a combobox's, so the line is hidden from it.
		.child(
			html::p()
				.class("lk-search-keys")
				.attr("aria-hidden", "true")
				.child(
					html::span()
						.child(html::kbd().text("Up"))
						.text(" ")
						.child(html::kbd().text("Down"))
						.text(" to choose"),
				)
				.child(
					html::span()
						.child(html::kbd().text("Enter"))
						.text(" to open"),
				)
				.child(
					html::span()
						.child(html::kbd().text("esc"))
						.text(" to close"),
				),
		)
}

/// The page GitHub Pages and most static hosts serve for a missing address.
/// It can be served at any depth, so it links from the site's absolute root.
pub(crate) fn not_found(site: &Site, summary: &Summary, root: String) -> String {
	let home = format!("{root}index.html");
	page(Page {
		site,
		summary,
		source: None,
		output: "404.html",
		root,
		title: "Page not found".to_owned(),
		description: None,
		headings: &[],
		previous: None,
		next: None,
		body: HtmlNode::fragment([
			html::h1().text("Page not found").into(),
			html::p()
				.text(
					"Nothing lives at this address. It may have moved when the docs were \
					 reorganized.",
				)
				.into(),
			// The script shows a search for the words of the address, which
			// often finds the page where it moved to.
			html::p()
				.class("lk-hero-actions")
				.child(
					html::button()
						.attr("type", "button")
						.class("lk-button lk-button-primary")
						.attr("data-lk-search-missing", "")
						.bool_attr("hidden", true)
						.text("Search the docs for it")
						.child(html::span().attr("aria-hidden", "true").text("\u{a0}→")),
				)
				.child(
					html::a()
						.class("lk-button")
						.attr("href", home)
						.text("Back to the start")
						.child(html::span().attr("aria-hidden", "true").text("\u{a0}→")),
				)
				.into(),
		]),
	})
}

/// The chapter list, with the current page marked.
///
/// Each part is a disclosure: its label is a button, and its list is open
/// where the current page is and closed elsewhere as the page arrives, so the
/// sidebar shows the reader's part and the names of the others, and never
/// jumps when the script runs. Without a script every part is open.
fn navigation(summary: &Summary, current: &str, root: &str) -> HtmlNode {
	let mut groups = Vec::new();
	let mut chapters = Vec::new();
	// Whether the chapters gathered since the last part hold the current page.
	let mut here = false;
	// The id and title of the part the next list sits under.
	let mut part: Option<(String, String)> = None;
	let mut parts = 0;

	let flush = |chapters: &mut Vec<HtmlElement>,
	             here: &mut bool,
	             groups: &mut Vec<HtmlNode>,
	             part: &mut Option<(String, String)>| {
		let open = std::mem::take(here);
		let list = (!chapters.is_empty()).then(|| {
			html::ul()
				.class("lk-nav-list")
				.children(std::mem::take(chapters))
		});

		match (part.take(), list) {
			(Some((id, title)), Some(list)) => {
				let list_id = format!("{id}-list");
				groups.push(
					html::p()
						.id(id.clone())
						.class("lk-nav-part")
						// Upgraded to a disclosure `<button>` by `sidebar.js`
						// before first paint; without JavaScript every part's
						// list is open and this stays a plain heading with zero
						// dead button Tab stops.
						.bool_attr("data-open", open)
						.attr("data-lk-part", list_id.clone())
						.text(title)
						.into(),
				);
				groups.push(
					list.id(list_id)
						.attr("aria-labelledby", id)
						.bool_attr("hidden", !open)
						.into(),
				);
			}
			(Some((id, title)), None) => {
				groups.push(html::p().id(id).class("lk-nav-part").text(title).into());
			}
			(None, Some(list)) => groups.push(list.into()),
			(None, None) => {}
		}
	};

	for item in &summary.items {
		match item {
			SummaryItem::Chapter(chapter) => {
				here |= holds(chapter, current);
				chapters.push(nav_chapter(chapter, current, root));
			}
			SummaryItem::Part(title) => {
				flush(&mut chapters, &mut here, &mut groups, &mut part);
				parts += 1;
				part = Some((format!("lk-part-{parts}"), title.clone()));
			}
			SummaryItem::Separator => {
				flush(&mut chapters, &mut here, &mut groups, &mut part);
				groups.push(html::hr().class("lk-nav-separator").into());
			}
		}
	}

	flush(&mut chapters, &mut here, &mut groups, &mut part);

	HtmlNode::Fragment(groups)
}

/// The chevron on a disclosure in the sidebar, which turns as it opens.
const CHEVRON: &str = "<svg viewBox=\"0 0 16 16\" width=\"12\" height=\"12\" \
                       aria-hidden=\"true\"><path d=\"M5.5 3.5 10.5 8l-5 4.5\" fill=\"none\" \
                       stroke=\"currentColor\" stroke-width=\"1.8\" stroke-linecap=\"round\" \
                       stroke-linejoin=\"round\"/></svg>";

fn nav_chapter(chapter: &Chapter, current: &str, root: &str) -> HtmlElement {
	let link = match &chapter.path {
		Some(source) => {
			let output = output_path(source);
			let here = output == current;
			let title = apostrophes(&chapter.title);
			let link = html::a()
				.attr("href", format!("{root}{output}"))
				.attr_opt("aria-current", here.then_some("page"));
			// The current chapter's words sit in a span its marker is drawn
			// under, so the marker is as wide as the words, not the row.
			if here {
				link.child(label(&title, "lk-nav-label"))
			} else {
				link.child(label(&title, "lk-label"))
			}
		}
		None => html::span()
			.class("lk-nav-draft")
			.text(apostrophes(&chapter.title)),
	};

	if chapter.children.is_empty() {
		return html::li().child(link);
	}

	// A branch opens on the current chapter's path and is closed elsewhere,
	// as the page arrives, so the sidebar never jumps when the script runs.
	let open = holds(chapter, current);
	// The list's id, from the chapter's page (unique in the book), names
	// what its toggle opens.
	let list = format!(
		"lk-nav-{}",
		chapter
			.path
			.as_ref()
			.map_or_else(|| chapter.title.clone(), |source| output_path(source))
			.trim_end_matches(".html")
			.chars()
			.map(|c| if c.is_ascii_alphanumeric() {
				c.to_ascii_lowercase()
			} else {
				'-'
			})
			.collect::<String>()
	);
	let children = html::ul().id(&list).bool_attr("hidden", !open).children(
		chapter
			.children
			.iter()
			.map(|child| nav_chapter(child, current, root)),
	);
	let toggle = html::button()
		.attr("type", "button")
		.class("lk-nav-toggle")
		.attr("aria-controls", &list)
		.attr("aria-expanded", open.to_string())
		.attr("aria-label", format!("Toggle {}", chapter.title))
		.raw_html(RawHtml::trusted(CHEVRON));

	html::li()
		.child(html::div().class("lk-nav-row").child(link).child(toggle))
		.child(children)
}

/// Whether `chapter` is the page at `current` or holds it among its
/// descendants.
fn holds(chapter: &Chapter, current: &str) -> bool {
	chapter
		.path
		.as_ref()
		.is_some_and(|source| output_path(source) == current)
		|| chapter.children.iter().any(|child| holds(child, current))
}

/// The page's second- and third-level headings as list items, when there are
/// enough to be worth listing.
fn contents_items(headings: &[Heading]) -> Option<Vec<HtmlElement>> {
	let entries = headings
		.iter()
		.filter(|heading| matches!(heading.depth, 2 | 3))
		.collect::<Vec<_>>();

	(entries.len() >= 2).then(|| {
		entries
			.into_iter()
			.map(|heading| {
				html::li().class(format!("lk-toc-{}", heading.depth)).child(
					html::a()
						.attr("href", format!("#{}", heading.id))
						// An attribute keeps its `#` with its bracket: a line
						// break between them reads as a stray "#".
						.child(label(
							&apostrophes(&heading.text).replace("#[", "#\u{2060}["),
							"lk-label",
						)),
				)
			})
			.collect()
	})
}

/// "On this page" beside the article on a wide screen.
fn contents(headings: &[Heading]) -> Option<HtmlElement> {
	contents_items(headings).map(|items| {
		html::div().class("lk-toc").child(
			html::nav()
				.attr("aria-label", "On this page")
				.child(html::p().class("lk-toc-title").text("On this page"))
				.child(html::ul().children(items)),
		)
	})
}

/// "On this page" as a box that opens above the article and stays under the
/// header as the page scrolls, for screens too narrow for the column beside
/// it. Its summary names the section being read once the script runs.
fn contents_mobile(headings: &[Heading]) -> Option<HtmlElement> {
	contents_items(headings).map(|items| {
		html::details()
			.class("lk-toc-mobile")
			.child(
				html::summary()
					.child(
						html::span()
							.class("lk-toc-mobile-title")
							.text("On this page"),
					)
					.child(
						html::span()
							.class("lk-toc-mobile-current")
							.attr("data-lk-toc-current", ""),
					),
			)
			.child(
				html::nav()
					.attr("aria-label", "On this page")
					.child(html::ul().children(items)),
			)
	})
}

/// An Open Graph `<meta property="…">`.
fn open_graph(property: &'static str, content: impl Into<String>) -> HtmlElement {
	html::meta()
		.attr("content", content)
		.attr("property", property)
}

/// A label for a narrow column (the sidebar, the contents): a hyphenated
/// word ("signed-in", "over-the-air") is kept whole, so a line never ends
/// on its hyphen. The label is one span (`class`, such as the current
/// chapter's `lk-nav-label`).
fn label(text: &str, class: &'static str) -> HtmlElement {
	let mut nodes = Vec::new();
	let mut plain = String::new();

	for (index, word) in text.split(' ').enumerate() {
		if index > 0 {
			plain.push(' ');
		}

		let compound = word
			.char_indices()
			.any(|(at, c)| c == '-' && at > 0 && at + 1 < word.len());

		if compound {
			if !plain.is_empty() {
				nodes.push(HtmlNode::text(std::mem::take(&mut plain)));
			}

			nodes.push(html::span().class("lk-whole").text(word).into());
		} else {
			plain.push_str(word);
		}
	}

	if !plain.is_empty() {
		nodes.push(HtmlNode::text(plain));
	}

	// One span around the whole label: a touch screen sets these links as
	// flex boxes, where loose text beside a span would become items of
	// their own and lose the spaces between them.
	html::span().class(class).children(nodes)
}

/// A title or heading as the page shows it: an apostrophe between letters
/// ("What's", "runtime's") is the typographer's `’`, as in the prose. Other
/// quotes are left alone, since a heading's text may come from code.
fn apostrophes(text: &str) -> String {
	let characters = text.chars().collect::<Vec<_>>();
	characters
		.iter()
		.enumerate()
		.map(|(at, &character)| {
			let between = at > 0
				&& characters[at - 1].is_alphanumeric()
				&& characters
					.get(at + 1)
					.is_some_and(|next| next.is_alphabetic());
			if character == '\'' && between {
				'\u{2019}'
			} else {
				character
			}
		})
		.collect()
}
