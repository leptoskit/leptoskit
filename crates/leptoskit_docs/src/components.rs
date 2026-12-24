use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;
use std::sync::Arc;

use leptoskit_web::HtmlNode;
use leptoskit_web::html;

use crate::Props;
use crate::props::PropError;

/// The rendered children passed to a [`Component`], lazily produced once.
pub type Children = Box<dyn FnOnce() -> HtmlNode>;

/// A component a document can use: it reads its [`Props`] and renders its
/// children, the Markdown between its opening and closing tags.
pub type Component = dyn Fn(&Props<'_>, Children) -> Result<HtmlNode, PropError> + Send + Sync;

/// The components documents can use, by tag name.
///
/// [`Components::new`] starts with the built-in set:
///
/// - `<Callout kind="note|tip|important|warning|caution" title="…">`: an aside,
///   the same one a GitHub alert (`> [!TIP]`) renders.
/// - `<Steps>`: numbers the `###` headings inside it as a sequence of steps.
/// - `<Cards>` holding `<Card title="…" href="…">`: a grid of link cards.
/// - `<Tabs>` holding `<Tab label="…">`: alternatives such as one command per
///   platform. Tabs with the same label switch together across the page.
///
/// Register your own components with [`Components::with`]:
///
/// ```
/// use leptoskit_docs::Children;
/// use leptoskit_docs::Components;
/// use leptoskit_docs::HtmlNode;
/// use leptoskit_web::html;
///
/// fn kbd(children: Children) -> HtmlNode {
/// 	html::kbd().class("kbd").child(children()).into()
/// }
///
/// let components = Components::new().with("Kbd", |_props, children| Ok(kbd(children)));
///
/// let html =
/// 	leptoskit_docs::render_to_html("Press <Kbd>⌘K</Kbd> to search.", &components).unwrap();
/// assert_eq!(html, "<p>Press <kbd class=\"kbd\">⌘K</kbd> to search.</p>");
/// ```
#[derive(Clone)]
pub struct Components {
	entries: BTreeMap<String, Arc<Component>>,
}

impl Components {
	/// The built-in components.
	pub fn new() -> Self {
		Self::empty()
			.with("Callout", |props, children| {
				let kind = props.parse("kind")?.unwrap_or(CalloutKind::Note);
				let title = props.get("title").map(crate::render::smart_quotes);
				Ok(callout(kind, title, children()))
			})
			.with("Steps", |_props, children| {
				Ok(html::div().class("lk-steps").child(children()).into())
			})
			.with("Cards", |_props, children| {
				Ok(html::div().class("lk-cards").child(children()).into())
			})
			.with("Card", |props, children| {
				let title = crate::render::smart_quotes(props.require("title")?);
				// `level="3"` makes the title a heading of that level, so a
				// page's entry points (the docs home's cards, under an `##`)
				// are in its outline and a screen reader's list of headings.
				let level = match props.parse::<u8>("level")? {
					Some(level @ 2..=6) => Some(level),
					Some(level) => {
						return Err(PropError::new(format!(
							"`level=\"{level}\"` on <Card> is invalid: a card's heading is level 2 to 6"
						)));
					}
					None => None,
				};

				let body = html::span().class("lk-card-body").child(children());
				// A linked card's link is its title, stretched over the whole
				// card (site.css), so a screen reader's list of links reads
				// "Building UI", and the link's name is the words it shows.
				let (title, linked) = match props.url("href") {
					Some(Ok(href)) => (
						html::a()
							.attr("href", href)
							.class("lk-card-title")
							.text(title),
						true,
					),
					Some(Err(error)) => return Err(error),
					None => (html::span().class("lk-card-title").text(title), false),
				};

				// The heading is a role on a wrapper rather than an `<h3>`, so
				// the article's heading styles and the page's contents leave
				// it alone.
				let title = match level {
					Some(level) => html::div()
						.class("lk-card-heading")
						.attr("role", "heading")
						.attr("aria-level", level.to_string())
						.child(title),
					None => title,
				};

				Ok(html::div()
					.class("lk-card")
					.bool_attr("data-link", linked)
					.child(title)
					.child(body)
					.into())
			})
			.with("Tabs", |_props, children| {
				Ok(html::div()
					.attr("data-lk-tabs", "")
					.class("lk-tabs")
					.child(children())
					.into())
			})
			.with("Tab", |props, children| {
				let label = crate::render::smart_quotes(props.require("label")?);
				Ok(html::section()
					.attr("data-label", &label)
					.class("lk-tab")
					.child(html::p().class("lk-tab-label").text(label))
					.child(children())
					.into())
			})
	}

	/// No components at all, not even the built-in ones.
	pub fn empty() -> Self {
		Self {
			entries: BTreeMap::new(),
		}
	}

	/// Adds `component` under `name`, replacing any component already
	/// registered with that name.
	///
	/// # Panics
	///
	/// When `name` does not start with an ASCII capital letter. Lowercase tags
	/// are HTML elements, so a lowercase component could never be used.
	#[must_use]
	pub fn with<F>(mut self, name: impl Into<String>, component: F) -> Self
	where
		F: Fn(&Props<'_>, Children) -> Result<HtmlNode, PropError> + Send + Sync + 'static,
	{
		let name = name.into();
		assert!(
			name.starts_with(|first: char| first.is_ascii_uppercase()),
			"component names start with a capital letter, as in MDX; `{name}` would be an HTML \
			 element"
		);
		self.entries.insert(name, Arc::new(component));
		self
	}

	/// The registered names, in alphabetical order.
	pub fn names(&self) -> impl Iterator<Item = &str> {
		self.entries.keys().map(String::as_str)
	}

	pub(crate) fn get(&self, name: &str) -> Option<&Component> {
		self.entries.get(name).map(Arc::as_ref)
	}
}

impl Default for Components {
	fn default() -> Self {
		Self::new()
	}
}

impl fmt::Debug for Components {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_set().entries(self.names()).finish()
	}
}

/// The flavours of [`Components`]' `<Callout>`, named after GitHub's alerts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CalloutKind {
	Note,
	Tip,
	Important,
	Warning,
	Caution,
}

impl CalloutKind {
	pub(crate) fn as_str(self) -> &'static str {
		match self {
			Self::Note => "note",
			Self::Tip => "tip",
			Self::Important => "important",
			Self::Warning => "warning",
			Self::Caution => "caution",
		}
	}

	fn title(self) -> &'static str {
		match self {
			Self::Note => "Note",
			Self::Tip => "Tip",
			Self::Important => "Important",
			Self::Warning => "Warning",
			Self::Caution => "Caution",
		}
	}
}

impl FromStr for CalloutKind {
	type Err = String;

	fn from_str(kind: &str) -> Result<Self, Self::Err> {
		match kind.to_ascii_lowercase().as_str() {
			"note" => Ok(Self::Note),
			"tip" => Ok(Self::Tip),
			"important" => Ok(Self::Important),
			"warning" => Ok(Self::Warning),
			"caution" => Ok(Self::Caution),
			_ => Err("expected one of note, tip, important, warning, or caution".to_owned()),
		}
	}
}

pub(crate) fn callout(kind: CalloutKind, title: Option<String>, body: HtmlNode) -> HtmlNode {
	let title = title.unwrap_or_else(|| kind.title().to_owned());
	html::div()
		.attr("role", "note")
		.attr("data-kind", kind.as_str())
		.class("lk-callout")
		.child(html::p().class("lk-callout-title").text(title))
		.child(html::div().class("lk-callout-body").child(body))
		.into()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn starts_with_the_built_in_components() {
		let components = Components::new();
		let names: Vec<_> = components.names().collect();

		assert_eq!(names, ["Callout", "Card", "Cards", "Steps", "Tab", "Tabs"]);
		assert_eq!(Components::empty().names().count(), 0);
		assert_eq!(
			format!("{:?}", Components::default()),
			format!("{names:?}").replace('[', "{").replace(']', "}")
		);
	}

	#[test]
	#[should_panic(expected = "`button` would be an HTML element")]
	fn refuses_lowercase_names() {
		let _ = Components::empty().with("button", |_, children| Ok(children()));
	}

	#[test]
	fn parses_callout_kinds_case_insensitively() {
		assert_eq!("TIP".parse(), Ok(CalloutKind::Tip));
		assert_eq!("Caution".parse(), Ok(CalloutKind::Caution));
		assert!("danger".parse::<CalloutKind>().is_err());
	}
}
