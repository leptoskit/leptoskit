//! The handlers each element answers for, found from the element when an
//! event arrives.
//!
//! A scroll, and a control's change, go to the handlers of the node it
//! happened on and then to each ancestor's, as on the native renderers. The
//! browser does not bubble a scroll, and a control's change is its own, so
//! each node used to hold its ancestors' handlers as the render that built it
//! saw them: every node inside a scroll view listened for scroll with its own
//! copy of the chain. Here an element with handlers carries a number that
//! names its entry in a table, which each render rewrites in place, and an
//! event walks the DOM from its target and calls the handlers each element
//! has now.

use std::cell::RefCell;

use leptos::reactive::owner::Owner;
use leptos::tachys::html::attribute::Attribute;
use leptos::tachys::html::attribute::NamedAttributeKey;
use leptos::tachys::html::attribute::NextAttribute;

use super::Handlers;
use super::dispatch;
use crate::EventOutcome;
use crate::NativeEvent;

/// The property of an element that names its entry: the entry's index, plus
/// its generation times 2³², so an element left over from an entry that was
/// let go never finds the entry that took its place.
#[cfg(target_arch = "wasm32")]
const PROPERTY: &str = "__lkHandlers";

/// The attribute that marks the render root, where a walk stops.
const ROOT: &str = "data-lk-root";

/// The handlers of one element, and the reactive owner of the render that
/// gave them, which they run under.
#[derive(Clone)]
#[cfg_attr(
	not(target_arch = "wasm32"),
	expect(
		dead_code,
		reason = "only a browser has events to look handlers up for"
	)
)]
struct Entry {
	handlers: Handlers,
	owner: Option<Owner>,
}

/// One place in the table.
#[derive(Default)]
struct Place {
	generation: u32,
	entry: Option<Entry>,
}

#[derive(Default)]
struct Table {
	places: Vec<Place>,
	/// Places no element holds.
	free: Vec<u32>,
}

impl Table {
	fn take(&mut self, entry: Entry) -> (u32, u32) {
		let index = self.free.pop().unwrap_or_else(|| {
			let index = u32::try_from(self.places.len()).expect("fewer than 2³² elements");
			self.places.push(Place::default());
			index
		});
		let place = &mut self.places[index as usize];
		place.entry = Some(entry);
		(index, place.generation)
	}

	fn release(&mut self, index: u32) {
		let place = &mut self.places[index as usize];
		place.entry = None;
		place.generation = place.generation.wrapping_add(1) & GENERATIONS;
		self.free.push(index);
	}

	#[cfg_attr(
		not(target_arch = "wasm32"),
		expect(
			dead_code,
			reason = "only a browser has events to look handlers up for"
		)
	)]
	fn get(&self, index: u32, generation: u32) -> Option<(Handlers, Option<Owner>)> {
		let place = self.places.get(index as usize)?;
		let entry = place.entry.as_ref()?;
		(place.generation == generation).then(|| (entry.handlers.clone(), entry.owner.clone()))
	}
}

/// The generations a place counts through: 21 bits, so a generation and an
/// index fit a JavaScript number exactly.
const GENERATIONS: u32 = (1 << 21) - 1;

thread_local! {
	static TABLE: RefCell<Table> = RefCell::new(Table::default());
}

#[cfg(target_arch = "wasm32")]
thread_local! {
	/// [`PROPERTY`], made once.
	static KEY: wasm_bindgen::JsValue = wasm_bindgen::JsValue::from_str(PROPERTY);
}

/// Records an element's handlers, so events below it find them.
pub(super) fn register(handlers: Option<Handlers>) -> Register {
	Register {
		entry: handlers.map(|handlers| Entry {
			handlers,
			owner: Owner::current(),
		}),
	}
}

/// The attribute that records an element's handlers.
#[derive(Clone)]
pub(super) struct Register {
	entry: Option<Entry>,
}

/// The element and the place its handlers hold, while it has any.
pub(super) struct RegisterState {
	element: web_sys::Element,
	place: Option<u32>,
}

impl Drop for RegisterState {
	fn drop(&mut self) {
		if let Some(index) = self.place {
			TABLE.with_borrow_mut(|table| table.release(index));
		}
	}
}

impl Register {
	fn attach(self, element: &web_sys::Element) -> RegisterState {
		let mut state = RegisterState {
			element: element.clone(),
			place: None,
		};
		self.update(&mut state);
		state
	}

	fn update(self, state: &mut RegisterState) {
		match (self.entry, state.place) {
			(Some(entry), Some(index)) => {
				TABLE.with_borrow_mut(|table| {
					table.places[index as usize].entry = Some(entry);
				});
			}
			(Some(entry), None) => {
				let (index, generation) = TABLE.with_borrow_mut(|table| table.take(entry));
				mark(&state.element, index, generation);
				state.place = Some(index);
			}
			(None, Some(index)) => {
				// The element keeps its place, empty, for handlers it
				// gains later.
				TABLE.with_borrow_mut(|table| table.places[index as usize].entry = None);
			}
			(None, None) => {}
		}
	}
}

/// Names `index` on the element.
fn mark(element: &web_sys::Element, index: u32, generation: u32) {
	#[cfg(target_arch = "wasm32")]
	{
		let value = f64::from(generation) * f64::from(1_u32 << 16) * f64::from(1_u32 << 16)
			+ f64::from(index);
		// Setting a property of an element does not fail.
		let _ = KEY.with(|key| {
			web_sys::js_sys::Reflect::set(element, key, &wasm_bindgen::JsValue::from_f64(value))
		});
	}

	#[cfg(not(target_arch = "wasm32"))]
	let _ = (element, index, generation);
}

/// The handlers `element` has now, and the owner they run under.
fn handlers(element: &web_sys::Element) -> Option<(Handlers, Option<Owner>)> {
	#[cfg(target_arch = "wasm32")]
	{
		let value = KEY
			.with(|key| web_sys::js_sys::Reflect::get(element, key))
			.ok()?
			.as_f64()?;
		let wide = f64::from(1_u32 << 16) * f64::from(1_u32 << 16);
		#[expect(
			clippy::cast_possible_truncation,
			clippy::cast_sign_loss,
			reason = "the value is one `mark` wrote: whole, and below 2⁵³"
		)]
		let (index, generation) = ((value % wide) as u32, (value / wide) as u32);
		TABLE.with_borrow(|table| table.get(index, generation))
	}

	#[cfg(not(target_arch = "wasm32"))]
	{
		let _ = element;
		None
	}
}

/// Runs `native` through the handlers of `from` and then of each ancestor
/// up to the render root, until one handles it, as the native renderers
/// bubble an event. With `event`, a handled event also stops there in the
/// DOM.
pub(super) fn bubble(
	from: &web_sys::Element,
	native: &NativeEvent,
	event: Option<&web_sys::Event>,
) -> EventOutcome {
	let mut next = Some(from.clone());

	while let Some(element) = next {
		if let Some((handlers, owner)) = handlers(&element) {
			let outcome = run(&handlers, owner, native, event);

			if outcome == EventOutcome::Handled {
				return outcome;
			}
		}

		if element.has_attribute(ROOT) {
			break;
		}

		next = element.parent_element();
	}

	EventOutcome::Unhandled
}

/// The handlers of `from`, or of its nearest ancestor that has any, up to
/// the render root, and the owner they run under.
pub(super) fn nearest(from: &web_sys::Element) -> Option<(Handlers, Option<Owner>)> {
	let mut next = Some(from.clone());

	while let Some(element) = next {
		if let Some(found) = handlers(&element) {
			return Some(found);
		}

		if element.has_attribute(ROOT) {
			return None;
		}

		next = element.parent_element();
	}

	None
}

/// Runs `native` through `handlers` under `owner`.
pub(super) fn run(
	handlers: &Handlers,
	owner: Option<Owner>,
	native: &NativeEvent,
	event: Option<&web_sys::Event>,
) -> EventOutcome {
	let call = || match event {
		Some(event) => dispatch(handlers, native, event),
		None => super::run(handlers, native),
	};

	match owner {
		Some(owner) => owner.with(call),
		None => call(),
	}
}

impl Attribute for Register {
	type AsyncOutput = Self;
	type Cloneable = Self;
	type CloneableOwned = Self;
	type State = RegisterState;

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
		self.update(state);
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

impl NextAttribute for Register {
	type Output<NewAttr: Attribute> = (Self, NewAttr);

	fn add_any_attr<NewAttr: Attribute>(self, new_attr: NewAttr) -> Self::Output<NewAttr> {
		(self, new_attr)
	}
}
