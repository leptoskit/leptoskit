//! Email components matching React Email's component suite, written as
//! leptoskit builder functions.
//!
//! Every component returns an [`Element`] (or [`Node`] for [`RawHtml`]), so
//! `.class(...)`, `.style(...)`, `.attr(...)`, `.child(...)`, and
//! `.children(...)` work uniformly everywhere.

use crate::escape::escape_css_string;
use crate::escape::sanitize_img_src;
use crate::escape::sanitize_url;
use crate::markdown::markdown_to_nodes;
use crate::node::Element;
use crate::node::ElementKind;
use crate::node::IntoNode;
use crate::node::Node;
use crate::wrap::previewed;

/// Heading tag level for [`Heading`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HeadingLevel {
	#[default]
	H1,
	H2,
	H3,
	H4,
	H5,
	H6,
}

impl HeadingLevel {
	const fn tag(self) -> &'static str {
		match self {
			Self::H1 => "h1",
			Self::H2 => "h2",
			Self::H3 => "h3",
			Self::H4 => "h4",
			Self::H5 => "h5",
			Self::H6 => "h6",
		}
	}
}

/// Web font format for [`Font`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontFormat {
	Woff,
	Woff2,
	TrueType,
	OpenType,
	EmbeddedOpenType,
	Svg,
}

impl FontFormat {
	const fn as_str(self) -> &'static str {
		match self {
			Self::Woff => "woff",
			Self::Woff2 => "woff2",
			Self::TrueType => "truetype",
			Self::OpenType => "opentype",
			Self::EmbeddedOpenType => "embedded-opentype",
			Self::Svg => "svg",
		}
	}
}

/// Web font source URL and format for [`Font`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebFont {
	pub url: String,
	pub format: FontFormat,
}

impl WebFont {
	/// Declares a remote web font file.
	#[must_use]
	pub fn new(url: impl Into<String>, format: FontFormat) -> Self {
		Self {
			url: url.into(),
			format,
		}
	}
}

impl Element {
	/// Changes a [`Heading`]'s HTML tag (`h1` through `h6`).
	#[must_use]
	pub fn level(mut self, level: HeadingLevel) -> Self {
		level.tag().clone_into(&mut self.tag);
		self
	}

	/// Sets the `<title>` inside [`Head`].
	#[must_use]
	pub fn title(self, title: impl Into<String>) -> Self {
		self.child(Element::new("title").child(title.into()))
	}

	/// Adds `target` to a [`Button`] or [`Link`].
	#[must_use]
	pub fn target(self, target: impl Into<String>) -> Self {
		self.attr("target", target)
	}
}

/// Root `<html>` document wrapper with XHTML and Outlook VML/Office
/// namespaces, `lang="en"`, and `dir="ltr"` defaults.
#[allow(non_snake_case)]
#[must_use]
pub fn Html() -> Element {
	Element::new("html")
		.attr("dir", "ltr")
		.attr("lang", "en")
		.attr("xmlns", "http://www.w3.org/1999/xhtml")
		.attr("xmlns:v", "urn:schemas-microsoft-com:vml")
		.attr("xmlns:o", "urn:schemas-microsoft-com:office:office")
}

/// Document `<head>` with email meta tags (`Content-Type`, responsive
/// `viewport`, `x-apple-disable-message-reformatting`, `color-scheme`,
/// `format-detection`), Outlook 96 DPI scaling XML, base resets, and automatic
/// injection of responsive and `dark:` rules compiled from Tailwind classes.
#[allow(non_snake_case)]
#[must_use]
pub fn Head() -> Element {
	Element::new("head").kind(ElementKind::Head)
}

/// Declares an email-safe `@font-face` rule inside [`Head`], including
/// `mso-font-alt` so desktop Outlook falls back cleanly instead of Times New
/// Roman.
#[allow(non_snake_case)]
#[must_use]
pub fn Font(
	font_family: impl AsRef<str>,
	fallback: impl AsRef<str>,
	web_font: Option<WebFont>,
	weight: u16,
	style: &str,
) -> Element {
	let family = escape_css_string(font_family.as_ref());
	let fallback_raw = fallback.as_ref();
	let first_fallback = fallback_raw
		.split(',')
		.next()
		.unwrap_or("sans-serif")
		.trim();
	let first_fallback_escaped = escape_css_string(first_fallback);

	let src = match web_font {
		Some(wf) => {
			let safe_url = sanitize_url(&wf.url);
			format!(
				"src: url('{}') format('{}');",
				escape_css_string(safe_url),
				wf.format.as_str()
			)
		}
		None => String::new(),
	};

	let css = format!(
		"@font-face{{font-family:'{family}';font-style:{style};font-weight:{weight};mso-font-alt:'\
		 {first_fallback_escaped}';{src}}}*{{font-family:'{family}',{fallback_raw};}}"
	);
	Style(css)
}

/// A `<style>` tag for custom CSS rules inside [`Head`].
#[allow(non_snake_case)]
#[must_use]
pub fn Style(css: impl Into<String>) -> Element {
	Element::new("style")
		.kind(ElementKind::Style)
		.attr("type", "text/css")
		.child(css.into())
}

/// Hidden inbox preview (preheader) text shown next to the subject line in
/// Gmail, Apple Mail, Outlook, and mobile clients, without appearing in the
/// email body or plain-text fallback.
///
/// Padded with spam-filter-safe invisible characters (matching React Email) so
/// clients do not pull subsequent header text into the snippet. Text longer
/// than the 200 characters a client shows ends on a whole sentence or word.
#[allow(non_snake_case)]
#[must_use]
pub fn Preview(text: impl AsRef<str>) -> Element {
	const PREVIEW_MAX_CHARS: usize = 200;
	const PAD: &str = "\u{00A0}\u{200C}\u{200B}\u{200D}\u{FEFF}";

	let clipped = previewed(text.as_ref());
	let char_count = clipped.chars().count();
	let padding = if char_count < PREVIEW_MAX_CHARS {
		PAD.repeat(PREVIEW_MAX_CHARS - char_count)
	} else {
		String::new()
	};

	let mut el = Element::new("div")
		.kind(ElementKind::Preview)
		.attr("data-skip-in-text", "true")
		.style("display", "none")
		.style("overflow", "hidden")
		.style("line-height", "1px")
		.style("opacity", "0")
		.style("max-height", "0")
		.style("max-width", "0")
		.style("mso-hide", "all")
		.child(clipped);

	if !padding.is_empty() {
		el = el.child(Element::new("div").child(padding));
	}

	el.skip_in_text()
}

/// Email `<body>` wrapper.
///
/// Mirrors body styles onto an inner full-width presentation `<table><tr><td>`
/// because Yahoo Mail and AOL strip styles from `<body>` when converting it to
/// a `<div>`.
#[allow(non_snake_case)]
#[must_use]
pub fn Body() -> Element {
	Element::new("body")
		.kind(ElementKind::Body)
		.attr("dir", "ltr")
		.attr("lang", "en")
}

/// Centered, responsive email layout container (`max-width: 600px` by default).
///
/// Padding utilities and inline `padding*` styles are moved onto the inner
/// `<td>` for Outlook and Klaviyo compatibility, and desktop Outlook receives
/// a matching MSO ghost table so `max-width` is respected.
#[allow(non_snake_case)]
#[must_use]
pub fn Container() -> Element {
	Element::new("table")
		.kind(ElementKind::Container)
		.attr("align", "center")
		.attr("width", "100%")
		.attr("border", "0")
		.attr("cellpadding", "0")
		.attr("cellspacing", "0")
		.attr("role", "presentation")
}

/// Full-width content band (`<table role="presentation">`) whose `padding*`
/// styles apply on the inner `<td>`.
#[allow(non_snake_case)]
#[must_use]
pub fn Section() -> Element {
	Element::new("table")
		.kind(ElementKind::Section)
		.attr("align", "center")
		.attr("width", "100%")
		.attr("border", "0")
		.attr("cellpadding", "0")
		.attr("cellspacing", "0")
		.attr("role", "presentation")
}

/// Horizontal row (`<table><tbody><tr>`) that holds [`Column`] cells.
#[allow(non_snake_case)]
#[must_use]
pub fn Row() -> Element {
	Element::new("table")
		.attr("align", "center")
		.attr("width", "100%")
		.attr("border", "0")
		.attr("cellpadding", "0")
		.attr("cellspacing", "0")
		.attr("role", "presentation")
		.attr("data-lk-row", "true")
}

/// A column cell (`<td>`) inside a [`Row`]. Call `.stack_on_mobile()` to stack
/// columns vertically on screens `<= 600px`.
#[allow(non_snake_case)]
#[must_use]
pub fn Column() -> Element {
	Element::new("td").attr("data-id", "__leptoskit-email-column")
}

/// Heading element (`<h1>` by default; call `.level(HeadingLevel::H2)` for
/// other levels).
#[allow(non_snake_case)]
#[must_use]
pub fn Heading(text: impl Into<String>) -> Element {
	let text = text.into();
	let mut el = Element::new("h1");

	if !text.is_empty() {
		el = el.child(text);
	}

	el
}

/// Paragraph element (`<p>`) with email-friendly typography defaults
/// (`font-size: 14px; line-height: 24px; margin-top: 16px; margin-bottom: 16px`
/// when not overridden).
#[allow(non_snake_case)]
#[must_use]
pub fn Text(text: impl Into<String>) -> Element {
	let text = text.into();
	let mut el = Element::new("p").attr("data-lk-text", "true");

	if !text.is_empty() {
		el = el.child(text);
	}

	el
}

/// Bulletproof cross-client CTA button (`<a>`) with Outlook MSO
/// `mso-font-width` and `mso-text-raise` hair-space padding so desktop Outlook
/// renders the same padding as modern email clients.
#[allow(non_snake_case)]
#[must_use]
pub fn Button(label: impl Into<String>, href: impl AsRef<str>) -> Element {
	Element::new("a")
		.kind(ElementKind::Button)
		.attr("href", sanitize_url(href.as_ref()))
		.attr("target", "_blank")
		.attr("rel", "noopener noreferrer")
		.child(label.into())
}

/// Hyperlink (`<a>`) opening in a new tab with `rel="noopener noreferrer"`.
#[allow(non_snake_case)]
#[must_use]
pub fn Link(label: impl Into<String>, href: impl AsRef<str>) -> Element {
	let label = label.into();
	let mut el = Element::new("a")
		.attr("href", sanitize_url(href.as_ref()))
		.attr("target", "_blank")
		.attr("rel", "noopener noreferrer")
		.attr("data-lk-link", "true");

	if !label.is_empty() {
		el = el.child(label);
	}

	el
}

/// Email-safe image (`<img>`) with `display: block; outline: none; border:
/// none`.
#[allow(non_snake_case)]
#[must_use]
pub fn Img(src: impl AsRef<str>, alt: impl Into<String>) -> Element {
	Element::void("img")
		.attr("src", sanitize_img_src(src.as_ref()))
		.attr("alt", alt.into())
		.style("display", "block")
		.style("outline", "none")
		.style("border", "none")
		.style("text-decoration", "none")
}

/// Two versions of one picture, such as a logo: `light`, and `dark` where the
/// mail app is dark. Make each with [`Img`], in the same size and with the
/// same description.
///
/// A mail app that reads no dark-mode rules shows the light one. So does
/// Outlook on Windows, which would draw a hidden picture and so never sees the
/// dark one.
#[allow(non_snake_case)]
#[must_use]
pub fn ThemedImg(light: Element, dark: Element) -> Node {
	Fragment([
		light.class("dark:hidden").into_node(),
		RawHtml("<!--[if !mso]><!-->"),
		dark.class("dark:block")
			.style("display", "none")
			.skip_in_text()
			.into_node(),
		RawHtml("<!--<![endif]-->"),
	])
}

/// Horizontal divider (`<hr>`).
#[allow(non_snake_case)]
#[must_use]
pub fn Hr() -> Element {
	Element::void("hr")
		.style("width", "100%")
		.style("border", "none")
		.style("border-top", "1px solid #eaeaea")
}

/// Inline monospace code (`<code>`).
#[allow(non_snake_case)]
#[must_use]
pub fn CodeInline(code: impl Into<String>) -> Element {
	Element::new("code")
		.style(
			"font-family",
			"ui-monospace,SFMono-Regular,Menlo,Monaco,Consolas,'Courier New',monospace",
		)
		.child(code.into())
}

/// Monospace code block (`<pre><code>`) with whitespace preserved across email
/// clients.
#[allow(non_snake_case)]
#[must_use]
pub fn CodeBlock(code: impl AsRef<str>) -> Element {
	let preserved = preserve_code_spaces(code.as_ref());
	Element::new("pre")
		.style(
			"font-family",
			"ui-monospace,SFMono-Regular,Menlo,Monaco,Consolas,'Courier New',monospace",
		)
		.style("font-size", "13px")
		.style("line-height", "20px")
		.style("background-color", "#16111f")
		.style("color", "#f4efe8")
		.style("padding", "16px")
		.style("border-radius", "8px")
		.style("overflow-x", "auto")
		.style("margin", "16px 0")
		.child(Element::new("code").child(preserved))
}

/// Monospace code block with line numbers in a presentation table so columns
/// stay aligned across Outlook, Gmail, and Apple Mail.
#[must_use]
pub fn code_block_numbered(code: &str) -> Element {
	let mut block = Element::new("pre")
		.style(
			"font-family",
			"ui-monospace,SFMono-Regular,Menlo,Monaco,Consolas,'Courier New',monospace",
		)
		.style("font-size", "13px")
		.style("line-height", "20px")
		.style("background-color", "#16111f")
		.style("color", "#f4efe8")
		.style("padding", "16px")
		.style("border-radius", "8px")
		.style("overflow-x", "auto")
		.style("margin", "16px 0");
	let mut inner = Element::new("code");

	for (index, line) in code.lines().enumerate() {
		let num = format!("{:>3}  ", index + 1);
		inner = inner
			.child(Span(num).style("color", "#8a7f96"))
			.child(preserve_code_spaces(line))
			.child("\n");
	}

	block = block.child(inner);
	block
}

fn preserve_code_spaces(input: &str) -> String {
	// Leading spaces on lines collapse in some email clients unless converted
	// to non-breaking spaces.
	let mut out = String::with_capacity(input.len());

	for (index, line) in input.split('\n').enumerate() {
		if index > 0 {
			out.push('\n');
		}

		let leading = line.bytes().take_while(|&b| b == b' ').count();

		for _ in 0..leading {
			out.push('\u{00A0}');
		}

		out.push_str(&line[leading..]);
	}

	out
}

/// Renders CommonMark/GFM Markdown into email-safe inline-styled HTML inside a
/// wrapper `<div>`.
#[allow(non_snake_case)]
#[must_use]
pub fn Markdown(source: impl AsRef<str>) -> Element {
	let mut div = Element::new("div");
	div.children = markdown_to_nodes(source.as_ref());
	div
}

/// Compact pill badge (for status labels, roles, or security categories).
#[allow(non_snake_case)]
#[must_use]
pub fn Badge(label: impl Into<String>) -> Element {
	Element::new("span")
		.style("display", "inline-block")
		.style("font-size", "11px")
		.style("font-weight", "600")
		.style("line-height", "16px")
		.style("letter-spacing", "0.06em")
		.style("padding", "3px 10px")
		.style("border-radius", "9999px")
		.child(label.into())
}

/// Bordered callout box backed by a presentation [`Section`] table so borders
/// and backgrounds survive Outlook Windows.
#[allow(non_snake_case)]
#[must_use]
pub fn Callout() -> Element {
	Section()
		.style("border-radius", "10px")
		.style("border", "1px solid #e8e0d4")
		.style("background-color", "#f3ede4")
		.style("padding", "16px 20px")
}

/// Inline `<span>`.
#[allow(non_snake_case)]
#[must_use]
pub fn Span(text: impl Into<String>) -> Element {
	let text = text.into();
	let mut el = Element::new("span");

	if !text.is_empty() {
		el = el.child(text);
	}

	el
}

/// Inline `<strong>`.
#[allow(non_snake_case)]
#[must_use]
pub fn Strong(text: impl Into<String>) -> Element {
	let text = text.into();
	let mut el = Element::new("strong").style("font-weight", "600");

	if !text.is_empty() {
		el = el.child(text);
	}

	el
}

/// Inline `<em>`.
#[allow(non_snake_case)]
#[must_use]
pub fn Em(text: impl Into<String>) -> Element {
	let text = text.into();
	let mut el = Element::new("em").style("font-style", "italic");

	if !text.is_empty() {
		el = el.child(text);
	}

	el
}

/// Line break `<br />`.
#[allow(non_snake_case)]
#[must_use]
pub fn Br() -> Element {
	Element::void("br")
}

/// Injects pre-escaped raw HTML (for example, custom MSO conditionals).
#[allow(non_snake_case)]
#[must_use]
pub fn RawHtml(html: impl Into<String>) -> Node {
	Node::RawHtml(html.into())
}

/// Groups sibling nodes without emitting a wrapper element.
#[allow(non_snake_case)]
#[must_use]
pub fn Fragment<I, T>(nodes: I) -> Node
where
	I: IntoIterator<Item = T>,
	T: IntoNode,
{
	let mut out = Vec::new();

	for item in nodes {
		item.push_into(&mut out);
	}

	Node::Fragment(out)
}
