//! Text cells and views that keep their text inside an element's padding.
//!
//! Layout hands a widget its border box. A container's children are already
//! placed inside its padding, but a label or a field draws its own text, so
//! its cell has to leave the space itself.

use std::cell::Cell;

use leptoskit_native::caret_in_new_text;
use leptoskit_yoga::Rect;
use objc2::DefinedClass;
use objc2::MainThreadMarker;
use objc2::MainThreadOnly;
use objc2::define_class;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::runtime::NSObject;
use objc2_app_kit::NSActionCell;
use objc2_app_kit::NSCell;
use objc2_app_kit::NSEvent;
use objc2_app_kit::NSResponder;
use objc2_app_kit::NSSecureTextFieldCell;
use objc2_app_kit::NSText;
use objc2_app_kit::NSTextField;
use objc2_app_kit::NSTextFieldCell;
use objc2_app_kit::NSTextView;
use objc2_app_kit::NSView;
use objc2_foundation::NSPoint;
use objc2_foundation::NSRange;
use objc2_foundation::NSRect;
use objc2_foundation::NSSize;
use objc2_foundation::NSString;

/// The space AppKit's own text view leaves beside its text.
const LINE_FRAGMENT_PADDING: f64 = 5.0;
/// The space a label or a field cell leaves beside its text, which a text
/// area inside the app's padding matches.
const CELL_PADDING: f64 = 2.0;

/// Where a cell puts its text.
#[derive(Debug, Default)]
pub(crate) struct TextBox {
	/// The element's padding and borders; `None` keeps the cell's own insets.
	insets: Cell<Option<Rect<f32>>>,
	/// Whether the cell holds one line, centered from top to bottom. AppKit
	/// draws it against the top edge, however tall the field is.
	centered: bool,
	/// Whether AppKit is placing the field editor in a rectangle that is
	/// already the text's.
	placed: Cell<bool>,
}

impl TextBox {
	fn text_rect(&self, cell: &NSCell, bounds: NSRect, natural: NSRect) -> NSRect {
		let mut rect = self
			.insets
			.get()
			.map_or(natural, |insets| inset(bounds, insets));

		if !self.centered {
			return rect;
		}

		let Some(font) = cell.font() else {
			return rect;
		};
		let line = (font.ascender() - font.descender() + font.leading()).ceil();
		let top = ((rect.size.height - line) / 2.0).floor();
		rect.origin.y += top;
		rect.size.height = (rect.size.height - top).max(line);

		rect
	}
}

fn inset(bounds: NSRect, insets: Rect<f32>) -> NSRect {
	let horizontal = f64::from(insets.left) + f64::from(insets.right);
	let vertical = f64::from(insets.top) + f64::from(insets.bottom);

	NSRect::new(
		NSPoint::new(
			bounds.origin.x + f64::from(insets.left),
			bounds.origin.y + f64::from(insets.top),
		),
		NSSize::new(
			(bounds.size.width - horizontal).max(0.0),
			(bounds.size.height - vertical).max(0.0),
		),
	)
}

/// Defines a text cell that lays its text out in its [`TextBox`].
macro_rules! text_cell {
	($(#[$doc:meta])* $name:ident: $($parent:ty),+) => {
		define_class!(
			// SAFETY:
			// - The superclass is a cell, initialized through `initTextCell:`.
			// - The ivars hold plain values without a destructor, so the
			//   bitwise copy `NSCell` makes of itself is sound.
			// - The class does not implement `Drop`.
			#[unsafe(super($($parent),+))]
			#[thread_kind = MainThreadOnly]
			#[ivars = TextBox]
			$(#[$doc])*
			pub(crate) struct $name;

			impl $name {
				#[unsafe(method(drawingRectForBounds:))]
				fn drawing_rect(&self, bounds: NSRect) -> NSRect {
					if self.ivars().placed.get() {
						return bounds;
					}

					// SAFETY: NSCell implements the method with this signature.
					let natural: NSRect =
						unsafe { msg_send![super(self), drawingRectForBounds: bounds] };
					self.ivars().text_rect(self, bounds, natural)
				}

				#[unsafe(method(editWithFrame:inView:editor:delegate:event:))]
				fn edit(
					&self,
					frame: NSRect,
					view: &NSView,
					editor: &NSText,
					delegate: Option<&AnyObject>,
					event: Option<&NSEvent>,
				) {
					let text = self.drawingRectForBounds(frame);
					self.ivars().placed.set(true);
					// SAFETY: NSCell implements the method with this signature.
					let () = unsafe {
						msg_send![
							super(self),
							editWithFrame: text,
							inView: view,
							editor: editor,
							delegate: delegate,
							event: event,
						]
					};
					self.ivars().placed.set(false);
				}

				#[unsafe(method(selectWithFrame:inView:editor:delegate:start:length:))]
				fn select(
					&self,
					frame: NSRect,
					view: &NSView,
					editor: &NSText,
					delegate: Option<&AnyObject>,
					start: isize,
					length: isize,
				) {
					let text = self.drawingRectForBounds(frame);
					self.ivars().placed.set(true);
					// SAFETY: NSCell implements the method with this signature.
					let () = unsafe {
						msg_send![
							super(self),
							selectWithFrame: text,
							inView: view,
							editor: editor,
							delegate: delegate,
							start: start,
							length: length,
						]
					};
					self.ivars().placed.set(false);
				}
			}
		);

		impl $name {
			fn new(mtm: MainThreadMarker, centered: bool) -> Retained<Self> {
				let this = Self::alloc(mtm).set_ivars(TextBox {
					centered,
					..TextBox::default()
				});
				// SAFETY: `initTextCell:` is a designated initializer of every
				// text cell and returns an instance of the receiver's class.
				unsafe { msg_send![super(this), initTextCell: &*NSString::new()] }
			}
		}
	};
}

text_cell!(
	/// The cell of a label or a plain text field.
	PlainTextCell: NSTextFieldCell, NSActionCell, NSCell, NSObject
);
text_cell!(
	/// The cell of a password field.
	SecureTextCell: NSSecureTextFieldCell, NSTextFieldCell, NSActionCell, NSCell, NSObject
);

/// Gives a new label a cell that wraps its text inside the label's padding.
pub(crate) fn wrap_inside_padding(label: &NSTextField, mtm: MainThreadMarker) {
	label.setCell(Some(&PlainTextCell::new(mtm, false)));
}

/// Gives a new field a cell that centers its one line inside its padding.
pub(crate) fn center_inside_padding(field: &NSTextField, secure: bool, mtm: MainThreadMarker) {
	if secure {
		let cell = SecureTextCell::new(mtm, true);
		cell.setScrollable(true);
		field.setCell(Some(&cell));
	} else {
		let cell = PlainTextCell::new(mtm, true);
		cell.setScrollable(true);
		field.setCell(Some(&cell));
	}
}

/// Writes the app's `value` into a text field, unless it holds that already.
pub(crate) fn write_field(field: &NSTextField, value: &str) {
	let old = field.stringValue().to_string();

	if old != value {
		let caret = field.currentEditor().map(|editor| caret(&editor));
		field.setStringValue(&NSString::from_str(value));

		if let Some(editor) = field.currentEditor() {
			put_caret_back(&editor, caret, &old, value);
		}
	}
}

/// Writes the app's `value` into a text area, unless it holds that already.
pub(crate) fn write_area(area: &NSText, value: &str) {
	let old = area.string().to_string();

	if old != value {
		let typed_in = area
			.window()
			.and_then(|window| window.firstResponder())
			.is_some_and(|first| std::ptr::addr_eq(&raw const *first, area));
		let caret = typed_in.then(|| caret(area));
		area.setString(&NSString::from_str(value));
		put_caret_back(area, caret, &old, value);
	}
}

/// Where the caret is, in UTF-16 code units.
fn caret(text: &NSText) -> usize {
	let selected = text.selectedRange();

	selected.location + selected.length
}

/// Puts the caret back at the text being typed. When a text is written, `AppKit`
/// leaves a field's caret as far along as it was, and moves an area's to the end.
fn put_caret_back(text: &NSText, caret: Option<usize>, old: &str, new: &str) {
	let units = |text: &str| text.encode_utf16().collect::<Vec<_>>();

	if let Some(caret) = caret {
		let caret = caret_in_new_text(&units(old), caret, &units(new));
		text.setSelectedRange(NSRange::new(caret, 0));
	}
}

/// Places a label's or a field's text inside `insets`.
pub(crate) fn set_insets(field: &NSTextField, insets: Option<Rect<f32>>) {
	let Some(cell) = field.cell() else {
		return;
	};
	let ivars = if let Some(cell) = cell.downcast_ref::<PlainTextCell>() {
		cell.ivars()
	} else if let Some(cell) = cell.downcast_ref::<SecureTextCell>() {
		cell.ivars()
	} else {
		return;
	};

	if ivars.insets.replace(insets) != insets {
		let view: &NSView = field;
		view.setNeedsDisplay(true);
	}
}

define_class!(
	// SAFETY: NSTextView is initialized through `initWithFrame:`, which creates
	// its text container. The class does not implement `Drop`.
	#[unsafe(super(NSTextView, NSText, NSView, NSResponder, NSObject))]
	#[thread_kind = MainThreadOnly]
	#[ivars = Cell<Option<Rect<f32>>>]
	/// A `TextArea`'s text view, whose padding can differ on every edge.
	pub(crate) struct AreaTextView;

	impl AreaTextView {
		#[unsafe(method(textContainerOrigin))]
		fn text_container_origin(&self) -> NSPoint {
			match self.ivars().get() {
				Some(insets) => NSPoint::new(f64::from(insets.left), f64::from(insets.top)),
				// SAFETY: NSTextView implements the method with this signature.
				None => unsafe { msg_send![super(self), textContainerOrigin] },
			}
		}

		/// Tab leaves the text for the next control, as in a form on the web.
		/// Option and Tab still type a tab.
		#[unsafe(method(insertTab:))]
		fn insert_tab(&self, _sender: Option<&AnyObject>) {
			if let Some(window) = self.window() {
				window.selectKeyViewFollowingView(self);
			}
		}

		#[unsafe(method(insertBacktab:))]
		fn insert_backtab(&self, _sender: Option<&AnyObject>) {
			if let Some(window) = self.window() {
				window.selectKeyViewPrecedingView(self);
			}
		}
	}
);

impl AreaTextView {
	pub(crate) fn new(mtm: MainThreadMarker) -> Retained<Self> {
		let this = Self::alloc(mtm).set_ivars(Cell::new(None));
		// SAFETY: `initWithFrame:` is an initializer of NSTextView that also
		// creates its text container.
		unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] }
	}

	/// Places the text inside `insets`, or inside AppKit's own when unset.
	/// Returns where its first line starts.
	pub(crate) fn set_insets(&self, insets: Option<Rect<f32>>) -> NSPoint {
		let padding = if insets.is_some() {
			CELL_PADDING
		} else {
			LINE_FRAGMENT_PADDING
		};

		if self.ivars().replace(insets) != insets {
			let size = insets.map_or(NSSize::ZERO, |insets| {
				NSSize::new(
					f64::from(insets.left + insets.right) / 2.0,
					f64::from(insets.top + insets.bottom) / 2.0,
				)
			});
			self.setTextContainerInset(size);

			// SAFETY: a text view created by `initWithFrame:` owns a text
			// container.
			if let Some(container) = unsafe { self.textContainer() } {
				container.setLineFragmentPadding(padding);
			}

			self.invalidateTextContainerOrigin();
		}

		let origin = self.textContainerOrigin();
		// The placeholder is a label, whose cell leaves its own space.
		NSPoint::new(origin.x + padding - CELL_PADDING, origin.y)
	}
}
