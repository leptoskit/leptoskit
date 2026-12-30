//! Labels and fields that keep their text inside an element's padding.
//!
//! Layout hands a widget its border box. A container's children are already
//! placed inside its padding, but a label or a field draws its own text, so
//! it has to leave the space itself. The app's text is written into fields
//! here too.

use std::cell::Cell;

use leptoskit_native::caret_in_new_text;
use leptoskit_yoga::Rect;
use objc2::DefinedClass;
use objc2::MainThreadMarker;
use objc2::MainThreadOnly;
use objc2::Message;
use objc2::define_class;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::NSObject;
use objc2_core_foundation::CGPoint;
use objc2_core_foundation::CGRect;
use objc2_core_foundation::CGSize;
use objc2_foundation::NSString;
use objc2_ui_kit::UIControl;
use objc2_ui_kit::UIEdgeInsets;
use objc2_ui_kit::UILabel;
use objc2_ui_kit::UIResponder;
use objc2_ui_kit::UITextField;
use objc2_ui_kit::UITextInput;
use objc2_ui_kit::UITextView;
use objc2_ui_kit::UIView;

/// The insets and the line padding of a new `UITextView`.
const AREA_INSETS: UIEdgeInsets = UIEdgeInsets {
	top: 8.0,
	left: 0.0,
	bottom: 8.0,
	right: 0.0,
};
const LINE_FRAGMENT_PADDING: f64 = 5.0;

/// The element's padding and borders; `None` leaves no space.
type Insets = Cell<Option<Rect<f32>>>;

fn inset(rect: CGRect, insets: &Insets) -> CGRect {
	let Some(insets) = insets.get() else {
		return rect;
	};
	let horizontal = f64::from(insets.left) + f64::from(insets.right);
	let vertical = f64::from(insets.top) + f64::from(insets.bottom);

	CGRect::new(
		CGPoint::new(
			rect.origin.x + f64::from(insets.left),
			rect.origin.y + f64::from(insets.top),
		),
		CGSize::new(
			(rect.size.width - horizontal).max(0.0),
			(rect.size.height - vertical).max(0.0),
		),
	)
}

define_class!(
	// SAFETY: UILabel is initialized through `initWithFrame:`, and the class
	// does not implement `Drop`.
	#[unsafe(super(UILabel, UIView, UIResponder, NSObject))]
	#[thread_kind = MainThreadOnly]
	#[ivars = Insets]
	/// A label that draws its text inside its padding.
	pub(crate) struct PaddedLabel;

	impl PaddedLabel {
		#[unsafe(method(drawTextInRect:))]
		fn draw_text(&self, rect: CGRect) {
			let rect = inset(rect, self.ivars());
			// SAFETY: UILabel implements the method with this signature.
			unsafe { msg_send![super(self), drawTextInRect: rect] }
		}
	}
);

impl PaddedLabel {
	pub(crate) fn new(mtm: MainThreadMarker) -> Retained<Self> {
		let this = Self::alloc(mtm).set_ivars(Cell::new(None));
		// SAFETY: `initWithFrame:` is UILabel's designated initializer.
		unsafe { msg_send![super(this), initWithFrame: CGRect::ZERO] }
	}

	pub(crate) fn set_insets(&self, insets: Option<Rect<f32>>) {
		if self.ivars().replace(insets) != insets {
			self.setNeedsDisplay();
		}
	}
}

define_class!(
	// SAFETY: UITextField is initialized through `initWithFrame:`, and the
	// class does not implement `Drop`.
	#[unsafe(super(UITextField, UIControl, UIView, UIResponder, NSObject))]
	#[thread_kind = MainThreadOnly]
	#[ivars = Insets]
	/// A field that keeps its text, its placeholder, and its caret inside its
	/// padding.
	pub(crate) struct PaddedField;

	impl PaddedField {
		#[unsafe(method(textRectForBounds:))]
		fn text_rect(&self, bounds: CGRect) -> CGRect {
			// SAFETY: UITextField implements the method with this signature.
			let natural = unsafe { msg_send![super(self), textRectForBounds: bounds] };
			inset(natural, self.ivars())
		}

		#[unsafe(method(editingRectForBounds:))]
		fn editing_rect(&self, bounds: CGRect) -> CGRect {
			// SAFETY: UITextField implements the method with this signature.
			let natural = unsafe { msg_send![super(self), editingRectForBounds: bounds] };
			inset(natural, self.ivars())
		}
	}
);

impl PaddedField {
	pub(crate) fn new(mtm: MainThreadMarker) -> Retained<Self> {
		let this = Self::alloc(mtm).set_ivars(Cell::new(None));
		// SAFETY: `initWithFrame:` is UITextField's designated initializer.
		unsafe { msg_send![super(this), initWithFrame: CGRect::ZERO] }
	}

	pub(crate) fn set_insets(&self, insets: Option<Rect<f32>>) {
		if self.ivars().replace(insets) != insets {
			self.setNeedsLayout();
		}
	}
}

/// Places a text view's text inside `insets`, or inside UIKit's own when
/// unset. Returns where its first line starts.
fn pad_area(text: &UITextView, insets: Option<Rect<f32>>) -> CGPoint {
	let inset = insets.map_or(AREA_INSETS, |insets| UIEdgeInsets {
		top: f64::from(insets.top),
		left: f64::from(insets.left),
		bottom: f64::from(insets.bottom),
		right: f64::from(insets.right),
	});
	let padding = if insets.is_some() {
		0.0
	} else {
		LINE_FRAGMENT_PADDING
	};
	let container = text.textContainer();

	if text.textContainerInset() != inset {
		text.setTextContainerInset(inset);
	}

	if container.lineFragmentPadding() != padding {
		container.setLineFragmentPadding(padding);
	}

	CGPoint::new(inset.left + padding, inset.top)
}

/// Places a placeholder where the text would be: inside the container's inset
/// and its line fragment padding, on as many lines as it needs.
pub(crate) fn fit_placeholder(text: &UITextView, placeholder: &UILabel, insets: Option<Rect<f32>>) {
	let origin = pad_area(text, insets);
	let right = text.textContainerInset().right + text.textContainer().lineFragmentPadding();
	let width = (text.bounds().size.width - origin.x - right).max(0.0);
	let height = placeholder
		.sizeThatFits(CGSize::new(width, f64::MAX))
		.height;

	placeholder.setFrame(CGRect::new(origin, CGSize::new(width, height)));
}

/// Writes the app's `value` into a text field, unless it holds that already.
pub(crate) fn write_field(field: &UITextField, value: &str) {
	let old = field
		.text()
		.map(|text| text.to_string())
		.unwrap_or_default();

	if old != value {
		let caret = caret(field);
		field.setText(Some(&NSString::from_str(value)));
		put_caret_back(field, caret, &old, value);
	}
}

/// Writes the app's `value` into a text area, unless it holds that already.
pub(crate) fn write_area(area: &UITextView, value: &str) {
	let old = area.text().to_string();

	if old != value {
		let caret = caret(area);
		area.setText(Some(&NSString::from_str(value)));
		put_caret_back(area, caret, &old, value);
	}
}

/// Where the caret is, in UTF-16 code units, while someone types in `input`.
fn caret<T: UITextInput + AsRef<UIResponder> + Message>(input: &T) -> Option<usize> {
	if !input.as_ref().isFirstResponder() {
		return None;
	}

	let selected = input.selectedTextRange()?;
	let caret = input.offsetFromPosition_toPosition(&input.beginningOfDocument(), &selected.end());

	usize::try_from(caret).ok()
}

/// Puts the caret back at the text being typed. `UIKit` moves it to the end of
/// a text that is written.
fn put_caret_back(
	input: &(impl UITextInput + Message),
	caret: Option<usize>,
	old: &str,
	new: &str,
) {
	let units = |text: &str| text.encode_utf16().collect::<Vec<_>>();
	let place = caret
		.map(|caret| caret_in_new_text(&units(old), caret, &units(new)))
		.and_then(|caret| isize::try_from(caret).ok())
		.and_then(|caret| input.positionFromPosition_offset(&input.beginningOfDocument(), caret));

	if let Some(place) = place {
		let range = input.textRangeFromPosition_toPosition(&place, &place);
		input.setSelectedTextRange(range.as_deref());
	}
}
