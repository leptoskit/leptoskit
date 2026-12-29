//! Lightweight, zero-Tachys HTML document and element builders, XSS-safe
//! escaping, hydration script emission, and `<head>` metadata management
//! ([`MetaContext`]).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::Arc;

use leptoskit_reactive::provide_context;
use leptoskit_reactive::use_context;

use crate::sync::Mutex;

/// Escapes text content for safe interpolation into HTML element bodies.
#[must_use]
pub fn escape_html_text(input: &str) -> String {
	let mut out = String::with_capacity(input.len());
	write_escaped_text(&mut out, input);
	out
}

/// Appends HTML-escaped text directly into `out`.
pub fn write_escaped_text(out: &mut String, input: &str) {
	let mut last = 0;

	for (idx, byte) in input.bytes().enumerate() {
		let replacement = match byte {
			b'&' => "&amp;",
			b'<' => "&lt;",
			b'>' => "&gt;",
			_ => continue,
		};

		if idx > last {
			out.push_str(&input[last..idx]);
		}

		out.push_str(replacement);
		last = idx + 1;
	}

	if last < input.len() {
		out.push_str(&input[last..]);
	}
}

/// Escapes an HTML attribute value for safe placement inside double quotes.
#[must_use]
pub fn escape_html_attr(input: &str) -> String {
	let mut out = String::with_capacity(input.len());
	write_escaped_attr(&mut out, input);
	out
}

/// Appends an HTML-escaped attribute value directly into `out`.
pub fn write_escaped_attr(out: &mut String, input: &str) {
	let mut last = 0;

	for (idx, byte) in input.bytes().enumerate() {
		let replacement = match byte {
			b'&' => "&amp;",
			b'<' => "&lt;",
			b'>' => "&gt;",
			b'"' => "&quot;",
			b'\'' => "&#x27;",
			_ => continue,
		};

		if idx > last {
			out.push_str(&input[last..idx]);
		}

		out.push_str(replacement);
		last = idx + 1;
	}

	if last < input.len() {
		out.push_str(&input[last..]);
	}
}

/// Serializes JSON safely for embedding inside `<script type="application/json">`.
///
/// Escapes `</` as `<\/`, `<!--` as `<\!--`, and Unicode line/paragraph
/// separators (`\u{2028}`, `\u{2029}`) to prevent script-tag breakout XSS.
#[must_use]
pub fn escape_json_for_script(json: &str) -> String {
	let mut out = String::with_capacity(json.len());
	let bytes = json.as_bytes();
	let mut i = 0;

	while i < bytes.len() {
		if bytes[i] == b'<' {
			if bytes.get(i + 1) == Some(&b'/') {
				out.push_str("<\\/");
				i += 2;

				continue;
			}

			if bytes.get(i + 1..i + 4) == Some(b"!--") {
				out.push_str("<\\!--");
				i += 4;
				continue;
			}
		}

		let rest = &json[i..];

		if let Some(ch) = rest.chars().next() {
			match ch {
				'\u{2028}' => out.push_str("\\u2028"),
				'\u{2029}' => out.push_str("\\u2029"),
				_ => out.push(ch),
			}

			i += ch.len_utf8();
		} else {
			break;
		}
	}

	out
}

/// Explicitly trusted pre-sanitized HTML markup.
///
/// Ordinary strings passed to [`HtmlNode::Text`] or [`HtmlElement::text`] are
/// always escaped. Only wrap markup that has already been sanitized or
/// statically generated (such as compiled CSS stylesheets or docs HTML).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawHtml(String);

impl RawHtml {
	/// Marks `html` as trusted raw HTML that will be emitted without escaping.
	#[must_use]
	pub fn trusted(html: impl Into<String>) -> Self {
		Self(html.into())
	}

	/// Borrows the underlying raw HTML string.
	#[must_use]
	pub fn as_str(&self) -> &str {
		&self.0
	}

	/// Consumes `self` and returns the raw HTML string.
	#[must_use]
	pub fn into_inner(self) -> String {
		self.0
	}
}

/// Whether `tag` is an HTML void element that must not emit a closing tag.
#[must_use]
pub fn is_void_element(tag: &str) -> bool {
	matches!(
		tag,
		"area"
			| "base" | "br"
			| "col" | "embed"
			| "hr" | "img"
			| "input" | "link"
			| "meta" | "param"
			| "source"
			| "track" | "wbr"
	)
}

/// A lightweight HTML node tree for document shells, `<head>` tags, static
/// islands, and custom HTML fragments — without Tachys tuple monomorphization.
#[derive(Clone, Debug)]
pub enum HtmlNode {
	/// An HTML or SVG element.
	Element(HtmlElement),
	/// Escaped text content.
	Text(String),
	/// Explicitly trusted unescaped HTML.
	Raw(RawHtml),
	/// A sequence of sibling nodes rendered without a wrapper element.
	Fragment(Vec<HtmlNode>),
	/// A rendered `leptoskit_native::Element` subtree (compiled lazily during
	/// SSR or DOM mount).
	Native(Box<leptoskit_native::Element>),
}

impl HtmlNode {
	/// Creates an escaped text node.
	#[must_use]
	pub fn text(text: impl Into<String>) -> Self {
		Self::Text(text.into())
	}

	/// Creates a raw trusted HTML node.
	#[must_use]
	pub fn raw(html: RawHtml) -> Self {
		Self::Raw(html)
	}

	/// Creates a fragment containing `children`.
	#[must_use]
	pub fn fragment(children: impl IntoIterator<Item = Self>) -> Self {
		Self::Fragment(children.into_iter().collect())
	}

	/// Wraps a shared `leptoskit_native::Element`.
	#[must_use]
	pub fn native(element: leptoskit_native::Element) -> Self {
		Self::Native(Box::new(element))
	}

	/// Renders this node (and any nested `leptoskit_native::Element`s) directly
	/// into `out`.
	pub fn write_html(&self, out: &mut String) {
		match self {
			Self::Element(el) => el.write_html(out),
			Self::Text(text) => write_escaped_text(out, text),
			Self::Raw(raw) => out.push_str(raw.as_str()),
			Self::Fragment(nodes) => {
				for node in nodes {
					node.write_html(out);
				}
			}
			Self::Native(element) => {
				crate::ssr::write_element_html(out, element);
			}
		}
	}

	/// Renders this node to an HTML `String`.
	#[must_use]
	pub fn to_html_string(&self) -> String {
		let mut out = String::new();
		self.write_html(&mut out);
		out
	}
}

impl From<HtmlElement> for HtmlNode {
	fn from(el: HtmlElement) -> Self {
		Self::Element(el)
	}
}

impl From<String> for HtmlNode {
	fn from(text: String) -> Self {
		Self::Text(text)
	}
}

impl From<&str> for HtmlNode {
	fn from(text: &str) -> Self {
		Self::Text(text.to_owned())
	}
}

impl From<RawHtml> for HtmlNode {
	fn from(raw: RawHtml) -> Self {
		Self::Raw(raw)
	}
}

impl From<leptoskit_native::Element> for HtmlNode {
	fn from(el: leptoskit_native::Element) -> Self {
		Self::Native(Box::new(el))
	}
}

impl From<Vec<HtmlNode>> for HtmlNode {
	fn from(nodes: Vec<HtmlNode>) -> Self {
		Self::Fragment(nodes)
	}
}

/// One HTML or SVG element with attributes and children.
#[derive(Clone, Debug)]
pub struct HtmlElement {
	/// Tag name (lowercase HTML or case-sensitive SVG tag).
	pub tag: String,
	/// Optional XML namespace (e.g. `http://www.w3.org/2000/svg`).
	pub namespace: Option<&'static str>,
	/// Attributes in insertion order (`None` value denotes a boolean attribute).
	pub attrs: Vec<(String, Option<String>)>,
	/// Child nodes in order.
	pub children: Vec<HtmlNode>,
}

impl HtmlElement {
	/// Creates a new HTML element with `tag`.
	#[must_use]
	pub fn new(tag: impl Into<String>) -> Self {
		Self {
			tag: tag.into(),
			namespace: None,
			attrs: Vec::new(),
			children: Vec::new(),
		}
	}

	/// Creates a new SVG element in the W3C SVG namespace.
	#[must_use]
	pub fn svg_ns(tag: impl Into<String>) -> Self {
		Self {
			tag: tag.into(),
			namespace: Some("http://www.w3.org/2000/svg"),
			attrs: Vec::new(),
			children: Vec::new(),
		}
	}

	/// Sets or replaces attribute `name` with `value`.
	#[must_use]
	pub fn attr(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
		let name = name.into();
		let value = value.into();

		if let Some(existing) = self.attrs.iter_mut().find(|(k, _)| k == &name) {
			existing.1 = Some(value);
		} else {
			self.attrs.push((name, Some(value)));
		}

		self
	}

	/// Sets attribute `name` when `value` is `Some`.
	#[must_use]
	pub fn attr_opt(self, name: impl Into<String>, value: Option<impl Into<String>>) -> Self {
		match value {
			Some(v) => self.attr(name, v),
			None => self,
		}
	}

	/// Sets a boolean attribute (`disabled`, `defer`, `async`, `nomodule`, etc.)
	/// when `enabled` is `true`.
	#[must_use]
	pub fn bool_attr(mut self, name: impl Into<String>, enabled: bool) -> Self {
		if enabled {
			let name = name.into();

			if !self.attrs.iter().any(|(k, _)| k == &name) {
				self.attrs.push((name, None));
			}
		}

		self
	}

	/// Sets the `id` attribute.
	#[must_use]
	pub fn id(self, id: impl Into<String>) -> Self {
		self.attr("id", id)
	}

	/// Sets or appends to the `class` attribute.
	#[must_use]
	pub fn class(mut self, class: impl Into<String>) -> Self {
		let class = class.into();

		if class.is_empty() {
			return self;
		}

		if let Some((_, Some(existing))) = self.attrs.iter_mut().find(|(k, _)| k == "class") {
			if !existing.is_empty() {
				existing.push(' ');
			}

			existing.push_str(&class);
		} else {
			self.attrs.push(("class".to_owned(), Some(class)));
		}

		self
	}

	/// Appends one child node.
	#[must_use]
	pub fn child(mut self, child: impl Into<HtmlNode>) -> Self {
		self.children.push(child.into());
		self
	}

	/// Appends an optional child node.
	#[must_use]
	pub fn child_opt(mut self, child: Option<impl Into<HtmlNode>>) -> Self {
		if let Some(c) = child {
			self.children.push(c.into());
		}

		self
	}

	/// Appends multiple child nodes.
	#[must_use]
	pub fn children(mut self, children: impl IntoIterator<Item = impl Into<HtmlNode>>) -> Self {
		self.children.extend(children.into_iter().map(Into::into));
		self
	}

	/// Appends an escaped text child.
	#[must_use]
	pub fn text(self, text: impl Into<String>) -> Self {
		self.child(HtmlNode::Text(text.into()))
	}

	/// Appends explicitly trusted raw HTML.
	#[must_use]
	pub fn raw_html(self, html: RawHtml) -> Self {
		self.child(HtmlNode::Raw(html))
	}

	/// Serializes this element into `out`.
	pub fn write_html(&self, out: &mut String) {
		out.push('<');
		out.push_str(&self.tag);

		for (name, value) in &self.attrs {
			out.push(' ');
			out.push_str(name);

			if let Some(value) = value {
				out.push_str("=\"");
				write_escaped_attr(out, value);

				out.push('"');
			}
		}

		out.push('>');

		if is_void_element(&self.tag) && self.namespace.is_none() {
			return;
		}

		for child in &self.children {
			child.write_html(out);
		}

		out.push_str("</");
		out.push_str(&self.tag);
		out.push('>');
	}

	/// Renders this element to an HTML `String`.
	#[must_use]
	pub fn to_html_string(&self) -> String {
		let mut out = String::new();
		self.write_html(&mut out);
		out
	}
}

macro_rules! html_tag_fn {
	($($name:ident => $tag:literal),* $(,)?) => {
		$(
			#[doc = concat!("Creates a `<", $tag, ">` element.")]
			#[must_use]
			pub fn $name() -> HtmlElement {
				HtmlElement::new($tag)
			}
		)*
	};
}

html_tag_fn!(
	html => "html",
	head => "head",
	body => "body",
	title => "title",
	meta => "meta",
	link => "link",
	style => "style",
	script => "script",
	div => "div",
	span => "span",
	p => "p",
	a => "a",
	button => "button",
	section => "section",
	main => "main",
	header => "header",
	footer => "footer",
	nav => "nav",
	aside => "aside",
	article => "article",
	h1 => "h1",
	h2 => "h2",
	h3 => "h3",
	h4 => "h4",
	h5 => "h5",
	h6 => "h6",
	ul => "ul",
	ol => "ol",
	li => "li",
	form => "form",
	input => "input",
	textarea => "textarea",
	select => "select",
	option => "option",
	label => "label",
	img => "img",
	code => "code",
	pre => "pre",
	strong => "strong",
	em => "em",
	br => "br",
	hr => "hr",
	table => "table",
	thead => "thead",
	tbody => "tbody",
	tr => "tr",
	th => "th",
	td => "td",
	noscript => "noscript",
	blockquote => "blockquote",
	del => "del",
	details => "details",
	summary => "summary",
	figure => "figure",
	figcaption => "figcaption",
	dl => "dl",
	dt => "dt",
	dd => "dd",
	sup => "sup",
	sub => "sub",
	small => "small",
	mark => "mark",
	abbr => "abbr",
	kbd => "kbd",
	time => "time",
	fieldset => "fieldset",
	legend => "legend",
	iframe => "iframe",
	video => "video",
	audio => "audio",
	source => "source",
);

/// Creates an `<svg>` element in the SVG namespace.
#[must_use]
pub fn svg() -> HtmlElement {
	HtmlElement::svg_ns("svg")
}

/// Creates a `<path>` element in the SVG namespace.
#[must_use]
pub fn path() -> HtmlElement {
	HtmlElement::svg_ns("path")
}

/// The file in the site root that [`ShellOptions::from_env`] includes in
/// `<head>`. The CLI's web builds write it under this name.
const THEME_HEAD_FILE: &str = "leptoskit-head.html";

/// Configuration for emitting client loader and hydration scripts in an SSR
/// document shell (replaces `LeptosOptions` + `HydrationScripts`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShellOptions {
	/// Client bundle base name (e.g. `"my_app"` -> `/pkg/my_app.js` and
	/// `/pkg/my_app_bg.wasm`).
	pub output_name: String,
	/// URL path prefix serving the compiled client package (default `"pkg"`).
	pub site_pkg_dir: String,
	/// Whether the client hydrates only `#[component(island)]` islands via
	/// `hydrate_islands()` instead of the full document body.
	pub islands: bool,
	/// Whether a build-time static Tailwind stylesheet
	/// (`{site_pkg_dir}/leptoskit-tailwind.css`) is linked in `<head>`.
	pub static_tailwind: bool,
	/// The `leptoskit-head.html` a web build writes from `[theme]`: the
	/// preloads, styles, and script that define the app's colors, lengths, and
	/// fonts. [`theme_head`](Self::theme_head) puts it in `<head>`, so the
	/// first paint already has them. A file that isn't there adds nothing.
	pub theme_head_file: Option<PathBuf>,
	/// Optional Content-Security-Policy nonce added to inline `<script>` and
	/// `<style>` elements.
	pub csp_nonce: Option<String>,
	/// Optional `lang` attribute on `<html>` (default `"en"`).
	pub lang: String,
	/// Optional Subresource Integrity (`sha384-...`) digests keyed by URL path
	/// (for example `"/pkg/app.js"`, `"/pkg/app_bg.wasm"`,
	/// `"/pkg/leptoskit-tailwind.css"`).
	pub integrity: BTreeMap<String, String>,
}

impl Default for ShellOptions {
	fn default() -> Self {
		Self {
			output_name: String::from("app"),
			site_pkg_dir: String::from("pkg"),
			islands: false,
			static_tailwind: false,
			theme_head_file: None,
			csp_nonce: None,
			lang: String::from("en"),
			integrity: BTreeMap::new(),
		}
	}
}

impl ShellOptions {
	/// Creates shell options for a client bundle named `output_name`.
	#[must_use]
	pub fn new(output_name: impl Into<String>) -> Self {
		Self {
			output_name: output_name.into(),
			..Self::default()
		}
	}

	/// Reads bundle options from `LEPTOSKIT_*` (falling back to legacy
	/// `LEPTOS_*`) environment variables set by `leptoskit dev` / `leptoskit
	/// build`.
	#[must_use]
	pub fn from_env() -> Self {
		let output_name = std::env::var("LEPTOSKIT_OUTPUT_NAME")
			.or_else(|_| std::env::var("LEPTOS_OUTPUT_NAME"))
			.unwrap_or_else(|_| String::from("app"));
		let site_pkg_dir = std::env::var("LEPTOSKIT_SITE_PKG_DIR")
			.or_else(|_| std::env::var("LEPTOS_SITE_PKG_DIR"))
			.unwrap_or_else(|_| String::from("pkg"));
		let islands = std::env::var("LEPTOSKIT_ISLANDS")
			.or_else(|_| std::env::var("LEPTOS_ISLANDS"))
			.is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
		let site_root = std::env::var("LEPTOSKIT_SITE_ROOT")
			.or_else(|_| std::env::var("LEPTOS_SITE_ROOT"))
			.map_or_else(|_| PathBuf::from("dist"), PathBuf::from);
		let static_tailwind = if let Ok(v) = std::env::var("LEPTOSKIT_STATIC_TAILWIND") {
			v == "1" || v.eq_ignore_ascii_case("true")
		} else {
			site_root
				.join(site_pkg_dir.trim_matches('/'))
				.join("leptoskit-tailwind.css")
				.is_file()
		};

		Self {
			output_name,
			site_pkg_dir,
			islands,
			static_tailwind,
			theme_head_file: Some(site_root.join(THEME_HEAD_FILE)),
			..Self::default()
		}
	}

	/// Sets the URL path directory serving client assets (e.g. `"pkg"` or
	/// `"admin/pkg"`).
	#[must_use]
	pub fn site_pkg_dir(mut self, dir: impl Into<String>) -> Self {
		self.site_pkg_dir = dir.into();
		self
	}

	/// Enables island-only partial hydration mode.
	#[must_use]
	pub const fn islands(mut self, islands: bool) -> Self {
		self.islands = islands;
		self
	}

	/// Links `{site_pkg_dir}/leptoskit-tailwind.css` into the document `<head>`.
	#[must_use]
	pub const fn static_tailwind(mut self, static_tailwind: bool) -> Self {
		self.static_tailwind = static_tailwind;
		self
	}

	/// Includes the `leptoskit-head.html` a web build wrote at `file`, as
	/// [`from_env`](Self::from_env) does with the one in the site root.
	#[must_use]
	pub fn theme_head_file(mut self, file: impl Into<PathBuf>) -> Self {
		self.theme_head_file = Some(file.into());
		self
	}

	/// Sets a Content-Security-Policy nonce attached to inline `<script>` and
	/// `<style>` elements.
	#[must_use]
	pub fn csp_nonce(mut self, nonce: impl Into<String>) -> Self {
		self.csp_nonce = Some(nonce.into());
		self
	}

	/// Sets `<html lang="...">` for a page that does not name its language
	/// itself with
	/// [`Element::language`](leptoskit_native::Element::language).
	#[must_use]
	pub fn lang(mut self, lang: impl Into<String>) -> Self {
		self.lang = lang.into();
		self
	}

	/// Attaches a Subresource Integrity digest (for example `sha384-...`) to
	/// the given URL path (such as `"/pkg/app.js"` or `"/pkg/app_bg.wasm"`).
	#[must_use]
	pub fn asset_integrity(mut self, path: impl Into<String>, digest: impl Into<String>) -> Self {
		self.integrity.insert(path.into(), digest.into());
		self
	}

	/// Replaces the Subresource Integrity map with `digests`.
	#[must_use]
	pub fn integrity_map(mut self, digests: BTreeMap<String, String>) -> Self {
		self.integrity = digests;
		self
	}

	/// Builds the preloads, styles, and script that define the app's `[theme]`
	/// colors, lengths, and fonts, from [`theme_head_file`](Self::theme_head_file).
	///
	/// [`render_document_sync`](crate::render_document_sync) and its async
	/// siblings put this first in `<head>`. A server that writes its own
	/// document does the same, before the app's own styles, so they can use
	/// and override the theme's properties.
	#[must_use]
	pub fn theme_head(&self) -> HtmlNode {
		let head = self
			.theme_head_file
			.as_deref()
			.and_then(crate::theme_head::read);
		let Some(head) = head else {
			return HtmlNode::Fragment(Vec::new());
		};

		RawHtml::trusted(self.csp_nonce.as_deref().map_or_else(
			|| head.to_string(),
			|nonce| {
				let nonce = escape_html_attr(nonce);

				head.replace("<style>", &format!("<style nonce=\"{nonce}\">"))
					.replace("<script>", &format!("<script nonce=\"{nonce}\">"))
			},
		))
		.into()
	}

	/// Builds the `<link rel="modulepreload">`, `<link rel="preload" as="fetch">`,
	/// and `<script type="module">` bootstrap loader tags for this bundle.
	///
	/// When Subresource Integrity digests are configured in [`Self::integrity`],
	/// matching `<link>` tags receive `integrity="..."` and
	/// `crossorigin="anonymous"`, and the bootstrap script fetches the Wasm
	/// module with `fetch(url, { integrity, credentials: 'same-origin' })`.
	#[must_use]
	pub fn hydration_scripts(&self) -> HtmlNode {
		let pkg = self.site_pkg_dir.trim_matches('/');
		let prefix = if pkg.is_empty() {
			String::new()
		} else {
			format!("/{pkg}")
		};

		let js_url = format!("{prefix}/{}.js", self.output_name);
		let wasm_url = format!("{prefix}/{}_bg.wasm", self.output_name);
		let entry_fn = if self.islands {
			"hydrate_islands"
		} else {
			"hydrate"
		};

		let js_sri = self.valid_sri_for(&js_url);
		let wasm_sri = self.valid_sri_for(&wasm_url);
		let preload_js = apply_sri(
			link()
				.attr("rel", "modulepreload")
				.attr("href", &js_url)
				.attr_opt("nonce", self.csp_nonce.as_deref()),
			js_sri,
		);
		let preload_wasm = wasm_preload_link(&wasm_url, wasm_sri);
		let boot_script = script()
			.attr("type", "module")
			.attr_opt("nonce", self.csp_nonce.as_deref())
			.raw_html(RawHtml::trusted(boot_loader_js(
				entry_fn, &js_url, &wasm_url, wasm_sri,
			)));

		let mut nodes = Vec::with_capacity(if self.static_tailwind { 4 } else { 3 });

		if self.static_tailwind {
			let css_url = format!("{prefix}/leptoskit-tailwind.css");
			let css_sri = self.valid_sri_for(&css_url);
			nodes.push(
				apply_sri(
					link().attr("rel", "stylesheet").attr("href", &css_url),
					css_sri,
				)
				.into(),
			);
		}

		nodes.push(preload_js.into());
		nodes.push(preload_wasm.into());
		nodes.push(boot_script.into());

		HtmlNode::Fragment(nodes)
	}

	fn valid_sri_for(&self, path: &str) -> Option<&str> {
		valid_sri(self.integrity.get(path).map(String::as_str))
	}
}

fn apply_sri(el: HtmlElement, sri: Option<&str>) -> HtmlElement {
	match sri {
		Some(digest) => el
			.attr("integrity", digest)
			.attr("crossorigin", "anonymous"),
		None => el,
	}
}

fn wasm_preload_link(wasm_url: &str, wasm_sri: Option<&str>) -> HtmlElement {
	let el = link()
		.attr("rel", "preload")
		.attr("href", wasm_url)
		.attr("as", "fetch")
		.attr("type", "application/wasm");

	match wasm_sri {
		Some(digest) => el
			.attr("crossorigin", "anonymous")
			.attr("integrity", digest),
		None => el.attr("crossorigin", ""),
	}
}

fn boot_loader_js(entry_fn: &str, js_url: &str, wasm_url: &str, wasm_sri: Option<&str>) -> String {
	let wasm_source = wasm_sri.map_or_else(
		|| format!("'{wasm_url}'"),
		|sri| format!("fetch('{wasm_url}', {{ integrity: '{sri}', credentials: 'same-origin' }})"),
	);
	format!(
		"import init, {{ {entry_fn} }} from '{js_url}';\
		 init({{ module_or_path: {wasm_source} }}).then(() => {{ if (typeof {entry_fn} === 'function') {entry_fn}(); }});",
	)
}

fn valid_sri(value: Option<&str>) -> Option<&str> {
	let sri = value?.trim();
	let rest = sri
		.strip_prefix("sha256-")
		.or_else(|| sri.strip_prefix("sha384-"))
		.or_else(|| sri.strip_prefix("sha512-"))?;
	let ok = !rest.is_empty()
		&& rest
			.bytes()
			.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='));
	ok.then_some(sri)
}

/// Document `<head>` metadata collected during SSR or updated live in the
/// browser (replaces `leptos_meta`).
#[derive(Clone, Default)]
pub struct MetaContext {
	inner: Arc<Mutex<MetaState>>,
}

#[derive(Default, Debug)]
struct MetaState {
	title: Option<String>,
	metas: Vec<(String, String)>,
	links: Vec<HtmlElement>,
	html_attrs: Vec<(String, String)>,
	body_class: Option<String>,
	extra_head: Vec<HtmlNode>,
}

impl std::fmt::Debug for MetaContext {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("MetaContext")
			.field("state", &*self.inner.lock())
			.finish()
	}
}

impl MetaContext {
	/// Creates an empty [`MetaContext`].
	#[must_use]
	pub fn new() -> Self {
		Self::default()
	}

	/// Installs a fresh [`MetaContext`] on the current reactive owner and
	/// returns it.
	#[must_use]
	pub fn provide() -> Self {
		let ctx = Self::new();
		provide_context(ctx.clone());
		ctx
	}

	/// Returns the active [`MetaContext`] on the current owner, if provided.
	#[must_use]
	pub fn current() -> Option<Self> {
		use_context::<Self>()
	}

	/// Sets the document `<title>`.
	///
	/// On `wasm32`, also updates `document.title` immediately.
	pub fn set_title(&self, title: impl Into<String>) {
		let title = title.into();

		#[cfg(all(target_arch = "wasm32", feature = "csr"))]
		if let Some(doc) = web_sys::window().and_then(|w| w.document()) {
			doc.set_title(&title);
		}

		self.inner.lock().title = Some(title);
	}

	/// Sets or replaces a `<meta name="..." content="...">` tag.
	pub fn set_meta(&self, name: impl Into<String>, content: impl Into<String>) {
		let name = name.into();
		let content = content.into();
		let mut state = self.inner.lock();

		if let Some(existing) = state.metas.iter_mut().find(|(k, _)| k == &name) {
			existing.1 = content;
		} else {
			state.metas.push((name, content));
		}
	}

	/// Adds a `<link ...>` tag to `<head>`.
	pub fn add_link(&self, link_el: HtmlElement) {
		self.inner.lock().links.push(link_el);
	}

	/// Sets an attribute on `<html>` (such as `class` or `data-theme`).
	pub fn set_html_attr(&self, name: impl Into<String>, value: impl Into<String>) {
		let name = name.into();
		let value = value.into();
		let mut state = self.inner.lock();

		if let Some(existing) = state.html_attrs.iter_mut().find(|(k, _)| k == &name) {
			existing.1 = value;
		} else {
			state.html_attrs.push((name, value));
		}
	}

	/// Sets the `class` attribute on `<body>`.
	pub fn set_body_class(&self, class: impl Into<String>) {
		self.inner.lock().body_class = Some(class.into());
	}

	/// Appends an arbitrary custom node into `<head>`.
	pub fn add_head_node(&self, node: impl Into<HtmlNode>) {
		self.inner.lock().extra_head.push(node.into());
	}

	/// Clears collected metadata (used before a settled Async SSR re-render).
	pub fn clear(&self) {
		*self.inner.lock() = MetaState::default();
	}

	/// Returns the current title, if set.
	#[must_use]
	pub fn title(&self) -> Option<String> {
		self.inner.lock().title.clone()
	}

	/// Returns extra `<html>` attributes collected so far.
	#[must_use]
	pub fn html_attrs(&self) -> Vec<(String, String)> {
		self.inner.lock().html_attrs.clone()
	}

	/// Returns the `<body>` class if set.
	#[must_use]
	pub fn body_class(&self) -> Option<String> {
		self.inner.lock().body_class.clone()
	}

	/// Renders all collected `<head>` tags into `out`.
	pub fn write_head_tags(&self, out: &mut String) {
		let state = self.inner.lock();

		if let Some(t) = &state.title {
			let _ = write!(out, "<title>");
			write_escaped_text(out, t);
			out.push_str("</title>");
		}

		for (name, content) in &state.metas {
			meta()
				.attr("name", name)
				.attr("content", content)
				.write_html(out);
		}

		for link_el in &state.links {
			link_el.write_html(out);
		}

		for extra in &state.extra_head {
			extra.write_html(out);
		}
	}
}

/// Convenience helper: sets the active document title via [`MetaContext`].
pub fn set_title(title: impl Into<String>) {
	if let Some(ctx) = MetaContext::current() {
		ctx.set_title(title);
	}
}

/// Convenience helper: sets a `<meta name="..." content="...">` tag via
/// [`MetaContext`].
pub fn set_meta(name: impl Into<String>, content: impl Into<String>) {
	if let Some(ctx) = MetaContext::current() {
		ctx.set_meta(name, content);
	}
}

#[cfg(test)]
mod sri_tests {
	use super::*;

	#[test]
	fn hydration_scripts_emit_sri_and_verified_wasm_fetch() {
		let html = ShellOptions::new("demo")
			.static_tailwind(true)
			.csp_nonce("nonce123")
			.asset_integrity("/pkg/demo.js", "sha384-JSdigest==")
			.asset_integrity("/pkg/demo_bg.wasm", "sha384-WASMdigest==")
			.asset_integrity("/pkg/leptoskit-tailwind.css", "sha384-CSSdigest==")
			.hydration_scripts()
			.to_html_string();

		assert!(html.contains("href=\"/pkg/demo.js\""));
		assert!(html.contains("integrity=\"sha384-JSdigest==\" crossorigin=\"anonymous\""));
		assert!(html.contains("integrity=\"sha384-CSSdigest==\" crossorigin=\"anonymous\""));
		assert!(html.contains("integrity=\"sha384-WASMdigest==\""));
		assert!(html.contains(
			"fetch('/pkg/demo_bg.wasm', { integrity: 'sha384-WASMdigest==', credentials: 'same-origin' })"
		));
	}

	#[test]
	fn hydration_scripts_ignore_malformed_sri_injection_attempt() {
		let html = ShellOptions::new("demo")
			.asset_integrity("/pkg/demo_bg.wasm", "sha384-abc'});alert(1);//")
			.hydration_scripts()
			.to_html_string();

		assert!(!html.contains("alert(1)"));
		assert!(html.contains("module_or_path: '/pkg/demo_bg.wasm'"));
	}
}
