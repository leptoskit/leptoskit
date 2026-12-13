//! The email node tree that components build and renderers walk.

use crate::style::StyleMap;

/// A node in an email template tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Node {
	/// Plain text content (HTML-escaped during rendering).
	Text(String),
	/// Pre-escaped raw HTML (e.g. MSO conditional comments or custom markup).
	RawHtml(String),
	/// An HTML element with attributes, Tailwind classes, inline styles, and
	/// children.
	Element(Element),
	/// A transparent list of sibling nodes.
	Fragment(Vec<Self>),
}

/// Behavior hints attached to an [`Element`] so the renderer and plain-text
/// converter handle email-client quirks automatically.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ElementKind {
	/// A normal HTML element.
	#[default]
	Normal,
	/// A centered max-width container (`<table>` with `padding*` split onto its
	/// `<td>` and an optional Outlook MSO ghost table).
	Container,
	/// A full-width section (`<table>` with `padding*` split onto its `<td>`).
	Section,
	/// A `<body>` element wrapped with the Yahoo/AOL inner presentation table.
	Body,
	/// A bulletproof Outlook-safe CTA button (`<a>` with MSO hair-space
	/// padding).
	Button,
	/// A hidden inbox preheader (`Preview`), skipped by the plain-text
	/// renderer.
	Preview,
	/// The `<head>` element, where base email resets and generated Tailwind
	/// media queries are injected.
	Head,
	/// A `<style>` element whose text is emitted unescaped (with `</style`
	/// neutralized).
	Style,
}

/// An HTML element in an email document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Element {
	/// The HTML tag name (`html`, `table`, `p`, `a`, `img`, …).
	pub tag: String,
	/// Special email-rendering behavior for this element.
	pub kind: ElementKind,
	/// Whether this is a void HTML tag (`img`, `hr`, `br`, `meta`).
	pub void: bool,
	/// HTML attributes in insertion order (excluding `class` and `style`).
	pub attrs: Vec<(String, String)>,
	/// Space-separated Tailwind utility classes and raw CSS class names.
	pub classes: Vec<String>,
	/// Explicit inline CSS declarations (always override utility classes).
	pub styles: StyleMap,
	/// Child nodes.
	pub children: Vec<Node>,
	/// Optional override for plain-text rendering of this element (for
	/// example, a custom alt or skipped decorative mark).
	pub plain_text: Option<PlainTextMode>,
}

/// Controls how an element appears in the generated plain-text fallback.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlainTextMode {
	/// Omit this element and its subtree from the plain-text output.
	Skip,
	/// Emit this exact string instead of traversing children.
	Replace(String),
}

impl Element {
	/// Creates a new element with the given HTML tag name.
	#[must_use]
	pub fn new(tag: impl Into<String>) -> Self {
		Self {
			tag: tag.into(),
			kind: ElementKind::Normal,
			void: false,
			attrs: Vec::new(),
			classes: Vec::new(),
			styles: StyleMap::new(),
			children: Vec::new(),
			plain_text: None,
		}
	}

	/// Creates a void element (`<br />`, `<hr />`, `<img />`, `<meta />`).
	#[must_use]
	pub fn void(tag: impl Into<String>) -> Self {
		let mut element = Self::new(tag);
		element.void = true;
		element
	}

	/// Sets the specialized [`ElementKind`].
	#[must_use]
	pub const fn kind(mut self, kind: ElementKind) -> Self {
		self.kind = kind;
		self
	}

	/// Appends Tailwind utility classes or CSS class names.
	#[must_use]
	pub fn class(mut self, classes: impl AsRef<str>) -> Self {
		for token in classes.as_ref().split_whitespace() {
			self.classes.push(token.to_owned());
		}

		self
	}

	/// Sets an inline CSS declaration, overriding any class or default value.
	#[must_use]
	pub fn style(mut self, property: impl Into<String>, value: impl Into<String>) -> Self {
		self.styles.set(property, value);
		self
	}

	/// Sets an HTML attribute, replacing any previous attribute with the same
	/// name.
	#[must_use]
	pub fn attr(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
		let name = name.into();
		let value = value.into();

		if let Some(existing) = self.attrs.iter_mut().find(|(key, _)| key == &name) {
			existing.1 = value;
		} else {
			self.attrs.push((name, value));
		}

		self
	}

	/// Sets an HTML attribute only when `value` is `Some`.
	#[must_use]
	pub fn attr_opt(self, name: impl Into<String>, value: Option<impl Into<String>>) -> Self {
		match value {
			Some(val) => self.attr(name, val),
			None => self,
		}
	}

	/// Returns an attribute value by name, if set.
	#[must_use]
	pub fn get_attr(&self, name: &str) -> Option<&str> {
		self.attrs
			.iter()
			.find(|(key, _)| key == name)
			.map(|(_, value)| value.as_str())
	}

	/// Sets the element's `id` attribute.
	#[must_use]
	pub fn id(self, id: impl Into<String>) -> Self {
		self.attr("id", id)
	}

	/// Sets `align` on table-backed email elements.
	#[must_use]
	pub fn align(self, align: impl Into<String>) -> Self {
		self.attr("align", align)
	}

	/// Sets `valign` on table cells (`Column`).
	#[must_use]
	pub fn valign(self, valign: impl Into<String>) -> Self {
		self.attr("valign", valign)
	}

	/// Sets `width` attribute (useful for Outlook `<td>` / `<img>` widths).
	#[must_use]
	pub fn width(self, width: impl Into<String>) -> Self {
		self.attr("width", width)
	}

	/// Sets `height` attribute.
	#[must_use]
	pub fn height(self, height: impl Into<String>) -> Self {
		self.attr("height", height)
	}

	/// Sets `dir` attribute (`ltr` or `rtl`).
	#[must_use]
	pub fn dir(self, dir: impl Into<String>) -> Self {
		self.attr("dir", dir)
	}

	/// Sets `lang` attribute (e.g. `"en"`).
	#[must_use]
	pub fn lang(self, lang: impl Into<String>) -> Self {
		self.attr("lang", lang)
	}

	/// Marks this element to stack full-width on mobile viewports (`<= 600px`).
	#[must_use]
	pub fn stack_on_mobile(self) -> Self {
		self.class("lk-stack")
	}

	/// Omits this element from the plain-text fallback.
	#[must_use]
	pub fn skip_in_text(mut self) -> Self {
		self.plain_text = Some(PlainTextMode::Skip);
		self
	}

	/// Replaces this element's plain-text representation with `text`.
	#[must_use]
	pub fn plain_text_as(mut self, text: impl Into<String>) -> Self {
		self.plain_text = Some(PlainTextMode::Replace(text.into()));
		self
	}

	/// Appends a single child node.
	#[must_use]
	pub fn child(mut self, child: impl IntoNode) -> Self {
		child.push_into(&mut self.children);
		self
	}

	/// Appends a child only when `child` is `Some`.
	#[must_use]
	pub fn child_opt(mut self, child: Option<impl IntoNode>) -> Self {
		if let Some(node) = child {
			node.push_into(&mut self.children);
		}

		self
	}

	/// Appends multiple child nodes.
	#[must_use]
	pub fn children<I, T>(mut self, children: I) -> Self
	where
		I: IntoIterator<Item = T>,
		T: IntoNode,
	{
		for child in children {
			child.push_into(&mut self.children);
		}

		self
	}
}

/// Converts values (components, elements, strings, fragments, options) into
/// [`Node`]s.
pub trait IntoNode {
	/// Converts `self` into a single [`Node`].
	fn into_node(self) -> Node;

	/// Pushes `self` into a parent's child list, flattening fragments and
	/// omitting empty options.
	fn push_into(self, out: &mut Vec<Node>)
	where
		Self: Sized,
	{
		match self.into_node() {
			Node::Fragment(nodes) => out.extend(nodes),
			other => out.push(other),
		}
	}
}

impl IntoNode for Node {
	fn into_node(self) -> Node {
		self
	}
}

impl IntoNode for Element {
	fn into_node(self) -> Node {
		Node::Element(self)
	}
}

impl IntoNode for String {
	fn into_node(self) -> Node {
		Node::Text(self)
	}
}

impl IntoNode for &str {
	fn into_node(self) -> Node {
		Node::Text(self.to_owned())
	}
}

impl IntoNode for &String {
	fn into_node(self) -> Node {
		Node::Text(self.clone())
	}
}

impl<T: IntoNode> IntoNode for Vec<T> {
	fn into_node(self) -> Node {
		let mut nodes = Vec::with_capacity(self.len());

		for item in self {
			item.push_into(&mut nodes);
		}

		Node::Fragment(nodes)
	}
}

impl<T: IntoNode> IntoNode for Option<T> {
	fn into_node(self) -> Node {
		match self {
			Some(inner) => inner.into_node(),
			None => Node::Fragment(Vec::new()),
		}
	}
}
