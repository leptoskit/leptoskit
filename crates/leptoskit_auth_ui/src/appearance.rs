//! How the screens look: colours, corners, and type, more classes for any
//! part, or none of the defaults at all.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::LazyLock;
use std::sync::OnceLock;

use leptoskit_reactive::provide_context;
use leptoskit_reactive::use_context;

use crate::Element;
use crate::Layout;
use crate::Variables;
use crate::merge::merge;

/// How the sign-in and account screens look. Cheap to clone.
///
/// ```
/// use leptoskit_auth_ui::Appearance;
/// use leptoskit_auth_ui::Element;
/// use leptoskit_auth_ui::Layout;
/// use leptoskit_auth_ui::Role;
/// use leptoskit_auth_ui::Variables;
///
/// let appearance = Appearance::default()
/// 	.variables(
/// 		Variables::default()
/// 			.color(Role::Primary, "#6c47ff", "#8b6dff")
/// 			.color(Role::PrimaryForeground, "#ffffff", "#ffffff")
/// 			.radius("0.75rem"),
/// 	)
/// 	.element(Element::Card, "border-0 p-10")
/// 	.element(Element::PrimaryButton, "rounded-full")
/// 	.layout(Layout::default().app_name("Acme").logo("/logo.svg", "Acme"));
///
/// // The app's corners replace the button's default ones.
/// assert!(appearance.class(Element::PrimaryButton).ends_with("rounded-full"));
/// assert!(!appearance.class(Element::PrimaryButton).contains("lk-auth-radius"));
/// ```
///
/// Classes an app gives a part are ordinary Tailwind classes, read when the
/// screen renders on every platform, so nothing has to scan the app for
/// them. They may also name a [`Role`](crate::Role), such as
/// `hover:bg-primary/80`, and `rounded-control` or `rounded-card`.
///
/// A default class gives way to an app class that sets the same properties
/// under the same variants or broader ones: `bg-violet-600` replaces the
/// default background in light and dark and on hover, with no `!important`.
/// An app class that sets only some of them refines the default instead:
/// `px-6` keeps the default `py-…`.
#[derive(Debug, Clone, Default)]
pub struct Appearance(Arc<Inner>);

#[derive(Debug, Clone, Default)]
struct Inner {
	variables: Variables,
	elements: BTreeMap<Element, String>,
	unstyled: bool,
	layout: Layout,
	resolved: OnceLock<Box<[String]>>,
}

impl Appearance {
	/// The default look, which follows the device between light and dark.
	#[must_use]
	pub fn new() -> Self {
		Self::default()
	}

	/// No default look at all: each part keeps only the classes it needs to
	/// work (which way it runs, what stretches), and the classes the app
	/// gives it with [`element`](Self::element) are the rest.
	#[must_use]
	pub fn unstyled() -> Self {
		Self::default().edit(|inner| inner.unstyled = true)
	}

	/// Draws the screens with `variables`.
	#[must_use]
	pub fn variables(self, variables: Variables) -> Self {
		self.edit(|inner| inner.variables = variables)
	}

	/// Gives `element` the classes `classes` as well as, or in place of,
	/// its defaults (see the type's notes). Calling it again for the same
	/// element adds more.
	#[must_use]
	pub fn element(self, element: Element, classes: impl AsRef<str>) -> Self {
		self.edit(|inner| {
			let extra = inner.elements.entry(element).or_default();
			for class in classes.as_ref().split_whitespace() {
				if !extra.is_empty() {
					extra.push(' ');
				}

				extra.push_str(class);
			}
		})
	}

	/// Shows `layout`'s logo, name, and links, and places the providers as
	/// it says.
	#[must_use]
	pub fn layout(self, layout: Layout) -> Self {
		self.edit(|inner| inner.layout = layout)
	}

	/// The classes `element` renders with.
	#[must_use]
	pub fn class(&self, element: Element) -> &str {
		let resolved = self.0.resolved.get_or_init(|| {
			Element::ALL
				.iter()
				.map(|element| self.0.resolve(*element))
				.collect()
		});
		&resolved[element as usize]
	}

	/// What the screens show besides their forms.
	#[must_use]
	pub fn get_layout(&self) -> &Layout {
		&self.0.layout
	}

	/// The colours, corners, and type.
	#[must_use]
	pub fn get_variables(&self) -> &Variables {
		&self.0.variables
	}

	/// Whether the default look is off.
	#[must_use]
	pub fn is_unstyled(&self) -> bool {
		self.0.unstyled
	}

	fn edit(mut self, change: impl FnOnce(&mut Inner)) -> Self {
		let inner = Arc::make_mut(&mut self.0);
		change(inner);
		inner.resolved = OnceLock::new();
		self
	}
}

impl Inner {
	fn resolve(&self, element: Element) -> String {
		let mut defaults = element.structure().to_owned();

		if !self.unstyled {
			defaults.push(' ');
			defaults.push_str(element.look());
		}

		if element == Element::Root
			&& let Some(font) = self.variables.font_class()
		{
			defaults.push(' ');
			defaults.push_str(&font);
		}

		let defaults = self.variables.expand(&defaults);
		let extra = self
			.elements
			.get(&element)
			.map(|classes| self.variables.expand(classes))
			.unwrap_or_default();

		merge(&defaults, &extra)
	}
}

static DEFAULT: LazyLock<Appearance> = LazyLock::new(Appearance::default);

/// Makes `appearance` the look of every screen below the current component.
/// Call it near the root, before the screens render.
pub fn provide_appearance(appearance: Appearance) {
	provide_context(appearance);
}

/// The appearance a screen draws with: the nearest one an ancestor provided
/// with [`provide_appearance`], or the default.
#[must_use]
pub fn use_appearance() -> Appearance {
	use_context::<Appearance>().unwrap_or_else(|| DEFAULT.clone())
}
