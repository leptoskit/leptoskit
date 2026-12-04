//! Event listeners that stay attached while the screen is built again.
//!
//! Tachys's `on` removes an element's listener and adds a new one whenever
//! the element is rebuilt, since it cannot tell one closure from another. A
//! screen is built again for every change, a scrolled list on every frame,
//! and every node inside a scroll view listens for scroll, because a scroll
//! event does not bubble. Each listener therefore crossed to the browser
//! twice per render, with a new function each time. Here the browser keeps
//! one function per element and event, which calls the handler the latest
//! render gave it.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use leptos::reactive::owner::Owner;
use leptos::tachys::html::attribute::Attribute;
use leptos::tachys::html::attribute::NamedAttributeKey;
use leptos::tachys::html::attribute::NextAttribute;
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;

/// What an element does with one kind of event.
type Handler = Arc<dyn Fn(web_sys::Event) + Send + Sync>;

/// Listens for `name` events on the element, calling `handler` with the
/// reactive owner of the render that made it, as `on` does.
pub(super) fn listen(
	name: &'static str,
	handler: impl Fn(web_sys::Event) + Send + Sync + 'static,
) -> Listen {
	Listen {
		name,
		current: Current {
			handler: Arc::new(handler),
			owner: Owner::current(),
		},
	}
}

/// An event listener the element keeps across rebuilds.
#[derive(Clone)]
pub(super) struct Listen {
	name: &'static str,
	current: Current,
}

/// The handler a listener calls, and the owner it runs under.
#[derive(Clone)]
struct Current {
	handler: Handler,
	owner: Option<Owner>,
}

impl Current {
	fn call(self, event: web_sys::Event) {
		match self.owner {
			Some(owner) => owner.with(|| (self.handler)(event)),
			None => (self.handler)(event),
		}
	}
}

/// The attached listener: the element, the event, the handler it calls now,
/// and the browser's function, which lives as long as the element's state.
pub(super) struct ListenState {
	element: web_sys::Element,
	name: &'static str,
	current: Rc<RefCell<Current>>,
	function: Closure<dyn FnMut(web_sys::Event)>,
}

impl Listen {
	fn attach(self, element: &web_sys::Element) -> ListenState {
		let current = Rc::new(RefCell::new(self.current));
		let calls = Rc::clone(&current);
		// The handler is taken out of the cell before it runs, so a handler
		// whose event rebuilds the screen can replace it.
		let function = Closure::<dyn FnMut(web_sys::Event)>::new(move |event| {
			let current = calls.borrow().clone();
			current.call(event);
		});

		// Adding a listener fails only for a name that is not a string, as
		// tachys's own listeners assume.
		let _ =
			element.add_event_listener_with_callback(self.name, function.as_ref().unchecked_ref());

		ListenState {
			element: element.clone(),
			name: self.name,
			current,
			function,
		}
	}
}

impl Attribute for Listen {
	type AsyncOutput = Self;
	type Cloneable = Self;
	type CloneableOwned = Self;
	type State = ListenState;

	const MIN_LENGTH: usize = 0;

	fn html_len(&self) -> usize {
		0
	}

	fn to_html(
		self,
		_buf: &mut String,
		_class: &mut String,
		_style: &mut String,
		_inner_html: &mut String,
	) {
	}

	fn hydrate<const FROM_SERVER: bool>(self, element: &web_sys::Element) -> Self::State {
		self.attach(element)
	}

	fn build(self, element: &web_sys::Element) -> Self::State {
		self.attach(element)
	}

	fn rebuild(self, state: &mut Self::State) {
		if self.name == state.name {
			*state.current.borrow_mut() = self.current;
			return;
		}

		let _ = state.element.remove_event_listener_with_callback(
			state.name,
			state.function.as_ref().unchecked_ref(),
		);
		*state = self.attach(&state.element);
	}

	fn into_cloneable(self) -> Self::Cloneable {
		self
	}

	fn into_cloneable_owned(self) -> Self::CloneableOwned {
		self
	}

	fn dry_resolve(&mut self) {}

	fn resolve(self) -> impl Future<Output = Self::AsyncOutput> + Send {
		std::future::ready(self)
	}

	fn keys(&self) -> Vec<NamedAttributeKey> {
		Vec::new()
	}
}

impl NextAttribute for Listen {
	type Output<NewAttr: Attribute> = (Self, NewAttr);

	fn add_any_attr<NewAttr: Attribute>(self, new_attr: NewAttr) -> Self::Output<NewAttr> {
		(self, new_attr)
	}
}
