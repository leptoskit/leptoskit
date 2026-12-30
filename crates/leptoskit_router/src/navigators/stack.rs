//! Stack navigator: push/pop with optional modal and sheet presentations.

use std::sync::Arc;

use leptoskit_native::Element;
use leptoskit_native::components::Pressable;
use leptoskit_native::components::Text;
use leptoskit_native::components::View;

use crate::Render;
use crate::Routable;
use crate::Router;

/// How a stack presents a matched route.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Presentation {
	/// Ordinary push onto the stack.
	#[default]
	Push,
	/// Full-screen overlay above the previous route.
	Modal,
	/// Sheet-style overlay above the previous route.
	Sheet,
}

/// Native pop affordances the stack asks the host to honour.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum StackGesture {
	/// No extra chrome; Android system Back and `Router::back` still work.
	#[default]
	None,
	/// A leading edge hit target that pops when pressed. True interactive
	/// UIKit/AppKit pop needs host presentation and is not available yet.
	EdgeSwipe,
}

type PresentMatch<R> = Arc<dyn Fn(&R) -> bool + Send + Sync>;
type SurfaceRenderer = Arc<dyn Fn(Presentation, Element) -> Element + Send + Sync>;

/// A stack around a directory's screens.
#[derive(Clone)]
pub struct Stack<R> {
	gesture: StackGesture,
	back_title: String,
	presentations: Vec<(Presentation, PresentMatch<R>)>,
	surface: Option<SurfaceRenderer>,
}

impl<R> std::fmt::Debug for Stack<R> {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter
			.debug_struct("Stack")
			.field("gesture", &self.gesture)
			.field("back_title", &self.back_title)
			.field("presentations", &self.presentations.len())
			.field("surface", &self.surface.is_some())
			.finish()
	}
}

impl<R> Stack<R> {
	/// A push stack with no special presentations.
	pub fn new() -> Self {
		Self {
			gesture: StackGesture::None,
			back_title: "Back".to_owned(),
			presentations: Vec::new(),
			surface: None,
		}
	}
}

impl<R> Default for Stack<R> {
	fn default() -> Self {
		Self::new()
	}
}

impl<R> Stack<R>
where
	R: Routable + Clone + PartialEq + Send + Sync + 'static,
{
	/// Sets the pop gesture affordance.
	#[must_use]
	pub fn gesture(mut self, gesture: StackGesture) -> Self {
		self.gesture = gesture;
		self
	}

	/// Sets what a screen reader calls the [`StackGesture::EdgeSwipe`] target,
	/// for an app in another language. It is "Back" unless told otherwise.
	#[must_use]
	pub fn back_title(mut self, title: impl Into<String>) -> Self {
		self.back_title = title.into();
		self
	}

	/// Presents routes matching `matches` as `presentation` instead of a push.
	#[must_use]
	pub fn present(
		mut self,
		presentation: Presentation,
		matches: impl Fn(&R) -> bool + Send + Sync + 'static,
	) -> Self {
		self.presentations.push((presentation, Arc::new(matches)));
		self
	}

	/// Draws the layer a modal or sheet route sits on with `render`, which
	/// receives the presentation and the route's screen, instead of the
	/// built-in white layer. The stack still positions nothing for you: the
	/// returned element is the whole layer, placed over the dimmed previous
	/// route.
	#[must_use]
	pub fn surface(
		mut self,
		render: impl Fn(Presentation, Element) -> Element + Send + Sync + 'static,
	) -> Self {
		self.surface = Some(Arc::new(render));
		self
	}

	/// The presentation that applies to `route`, if any special one does.
	pub fn presentation_for(&self, route: &R) -> Presentation {
		self.presentations
			.iter()
			.find(|(_, matches)| matches(route))
			.map_or(Presentation::Push, |(presentation, _)| *presentation)
	}

	/// Wraps `children` with overlay chrome when the route is modal/sheet, and
	/// an edge hit target when [`StackGesture::EdgeSwipe`] is set.
	pub fn shell(&self, children: Element, navigation: &Router<R>, route: &R) -> Element
	where
		R: Render,
	{
		let presentation = self.presentation_for(route);
		let body = match presentation {
			Presentation::Push => children,
			Presentation::Modal | Presentation::Sheet => {
				overlay(children, navigation, presentation, self.surface.as_ref())
			}
		};

		match self.gesture {
			StackGesture::None => body,
			StackGesture::EdgeSwipe => edge_swipe(body, navigation, &self.back_title),
		}
	}
}

fn overlay<R>(
	children: Element,
	navigation: &Router<R>,
	presentation: Presentation,
	surface: Option<&SurfaceRenderer>,
) -> Element
where
	R: Routable + Clone + PartialEq + Send + Sync + Render + 'static,
{
	// `shell` only calls this for Modal and Sheet; Push shares Modal chrome if
	// it ever reaches here so both arms stay reachable from tests.
	let (layer_class, layer_id) = match presentation {
		Presentation::Sheet => (
			"absolute left-0 right-0 bottom-0 top-16 rounded-xl bg-white text-slate-900 dark:bg-slate-950 dark:text-slate-100",
			"stack-sheet",
		),
		Presentation::Modal | Presentation::Push => (
			"absolute inset-0 bg-white text-slate-900 dark:bg-slate-950 dark:text-slate-100",
			"stack-modal",
		),
	};
	let layer = match surface {
		Some(render) => render(presentation, children),
		None => View().class(layer_class).child(children),
	}
	.test_id(layer_id);

	if let Some(previous) = navigation.previous() {
		let under = previous.render(navigation);
		View()
			.class("flex-1")
			.test_id("stack-overlay")
			.child(View().class("flex-1 opacity-40").child(under))
			.child(layer)
	} else {
		View().class("flex-1").test_id(layer_id).child(layer)
	}
}

fn edge_swipe<R>(children: Element, navigation: &Router<R>, back_title: &str) -> Element
where
	R: Routable + Clone + PartialEq + Send + Sync + 'static,
{
	if !navigation.can_go_back() {
		return children;
	}

	let back = navigation.clone();
	View()
		.class("flex-1")
		.test_id("stack-edge-swipe")
		.child(children)
		.child(
			Pressable(back_title)
				.class("absolute start-0 top-0 bottom-0 w-4")
				.test_id("stack-edge-hit")
				.on_press(move || {
					back.back();
				})
				.child(Text(String::new())),
		)
}
