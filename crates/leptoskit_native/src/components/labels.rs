//! The words built-in components say by themselves.

use std::sync::Arc;

use leptoskit_reactive::provide_context;
use leptoskit_reactive::use_context;

/// The words the built-in components show, or give screen readers, without
/// being passed them. They are English until the app
/// [provides its own](provide_component_labels).
///
/// ```
/// use leptoskit_native::components::ComponentLabels;
///
/// let labels = ComponentLabels {
/// 	previous: "Anterior".to_owned(),
/// 	next: "Siguiente".to_owned(),
/// 	close: "Cerrar".to_owned(),
/// 	..ComponentLabels::default()
/// };
/// assert_eq!(labels.breadcrumb, "Breadcrumb");
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComponentLabels {
	/// What screen readers call a [`Breadcrumb`](super::Breadcrumb).
	pub breadcrumb: String,
	/// What screen readers call a [`Pagination`](super::Pagination).
	pub pagination: String,
	/// The button to the page before in a [`Pagination`](super::Pagination).
	pub previous: String,
	/// The button to the page after in a [`Pagination`](super::Pagination).
	pub next: String,
	/// The button that closes a [`Sheet`](super::Sheet).
	pub close: String,
	/// What screen readers call the place toasts show in.
	pub notifications: String,
	/// What screen readers call the button that closes a toast.
	pub dismiss_notification: String,
	/// What `TalkBack` calls a half-ticked box, or a toggle that is neither
	/// on nor off, before Android 16. Every other screen reader has a word of
	/// its own for it.
	pub partially_checked: String,
	/// What `TalkBack` calls a tab. Android has no word of its own for it, and
	/// would say "button".
	pub tab: String,
	/// What `TalkBack` calls a link, for the same reason.
	pub link: String,
}

impl Default for ComponentLabels {
	fn default() -> Self {
		Self {
			breadcrumb: "Breadcrumb".to_owned(),
			pagination: "Pagination".to_owned(),
			previous: "Previous".to_owned(),
			next: "Next".to_owned(),
			close: "Close".to_owned(),
			notifications: "Notifications".to_owned(),
			dismiss_notification: "Dismiss notification".to_owned(),
			partially_checked: "Partially checked".to_owned(),
			tab: "Tab".to_owned(),
			link: "Link".to_owned(),
		}
	}
}

#[derive(Clone)]
struct Provided(Arc<dyn Fn() -> ComponentLabels + Send + Sync>);

/// Gives the built-in components below the caller their words.
///
/// Call it where the app starts, beside its translations. `labels` runs each
/// time one of these components is built, so a component inside a closure
/// follows the signals `labels` reads, such as the current language.
///
/// ```
/// use leptoskit_native::components::ComponentLabels;
/// use leptoskit_native::components::Pagination;
/// use leptoskit_native::components::provide_component_labels;
/// use leptoskit_reactive::Owner;
///
/// Owner::new().with(|| {
/// 	provide_component_labels(|| {
/// 		ComponentLabels {
/// 			next: "Siguiente".to_owned(),
/// 			..ComponentLabels::default()
/// 		}
/// 	});
/// 	let pages = Pagination(1, 3, |_| {});
/// 	let next = pages.children.last().expect("a next button");
/// 	assert_eq!(next.props.text.as_deref(), Some("Siguiente"));
/// });
/// ```
pub fn provide_component_labels(labels: impl Fn() -> ComponentLabels + Send + Sync + 'static) {
	provide_context(Provided(Arc::new(labels)));
}

/// The words for a component that is being built now.
pub(crate) fn labels() -> ComponentLabels {
	provided_labels().unwrap_or_default()
}

/// The app's own words, if it has any.
pub(crate) fn provided_labels() -> Option<ComponentLabels> {
	use_context::<Provided>().map(|provided| (provided.0)())
}
