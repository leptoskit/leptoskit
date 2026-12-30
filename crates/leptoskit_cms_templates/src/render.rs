//! Pure LeptosKit builder renderers for all 5 official CMS templates:
//! `blog`, `docs`, `changelog`, `landing`, and `portfolio`.
//!
//! Zero editor Wasm is linked into public pages; every Tailwind class resolves
//! cleanly through `leptoskit_native::StyleContext` and passes `leptoskit_lint`.

use leptoskit_cms::RichTextView;
use leptoskit_cms::is_safe_url;
use leptoskit_native::Element;
use leptoskit_native::components::Heading;
use leptoskit_native::components::Image;
use leptoskit_native::components::Link;
use leptoskit_native::components::Text;
use leptoskit_native::components::View;

use crate::catalog::BlogPost;
use crate::catalog::ChangelogEntry;
use crate::catalog::DocPage;
use crate::catalog::LandingSection;
use crate::catalog::PortfolioProject;
use crate::catalog::SiteThemeTokens;

/// Renders the `blog` template index page listing published articles.
#[must_use]
pub fn render_blog_index(theme: &SiteThemeTokens, base_path: &str, posts: &[BlogPost]) -> Element {
	let prefix = base_path.trim_end_matches('/');
	let mut list = View().class("gap-6");
	for post in posts {
		let href = format!("{prefix}/{}", post.slug);
		let meta = format!(
			"{} · {} · {} min read",
			post.author,
			post.published_iso,
			post.reading_time_minutes()
		);
		let mut card = View()
			.class("gap-2 rounded-xl border border-slate-200 bg-white p-6")
			.child(Link(post.title.clone(), href).class("text-xl font-semibold text-slate-900"))
			.child(Text(meta).class("text-xs text-slate-500"))
			.child(Text(post.excerpt.clone()).class("text-base text-slate-700"));

		if !post.tags.is_empty() {
			let mut tag_row = View().class("flex-row flex-wrap gap-2 pt-1");
			for tag in &post.tags {
				tag_row = tag_row.child(
					View()
						.class("rounded-full bg-slate-100 px-2 py-1")
						.child(Text(format!("#{tag}")).class("text-xs text-slate-600")),
				);
			}
			card = card.child(tag_row);
		}
		list = list.child(card);
	}

	page_shell(
		&theme.site_name,
		"Stories, engineering notes, and releases",
		list,
	)
}

/// Renders one `blog` template article page with accessible cover image and Canvist body.
#[must_use]
pub fn render_blog_post(theme: &SiteThemeTokens, post: &BlogPost) -> Element {
	let mut article = View().class("gap-6 rounded-xl border border-slate-200 bg-white p-8");
	article = article
		.child(Heading(1, post.title.clone()).class("text-3xl font-bold text-slate-900"))
		.child(
			Text(format!(
				"By {} · {} · {} min read",
				post.author,
				post.published_iso,
				post.reading_time_minutes()
			))
			.class("text-sm text-slate-500"),
		);

	if let Some(cover) = &post.cover
		&& is_safe_url(&cover.url)
	{
		let img = if cover.alt.is_empty() {
			Image(cover.url.clone())
				.class("w-full rounded-xl")
				.aria_hidden(true)
		} else {
			Image(cover.url.clone())
				.class("w-full rounded-xl")
				.accessibility_label(cover.alt.clone())
		};
		article = article.child(img);
	}

	article = article.child(RichTextView(&post.body));
	page_shell(&theme.site_name, &post.title, article)
}

/// Renders the `docs` template with sidebar navigation and active documentation page.
#[must_use]
pub fn render_docs_page(
	theme: &SiteThemeTokens,
	base_path: &str,
	nav: &[DocPage],
	active: &DocPage,
) -> Element {
	let prefix = base_path.trim_end_matches('/');
	let mut sidebar = View().class("w-64 gap-2 rounded-xl border border-slate-200 bg-white p-4");
	sidebar = sidebar.child(Heading(2, "Documentation").class("text-sm font-semibold"));
	for item in nav {
		let cls = if item.slug == active.slug {
			"rounded-lg bg-blue-50 px-3 py-1 text-sm font-semibold text-blue-700"
		} else {
			"rounded-lg px-3 py-1 text-sm text-slate-700"
		};
		sidebar =
			sidebar.child(Link(item.title.clone(), format!("{prefix}/{}", item.slug)).class(cls));
	}

	let content = View()
		.class("flex-1 gap-4 rounded-xl border border-slate-200 bg-white p-8")
		.child(Text(active.section.clone()).class("text-xs font-semibold text-blue-600"))
		.child(Heading(1, active.title.clone()).class("text-3xl font-bold text-slate-900"))
		.child(Text(active.summary.clone()).class("text-base text-slate-600"))
		.child(RichTextView(&active.body));

	page_shell(
		&theme.site_name,
		&active.section,
		View().class("flex-row gap-6").child(sidebar).child(content),
	)
}

/// Renders the `changelog` template chronological release stream.
#[must_use]
pub fn render_changelog_feed(theme: &SiteThemeTokens, entries: &[ChangelogEntry]) -> Element {
	let mut stream = View().class("gap-6");
	for entry in entries {
		let mut card = View()
			.class("gap-3 rounded-xl border border-slate-200 bg-white p-6")
			.child(
				View()
					.class("flex-row items-center justify-between gap-2")
					.child(
						Heading(2, format!("{} — {}", entry.version, entry.headline))
							.class("text-xl font-semibold text-slate-900"),
					)
					.child(Text(entry.released_iso.clone()).class("text-xs text-slate-500")),
			);
		for bullet in &entry.highlights {
			card = card.child(Text(format!("• {bullet}")).class("text-sm text-slate-700"));
		}
		card = card.child(RichTextView(&entry.body));
		stream = stream.child(card);
	}

	page_shell(&theme.site_name, "Product changelog & releases", stream)
}

/// Renders the `landing` template composed of structured `cms::Zone` sections.
#[must_use]
pub fn render_landing_page(theme: &SiteThemeTokens, sections: &[LandingSection]) -> Element {
	let mut body = View().class("gap-8");
	for section in sections {
		let mut block = View()
			.class("gap-3 rounded-xl border border-slate-200 bg-white p-8")
			.child(Heading(2, section.heading.clone()).class("text-2xl font-bold text-slate-900"))
			.child(Text(section.subheading.clone()).class("text-base text-slate-600"));
		if let (Some(label), Some(href)) = (&section.cta_label, &section.cta_href)
			&& is_safe_url(href)
		{
			block = block.child(
				Link(label.clone(), href.clone())
					.class("rounded-lg bg-blue-600 px-4 py-2 text-sm font-medium text-white"),
			);
		}
		body = body.child(block);
	}

	page_shell(&theme.site_name, "Dynamic marketing landing page", body)
}

/// Renders the `portfolio` template showcase grid.
#[must_use]
pub fn render_portfolio_grid(theme: &SiteThemeTokens, projects: &[PortfolioProject]) -> Element {
	let mut grid = View().class("gap-6");
	for project in projects {
		let mut card = View().class("gap-3 rounded-xl border border-slate-200 bg-white p-6");
		if let Some(cover) = &project.cover
			&& is_safe_url(&cover.url)
		{
			let img = if cover.alt.is_empty() {
				Image(cover.url.clone())
					.class("w-full rounded-lg")
					.aria_hidden(true)
			} else {
				Image(cover.url.clone())
					.class("w-full rounded-lg")
					.accessibility_label(cover.alt.clone())
			};
			card = card.child(img);
		}
		card = card
			.child(Heading(2, project.title.clone()).class("text-xl font-semibold text-slate-900"))
			.child(
				Text(format!("{} · {}", project.client, project.year))
					.class("text-xs text-slate-500"),
			)
			.child(Text(project.summary.clone()).class("text-sm text-slate-700"));
		grid = grid.child(card);
	}

	page_shell(&theme.site_name, "Selected work & case studies", grid)
}

fn page_shell(site_name: &str, subtitle: &str, content: Element) -> Element {
	View()
		.class("min-h-screen bg-slate-50 p-8 text-slate-900")
		.child(
			View()
				.class("mx-auto max-w-4xl gap-8")
				.child(
					View()
						.class("gap-1 border-b border-slate-200 pb-4")
						.child(Heading(1, site_name.to_owned()).class("text-2xl font-bold"))
						.child(Text(subtitle.to_owned()).class("text-sm text-slate-500")),
				)
				.child(content),
		)
}
