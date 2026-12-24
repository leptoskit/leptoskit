//! Zero-Tachys semantic HTML tag selection, `<label for>` association, and ARIA
//! attribute generation for `leptoskit_native::Element`.

use std::borrow::Cow;
use std::collections::BTreeMap;

use leptoskit_native::Element;
use leptoskit_native::NativeKind;
use leptoskit_native::NativeProps;
use leptoskit_native::Role;
use leptoskit_native::aria::Aria;

/// The semantic HTML element a container or text node renders as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tag {
	/// `<div>`
	Div,
	/// `<span>`
	Span,
	/// `<h1>`..=`<h6>`
	Heading(u8),
	/// `<ul>`
	List,
	/// `<li>`
	ListItem,
	/// `<nav>`
	Nav,
	/// `<main>`
	Main,
	/// `<header>`
	Header,
	/// `<footer>`
	Footer,
	/// `<aside>`
	Aside,
	/// `<article>`
	Article,
	/// `<section>`
	Section,
	/// `<search>`
	Search,
	/// `<p>`
	Paragraph,
	/// `<hr>`
	Rule,
	/// `<label>`
	Label,
	/// `<form>`
	Form,
}

impl Tag {
	/// Lowercase HTML tag name.
	#[must_use]
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::Div => "div",
			Self::Span => "span",
			Self::Heading(1) => "h1",
			Self::Heading(2) => "h2",
			Self::Heading(3) => "h3",
			Self::Heading(4) => "h4",
			Self::Heading(5) => "h5",
			Self::Heading(_) => "h6",
			Self::List => "ul",
			Self::ListItem => "li",
			Self::Nav => "nav",
			Self::Main => "main",
			Self::Header => "header",
			Self::Footer => "footer",
			Self::Aside => "aside",
			Self::Article => "article",
			Self::Section => "section",
			Self::Search => "search",
			Self::Paragraph => "p",
			Self::Rule => "hr",
			Self::Label => "label",
			Self::Form => "form",
		}
	}

	/// The ARIA role this HTML element already implies without a `role`
	/// attribute.
	#[must_use]
	pub const fn implied_role(self) -> Option<Role> {
		match self {
			Self::Div | Self::Span | Self::Label => None,
			Self::Form => Some(Role::Form),
			Self::Heading(_) => Some(Role::Heading),
			Self::List => Some(Role::List),
			Self::ListItem => Some(Role::ListItem),
			Self::Nav => Some(Role::Navigation),
			Self::Main => Some(Role::Main),
			Self::Header => Some(Role::Banner),
			Self::Footer => Some(Role::ContentInfo),
			Self::Aside => Some(Role::Complementary),
			Self::Article => Some(Role::Article),
			Self::Section => Some(Role::Region),
			Self::Search => Some(Role::Search),
			Self::Paragraph => Some(Role::Paragraph),
			Self::Rule => Some(Role::Separator),
		}
	}
}

/// Picks the semantic HTML tag for a `View`, `ScrollView`, `Form`, `Text`, or
/// `TextRun` from its kind and explicit ARIA role.
#[must_use]
pub fn tag(kind: NativeKind, aria: &Aria, named: bool, leaf: bool) -> Tag {
	if kind == NativeKind::Form {
		return Tag::Form;
	}

	let container = matches!(kind, NativeKind::View | NativeKind::ScrollView);

	match (container, aria.role) {
		(true, Some(Role::List)) => Tag::List,
		(true, Some(Role::ListItem)) => Tag::ListItem,
		(true, Some(Role::Navigation)) => Tag::Nav,
		(true, Some(Role::Main)) => Tag::Main,
		(true, Some(Role::Banner)) => Tag::Header,
		(true, Some(Role::ContentInfo)) => Tag::Footer,
		(true, Some(Role::Complementary)) => Tag::Aside,
		(true, Some(Role::Article)) => Tag::Article,

		(true, Some(Role::Region)) if named => Tag::Section,
		(true, Some(Role::Search)) => Tag::Search,
		(true, Some(Role::Paragraph)) => Tag::Paragraph,

		(true, Some(Role::Separator)) if leaf => Tag::Rule,
		(true, _) => Tag::Div,

		(false, Some(Role::Heading)) => match aria.level {
			Some(level @ 1..=6) => Tag::Heading(level as u8),
			_ => Tag::Span,
		},

		(false, _) => Tag::Span,
	}
}

/// Whether a container or text node declares an interactive control role that
/// should join the tab order and activate on Enter/Space.
#[must_use]
pub fn custom_control(kind: NativeKind, aria: &Aria) -> bool {
	matches!(
		kind,
		NativeKind::View | NativeKind::ScrollView | NativeKind::Text | NativeKind::TextRun
	) && aria.role.is_some_and(Role::is_interactive)
}

fn implied_role(kind: NativeKind, tag: Tag) -> Option<Role> {
	match kind {
		NativeKind::Rive
		| NativeKind::Scene3d
		| NativeKind::Canvas
		| NativeKind::Video
		| NativeKind::Camera
		| NativeKind::Map
		| NativeKind::LivePhoto
		| NativeKind::Vector
		| NativeKind::HiddenInput => None,
		NativeKind::Form => Some(Role::Form),
		NativeKind::View | NativeKind::ScrollView | NativeKind::Text | NativeKind::TextRun => {
			tag.implied_role()
		}
		other => Role::implicit(other),
	}
}

/// Computes all `id`, `role`, `aria-*`, and `tabindex` attributes for one
/// element node.
#[must_use]
pub fn attributes(
	id: Option<String>,
	aria: &Aria,
	kind: NativeKind,
	tag: Tag,
	hidden: bool,
	is_custom_control: bool,
) -> Vec<(Cow<'static, str>, String)> {
	let mut attrs = Vec::new();

	let flag = |value: bool| Some(if value { "true" } else { "false" }.to_owned());
	let number = |value: f64| Some(value.to_string());
	let ids = |ids: &[String]| (!ids.is_empty()).then(|| ids.join(" "));

	push(&mut attrs, "id", id);
	push(
		&mut attrs,
		"role",
		aria.role
			.or_else(|| {
				matches!(
					kind,
					NativeKind::Rive
						| NativeKind::Scene3d
						| NativeKind::Canvas
						| NativeKind::Video
						| NativeKind::Camera
						| NativeKind::Map | NativeKind::LivePhoto
				)
				.then_some(Role::Img)
			})
			.filter(|role| Some(*role) != implied_role(kind, tag))
			.map(|role| role.wire_name().to_owned()),
	);
	push(&mut attrs, "aria-labelledby", ids(&aria.labelled_by));
	push(&mut attrs, "aria-description", aria.description.clone());
	push(&mut attrs, "aria-describedby", ids(&aria.described_by));
	push(
		&mut attrs,
		"aria-roledescription",
		aria.role_description.clone(),
	);
	push(
		&mut attrs,
		"aria-level",
		aria.level
			.filter(|_| !matches!(tag, Tag::Heading(_)))
			.map(|level| level.to_string()),
	);
	push(
		&mut attrs,
		"aria-posinset",
		aria.pos_in_set.map(|position| position.to_string()),
	);
	push(
		&mut attrs,
		"aria-setsize",
		aria.set_size.map(|size| size.to_string()),
	);
	push(
		&mut attrs,
		"aria-orientation",
		aria.orientation.map(|value| value.as_str().to_owned()),
	);
	push(&mut attrs, "aria-hidden", hidden.then(|| "true".to_owned()));
	push(&mut attrs, "aria-busy", aria.busy.and_then(flag));
	push(
		&mut attrs,
		"aria-checked",
		aria.checked.map(|value| value.as_str().to_owned()),
	);
	push(
		&mut attrs,
		"aria-pressed",
		aria.pressed.map(|value| value.as_str().to_owned()),
	);
	push(&mut attrs, "aria-selected", aria.selected.and_then(flag));
	push(&mut attrs, "aria-expanded", aria.expanded.and_then(flag));
	push(
		&mut attrs,
		"aria-current",
		aria.current.map(|value| value.as_str().to_owned()),
	);
	push(&mut attrs, "aria-modal", aria.modal.and_then(flag));
	push(&mut attrs, "aria-required", aria.required.and_then(flag));
	push(
		&mut attrs,
		"aria-invalid",
		aria.invalid.map(|value| value.as_str().to_owned()),
	);
	push(&mut attrs, "aria-readonly", aria.read_only.and_then(flag));
	push(&mut attrs, "aria-multiline", aria.multiline.and_then(flag));
	push(
		&mut attrs,
		"aria-haspopup",
		aria.has_popup.map(|value| value.as_str().to_owned()),
	);
	push(&mut attrs, "aria-valuenow", aria.value_now.and_then(number));
	push(&mut attrs, "aria-valuemin", aria.value_min.and_then(number));
	push(&mut attrs, "aria-valuemax", aria.value_max.and_then(number));
	push(&mut attrs, "aria-valuetext", aria.value_text.clone());
	push(
		&mut attrs,
		"aria-live",
		aria.live.map(|value| value.as_str().to_owned()),
	);
	push(&mut attrs, "aria-atomic", aria.atomic.and_then(flag));
	push(&mut attrs, "aria-controls", ids(&aria.controls));
	push(
		&mut attrs,
		"tabindex",
		aria.tab_index
			.map(|index| index.to_string())
			.or_else(|| is_custom_control.then(|| "0".to_owned())),
	);

	for (name, value) in &aria.extra {
		attrs.push((Cow::Owned(name.clone()), value.clone()));
	}

	attrs
}

/// The `dir` attribute of an element that sets its own writing direction. The
/// browser passes it down, mirrors rows and logical edges with it, and matches
/// `:dir()` against it, which the `direction` property alone does not do.
#[must_use]
pub const fn dir(direction: leptoskit_yoga::Direction) -> Option<&'static str> {
	match direction {
		leptoskit_yoga::Direction::Inherit => None,
		leptoskit_yoga::Direction::Ltr => Some("ltr"),
		leptoskit_yoga::Direction::Rtl => Some("rtl"),
	}
}

fn push(attrs: &mut Vec<(Cow<'static, str>, String)>, name: &'static str, value: Option<String>) {
	if let Some(value) = value {
		attrs.push((Cow::Borrowed(name), value));
	}
}

/// Maps `aria_labelled_by` ids to the single field each label names, so plain
/// `Text` labels render as `<label for="field-id">`.
#[derive(Debug, Clone, Default)]
pub struct Labels {
	fields: BTreeMap<String, Option<String>>,
}

impl Labels {
	/// Scans an entire element tree to collect all `<label for>` associations.
	#[must_use]
	pub fn collect(root: &Element) -> Self {
		let mut labels = Self::default();
		labels.scan(root);
		labels
	}

	fn scan(&mut self, element: &Element) {
		self.record(element);

		for child in &element.children {
			self.scan(child);
		}
	}

	/// Records any label association declared by `element`.
	pub fn record(&mut self, element: &Element) {
		if let Some((label, field)) = labelled_field(element) {
			self.fields
				.entry(label.to_owned())
				.and_modify(|target| *target = None)
				.or_insert_with(|| Some(field.to_owned()));
		}
	}

	/// Returns the target field id when this node should render as `<label>`.
	#[must_use]
	pub fn target(
		&self,
		kind: NativeKind,
		tag: Tag,
		props: &NativeProps,
		id: Option<&str>,
	) -> Option<String> {
		if kind != NativeKind::Text || tag != Tag::Span || props.aria().role.is_some() {
			return None;
		}

		self.fields.get(id?)?.as_deref().map(str::to_owned)
	}
}

fn labelled_field(element: &Element) -> Option<(&str, &str)> {
	if !matches!(
		element.kind,
		NativeKind::TextInput
			| NativeKind::TextArea
			| NativeKind::PasswordInput
			| NativeKind::Switch
			| NativeKind::Checkbox
			| NativeKind::Radio
			| NativeKind::Slider
			| NativeKind::Select
			| NativeKind::NumberInput
			| NativeKind::FileInput
			| NativeKind::ColorPicker
	) {
		return None;
	}

	let [label] = element.props.aria().labelled_by.as_slice() else {
		return None;
	};

	Some((label, element.props.id.as_deref()?))
}
