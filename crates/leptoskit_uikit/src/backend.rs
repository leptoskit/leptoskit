//! UIKit mutation application and native widget ownership.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use leptoskit_native::Capitalize;
use leptoskit_native::Color;
use leptoskit_native::Keyboard;
use leptoskit_native::Mutation;
use leptoskit_native::MutationList;
use leptoskit_native::NativeBackend;
use leptoskit_native::NativeKind;
use leptoskit_native::NativeProps;
use leptoskit_native::Overlay;
use leptoskit_native::Progress;
use leptoskit_native::SharedTextMeasurer;
use leptoskit_native::SubmitLabel;
use leptoskit_native::TextContent;
use leptoskit_native::TextStyle;
use leptoskit_yoga::NodeId;
use objc2::MainThreadMarker;
use objc2::MainThreadOnly;
use objc2::Message;
use objc2::rc::Retained;
use objc2::rc::autoreleasepool;
use objc2::runtime::NSObjectProtocol;
use objc2::runtime::ProtocolObject;
use objc2::runtime::Sel;
use objc2::sel;
use objc2_core_foundation::CGPoint;
use objc2_core_foundation::CGRect;
use objc2_core_foundation::CGSize;
use objc2_foundation::NSNumber;
use objc2_foundation::NSString;
use objc2_foundation::NSURL;
use objc2_quartz_core::CABasicAnimation;
use objc2_quartz_core::CAMediaTiming;
use objc2_ui_kit::NSObjectUIAccessibility;
use objc2_ui_kit::UIAccessibilityTraitButton;
use objc2_ui_kit::UIAccessibilityTraitNotEnabled;
use objc2_ui_kit::UIAccessibilityTraitSelected;
use objc2_ui_kit::UIActivityIndicatorView;
use objc2_ui_kit::UIActivityIndicatorViewStyle;
use objc2_ui_kit::UIButton;
use objc2_ui_kit::UIButtonType;
use objc2_ui_kit::UIColor;
use objc2_ui_kit::UIControl;
use objc2_ui_kit::UIControlEvents;
use objc2_ui_kit::UIControlState;
use objc2_ui_kit::UIFont;
use objc2_ui_kit::UIImage;
use objc2_ui_kit::UIImageView;
use objc2_ui_kit::UIKeyboardType;
use objc2_ui_kit::UILabel;
use objc2_ui_kit::UIProgressView;
use objc2_ui_kit::UIProgressViewStyle;
use objc2_ui_kit::UIReturnKeyType;
use objc2_ui_kit::UIScrollView;
use objc2_ui_kit::UIScrollViewContentInsetAdjustmentBehavior;
use objc2_ui_kit::UISlider;
use objc2_ui_kit::UISwitch;
use objc2_ui_kit::UITextAutocapitalizationType;
use objc2_ui_kit::UITextAutocorrectionType;
use objc2_ui_kit::UITextContentType;
use objc2_ui_kit::UITextContentTypeEmailAddress;
use objc2_ui_kit::UITextContentTypeNewPassword;
use objc2_ui_kit::UITextContentTypePassword;
use objc2_ui_kit::UITextContentTypeUsername;
use objc2_ui_kit::UITextField;
use objc2_ui_kit::UITextInput;
use objc2_ui_kit::UITextInputTraits;
use objc2_ui_kit::UITextSpellCheckingType;
use objc2_ui_kit::UITextView;
use objc2_ui_kit::UIUserInterfaceStyle;
use objc2_ui_kit::UIView;
use objc2_ui_kit::UIViewContentMode;
use objc2_ui_kit::UIViewController;
use objc2_ui_kit::UIVisualEffectView;

use crate::events::ActionTarget;
use crate::events::ContentButton;
use crate::events::ControlledSlider;
use crate::events::EventListener;
use crate::events::EventSink;
use crate::events::RadioButton;
use crate::events::RadioMember;
use crate::events::show_placeholder;
use crate::events::slider_coordinate;
use crate::events::visible;
use crate::measure::UIKitTextMeasurer;
use crate::measure::font;
use crate::overlay::FocusTarget;
use crate::overlay::Presented;
use crate::overlay::Turns;
use crate::text::alignment;
use crate::text::attributed;
use crate::text_box::PaddedField;
use crate::text_box::PaddedLabel;
use crate::text_box::fit_placeholder;
use crate::text_box::write_area;
use crate::text_box::write_field;
use crate::vector::VectorLayers;

/// Renders an existing shared mutation stream as UIKit views and controls.
///
/// Create, access, commit, and drop this backend on the main thread. Mount its
/// root view in an application-owned view controller, or use
/// [`Self::open_window`]. Programmatic changes suppress delegate callbacks.
/// User proposals restore the latest committed value after the listener
/// returns, even after replacement.
pub struct UIKitBackend {
	mtm: MainThreadMarker,
	widgets: Vec<Option<Widget>>,
	sink: Rc<EventSink>,
	dark: Option<bool>,
	applying: bool,
	animations_active: Cell<bool>,
	/// Every live `Modal` and `Popover`, in the order they were created.
	overlays: Vec<NodeId>,
	/// The overlays that wait for another to leave the screen.
	turns: Rc<Turns>,
	/// The scroll views given a new offset, scrolled once the batch's
	/// layout says how far each one can go.
	scrolls: Vec<NodeId>,
	/// The control under the `VoiceOver` cursor that became the selected one
	/// of its group in this batch, or stopped being it.
	rechosen: Option<Retained<UIView>>,
}

impl std::fmt::Debug for UIKitBackend {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter
			.debug_struct("UIKitBackend")
			.field("widgets", &self.widgets.iter().flatten().count())
			.finish_non_exhaustive()
	}
}

struct Widget {
	id: NodeId,
	kind: NativeKind,
	view: Retained<UIView>,
	control: Control,
	props: NativeProps,
	children: Vec<NodeId>,
	/// The node this one was inserted into. An overlay's view is not in its
	/// parent's view, so this is how it finds the controller to show over.
	parent: Option<NodeId>,
	/// The glass or blur behind the children, when the props ask for one,
	/// and the backdrop it shows.
	backdrop: Option<(Retained<UIVisualEffectView>, leptoskit_native::Backdrop)>,
}

enum Control {
	Plain,
	/// A `Modal` or `Popover`, which UIKit presents in a controller of its
	/// own.
	Overlay(Presented),
	Label(Retained<PaddedLabel>),
	Button {
		button: Retained<UIButton>,
		target: Retained<ActionTarget>,
	},
	Switch {
		switch: Retained<UISwitch>,
		target: Retained<ActionTarget>,
	},
	Slider {
		slider: Retained<UISlider>,
		target: Retained<ActionTarget>,
	},
	Input {
		field: Retained<PaddedField>,
		target: Retained<ActionTarget>,
	},
	/// A multi-line text view, and the placeholder label drawn over it
	/// while it is empty: `UITextView` has no placeholder of its own.
	Area {
		text: Retained<UITextView>,
		placeholder: Retained<UILabel>,
		target: Retained<ActionTarget>,
	},
	Image {
		image: Retained<UIImageView>,
		source: Option<String>,
	},
	Scroll {
		scroll: Retained<UIScrollView>,
		target: Retained<ActionTarget>,
	},
	Progress {
		progress: Retained<UIProgressView>,
		fill: Retained<UIView>,
		animating: Cell<bool>,
	},
	Activity(Retained<UIActivityIndicatorView>),
	Vector(VectorLayers),
}

impl Widget {
	/// Whether UIKit presents this widget above the screen, so its view
	/// never goes into its parent's.
	const fn is_overlay(&self) -> bool {
		matches!(self.control, Control::Overlay(_))
	}

	/// How the widget takes focus. Without a name to focus, UIKit moves
	/// `VoiceOver` into a presentation by itself.
	fn focus_target(&self) -> FocusTarget {
		FocusTarget {
			view: self.view.clone(),
			text: matches!(self.control, Control::Input { .. } | Control::Area { .. }),
		}
	}

	/// What a `Modal` or `Popover` was last told to show.
	fn overlay(&self) -> Option<&Overlay> {
		self.props.overlay.as_ref().filter(|_| self.is_overlay())
	}

	fn target(&self) -> Option<&ActionTarget> {
		match &self.control {
			Control::Button { target, .. }
			| Control::Switch { target, .. }
			| Control::Slider { target, .. }
			| Control::Input { target, .. }
			| Control::Area { target, .. }
			| Control::Scroll { target, .. } => Some(target),
			_ => None,
		}
	}

	fn deactivate(&self) {
		if let Some(target) = self.target() {
			target.invalidate();
		}

		if let Some(control) = self.view.downcast_ref::<UIControl>() {
			// SAFETY: Removing all registered target/actions leaves retained,
			// detached controls inert before their node and target disappear.
			unsafe {
				control.removeTarget_action_forControlEvents(
					None,
					None,
					UIControlEvents::AllEvents,
				);
			}
		}

		match &self.control {
			Control::Switch { switch, .. } => {
				// SAFETY: The switch's owned target is about to be invalidated.
				unsafe {
					switch.removeTarget_action_forControlEvents(
						None,
						None,
						UIControlEvents::AllEvents,
					);
				}
			}
			Control::Input { field, .. } => field.setDelegate(None),
			Control::Area { text, .. } => {
				// SAFETY: Clearing the weak delegate during teardown is valid.
				unsafe {
					text.setDelegate(None);
				}
			}
			Control::Scroll { scroll, .. } => {
				// SAFETY: Clearing the weak delegate during teardown is valid.
				unsafe {
					scroll.setDelegate(None);
				}
			}
			Control::Activity(indicator) => indicator.stopAnimating(),
			Control::Progress { fill, .. } => fill.layer().removeAllAnimations(),
			_ => {}
		}
	}
}

impl UIKitBackend {
	/// Creates a backend which uses independent Core Text measurement.
	pub fn new(mtm: MainThreadMarker) -> Self {
		Self {
			mtm,
			widgets: Vec::new(),
			sink: Rc::new(EventSink::default()),
			dark: None,
			applying: false,
			animations_active: Cell::new(true),
			overlays: Vec::new(),
			turns: Rc::default(),
			scrolls: Vec::new(),
			rechosen: None,
		}
	}

	/// The proof that this backend belongs to the UI thread.
	pub fn main_thread_marker(&self) -> MainThreadMarker {
		self.mtm
	}

	pub(crate) fn suppress_events(&self) -> crate::events::Suppression {
		self.sink.suppress()
	}

	pub(crate) fn pause_animations(&self) {
		self.animations_active.set(false);

		for widget in self.widgets.iter().flatten() {
			match &widget.control {
				Control::Activity(indicator) => indicator.stopAnimating(),
				Control::Progress {
					fill, animating, ..
				} => {
					fill.layer().removeAllAnimations();
					animating.set(false);
				}
				_ => {}
			}
		}
	}

	pub(crate) fn resume_animations(&self) {
		self.animations_active.set(true);
	}

	/// Fits every `TextArea`'s placeholder to the system's new fonts. Layout
	/// measures all other text again, but knows nothing of a placeholder.
	pub(crate) fn refit_placeholders(&self) {
		for widget in self.widgets.iter().flatten() {
			if let Control::Area {
				text, placeholder, ..
			} = &widget.control
			{
				// SAFETY: the setter receives a live, non-null object.
				unsafe {
					placeholder.setFont(Some(&font(widget.props.text_style())));
				}
				fit_placeholder(text, placeholder, widget.props.content_insets);
			}
		}
	}

	/// Replaces the listener. Callbacks may synchronously rebuild the surface.
	pub fn set_event_listener(&mut self, listener: Option<EventListener>) {
		self.sink.set_listener(listener);
	}

	/// A live node's actual UIKit view. Retaining it does not retain its node.
	pub fn view(&self, id: NodeId) -> Option<&UIView> {
		self.widgets
			.get(id.index())
			.and_then(Option::as_ref)
			.filter(|widget| widget.id == id)
			.map(|widget| &*widget.view)
	}

	fn widget(&self, id: NodeId) -> &Widget {
		self.widgets
			.get(id.index())
			.and_then(Option::as_ref)
			.filter(|widget| widget.id == id)
			.expect("mutation references a live UIKit node")
	}

	fn widget_mut(&mut self, id: NodeId) -> &mut Widget {
		self.widgets
			.get_mut(id.index())
			.and_then(Option::as_mut)
			.filter(|widget| widget.id == id)
			.expect("mutation references a live UIKit node")
	}

	fn build(&self, id: NodeId, kind: NativeKind) -> Widget {
		let frame = CGRect::ZERO;
		let target = || ActionTarget::new(self.mtm, id, kind, Rc::clone(&self.sink));

		let (view, control) = match kind {
			NativeKind::Text | NativeKind::TextRun | NativeKind::RichText => {
				let label = PaddedLabel::new(self.mtm);
				label.setNumberOfLines(0);
				label.setLineBreakMode(objc2_ui_kit::NSLineBreakMode::ByWordWrapping);
				(
					label.clone().into_super().into_super(),
					Control::Label(label),
				)
			}
			NativeKind::Button
			| NativeKind::Checkbox
			| NativeKind::Radio
			| NativeKind::Pressable => {
				let target = target();
				let button = self.build_button(kind, &target);
				(
					button.clone().into_super().into_super(),
					Control::Button { button, target },
				)
			}
			NativeKind::Switch => {
				let view = UIView::initWithFrame(UIView::alloc(self.mtm), frame);
				let switch = UISwitch::initWithFrame(UISwitch::alloc(self.mtm), frame);
				let target = target();
				connect(
					&switch,
					&target,
					sel!(activate:),
					UIControlEvents::ValueChanged,
				);
				view.addSubview(&switch);
				(view, Control::Switch { switch, target })
			}
			NativeKind::Slider => {
				let target = target();
				let slider = ControlledSlider::new(self.mtm, &target).into_super();
				slider.setMinimumValue(0.0);
				slider.setMaximumValue(1.0);
				connect(
					&slider,
					&target,
					sel!(activate:),
					UIControlEvents::ValueChanged,
				);
				(
					slider.clone().into_super().into_super(),
					Control::Slider { slider, target },
				)
			}
			NativeKind::TextInput | NativeKind::PasswordInput | NativeKind::NumberInput => {
				build_input(self.mtm, kind, target())
			}
			NativeKind::TextArea => build_area(self.mtm, frame, target()),
			NativeKind::Image | NativeKind::Rive => {
				let image = UIImageView::initWithFrame(UIImageView::alloc(self.mtm), frame);
				image.setContentMode(UIViewContentMode::ScaleAspectFit);
				(
					image.clone().into_super(),
					Control::Image {
						image,
						source: None,
					},
				)
			}
			NativeKind::ScrollView => {
				let scroll = UIScrollView::initWithFrame(UIScrollView::alloc(self.mtm), frame);
				scroll.setContentInsetAdjustmentBehavior(
					UIScrollViewContentInsetAdjustmentBehavior::Never,
				);
				// VoiceOver goes by place on the screen, and a scrolled page lies
				// under the bars around it: all of the page comes before what is
				// beside it.
				scroll.setShouldGroupAccessibilityChildren(true, self.mtm);
				let target = target();
				// SAFETY: Widget owns the delegate while this scroll view
				// lives.
				unsafe {
					scroll.setDelegate(Some(ProtocolObject::from_ref(&*target)));
				}
				(
					scroll.clone().into_super(),
					Control::Scroll { scroll, target },
				)
			}
			NativeKind::LinearProgressIndicator => {
				let view = UIView::initWithFrame(UIView::alloc(self.mtm), frame);
				let progress = UIProgressView::initWithProgressViewStyle(
					UIProgressView::alloc(self.mtm),
					UIProgressViewStyle::Default,
				);
				let fill = UIView::initWithFrame(UIView::alloc(self.mtm), frame);
				view.addSubview(&progress);
				view.addSubview(&fill);
				progress.setIsAccessibilityElement(false, self.mtm);
				view.setClipsToBounds(true);
				(
					view,
					Control::Progress {
						progress,
						fill,
						animating: Cell::new(false),
					},
				)
			}
			NativeKind::ActivityIndicator => {
				let indicator = UIActivityIndicatorView::initWithActivityIndicatorStyle(
					UIActivityIndicatorView::alloc(self.mtm),
					UIActivityIndicatorViewStyle::Medium,
				);
				indicator.setHidesWhenStopped(true);
				(indicator.clone().into_super(), Control::Activity(indicator))
			}
			NativeKind::Vector => (
				UIView::initWithFrame(UIView::alloc(self.mtm), frame),
				Control::Vector(VectorLayers::default()),
			),
			// A 3D scene draws in the generated hosts' Swift and Kotlin renderers,
			// and a canvist editor has no native host yet; this backend holds
			// their place as an empty view.
			NativeKind::View
			| NativeKind::Form
			| NativeKind::HiddenInput
			| NativeKind::Select
			| NativeKind::FileInput
			| NativeKind::ColorPicker
			| NativeKind::Custom(_)
			| NativeKind::Scene3d
			| NativeKind::Canvas
			| NativeKind::Video
			| NativeKind::Camera
			| NativeKind::Map
			| NativeKind::LivePhoto
			| NativeKind::CanvistEditor => (
				UIView::initWithFrame(UIView::alloc(self.mtm), frame),
				Control::Plain,
			),
			NativeKind::Modal | NativeKind::Popover => self.build_overlay(id, kind),
		};

		if let Some(dark) = self.dark {
			view.setOverrideUserInterfaceStyle(appearance(dark));

			if let Control::Overlay(presented) = &control {
				presented.set_appearance(appearance(dark));
			}
		}

		Widget {
			id,
			kind,
			view,
			control,
			props: NativeProps::default(),
			children: Vec::new(),
			parent: None,
			backdrop: None,
		}
	}

	/// The view of a `Modal` or `Popover`, inside the controller UIKit
	/// presents for it.
	fn build_overlay(&self, id: NodeId, kind: NativeKind) -> (Retained<UIView>, Control) {
		let view = UIView::initWithFrame(UIView::alloc(self.mtm), CGRect::ZERO);
		let popover = kind == NativeKind::Popover;
		let presented = Presented::new(self.mtm, id, &self.sink, &self.turns, popover, &view);
		(view, Control::Overlay(presented))
	}

	/// The button class for a pressable, radio, checkbox, or plain button,
	/// already wired to its action target.
	fn build_button(&self, kind: NativeKind, target: &ActionTarget) -> Retained<UIButton> {
		let button = if kind == NativeKind::Pressable {
			ContentButton::new(self.mtm).into_super()
		} else if kind == NativeKind::Radio {
			RadioButton::new(self.mtm, target).into_super()
		} else {
			UIButton::buttonWithType(
				if kind == NativeKind::Button {
					UIButtonType::System
				} else {
					UIButtonType::Custom
				},
				self.mtm,
			)
		};

		connect(
			&button,
			target,
			sel!(activate:),
			UIControlEvents::PrimaryActionTriggered,
		);

		if matches!(kind, NativeKind::Button | NativeKind::Pressable) {
			// These are the events on which UIKit sets and clears the
			// button's highlight, so `active:` styles follow it.
			connect(
				&button,
				target,
				sel!(pressIn:),
				UIControlEvents::TouchDown | UIControlEvents::TouchDragEnter,
			);
			connect(
				&button,
				target,
				sel!(pressOut:),
				UIControlEvents::TouchDragExit
					| UIControlEvents::TouchUpInside
					| UIControlEvents::TouchUpOutside
					| UIControlEvents::TouchCancel,
			);
		}

		button
	}

	fn refresh(&mut self) {
		self.refresh_scrolls();
		self.scroll_to_offsets();
		self.refresh_radios();

		for widget in self.widgets.iter_mut().flatten() {
			sync_enabled(widget);
			hide_under_content_button(widget, self.mtm);
			sync_control(&self.animations_active, self.mtm, widget);
		}
	}

	/// Sizes every scroll view to the area its children occupy.
	fn refresh_scrolls(&self) {
		for widget in self.widgets.iter().flatten() {
			if let Control::Scroll { scroll, .. } = &widget.control {
				let mut size = widget.view.bounds().size;

				for child in &widget.children {
					let frame = self.widget(*child).view.frame();
					size.width = size.width.max(frame.origin.x + frame.size.width);
					size.height = size.height.max(frame.origin.y + frame.size.height);
				}

				scroll.setContentSize(size);
			}
		}
	}

	/// Scrolls each scroll view that was given a new offset, as far as its
	/// content allows.
	fn scroll_to_offsets(&mut self) {
		for id in std::mem::take(&mut self.scrolls) {
			let Some(widget) = self.widgets.get(id.index()).and_then(Option::as_ref) else {
				continue;
			};
			let (Some(offset), Control::Scroll { scroll, .. }) =
				(widget.props.scroll_offset, &widget.control)
			else {
				continue;
			};
			let visible = widget.view.bounds().size;

			let extent = scroll.contentSize();
			let point = CGPoint::new(
				f64::from(offset.x).clamp(0.0, (extent.width - visible.width).max(0.0)),
				f64::from(offset.y).clamp(0.0, (extent.height - visible.height).max(0.0)),
			);
			let animated = offset.animated
				&& self.animations_active.get()
				&& UIView::areAnimationsEnabled(self.mtm);
			scroll.setContentOffset_animated(point, animated);
		}
	}

	/// Registers the radio buttons, so a group keeps only the chosen one.
	fn refresh_radios(&mut self) {
		let children: std::collections::HashSet<_> = self
			.widgets
			.iter()
			.flatten()
			.flat_map(|widget| widget.children.iter().copied())
			.collect();
		let mut pending: Vec<_> = self
			.widgets
			.iter()
			.flatten()
			.filter(|widget| !children.contains(&widget.id))
			.map(|widget| widget.id)
			.collect();
		let mut radios = Vec::new();

		while let Some(node) = pending.pop() {
			let widget = self.widget(node);
			pending.extend(widget.children.iter().rev().copied());

			if widget.kind == NativeKind::Radio
				&& let Control::Button { button, target } = &widget.control
			{
				radios.push(RadioMember {
					button: objc2::rc::Weak::new(button),
					target: objc2::rc::Weak::new(target),
				});
			}
		}

		self.sink.set_radios(radios);
	}

	/// A named view reads as one element only while it holds nothing else.
	fn refresh_element(&self, id: NodeId) {
		let widget = self.widget(id);

		if matches!(widget.control, Control::Plain) {
			crate::accessibility::apply_container(
				&widget.view,
				&widget.props,
				!widget.children.is_empty(),
				self.mtm,
			);
		}
	}

	fn refresh_unbatched(&mut self) {
		if !self.applying {
			self.refresh();
		}
	}
}

/// Disables a control whose ancestors disable interaction.
fn sync_enabled(widget: &Widget) {
	let Some(control) = widget.view.downcast_ref::<UIControl>() else {
		return;
	};
	let mut enabled = widget.props.enabled.unwrap_or(true);
	let mut parent = widget.view.superview();

	while let Some(view) = parent {
		enabled &= view.isUserInteractionEnabled();
		parent = view.superview();
	}

	control.setEnabled(enabled);
}

/// Hides a widget under a content button, so the button takes the tap.
fn hide_under_content_button(widget: &Widget, mtm: MainThreadMarker) {
	let mut parent = widget.view.superview();

	while let Some(view) = parent {
		if view.downcast_ref::<ContentButton>().is_some() {
			widget.view.setUserInteractionEnabled(false);
			widget.view.setAccessibilityElementsHidden(true, mtm);
			widget.view.setIsAccessibilityElement(false, mtm);

			return;
		}

		parent = view.superview();
	}
}

/// Keeps a widget's native control in step with its props.
fn sync_control(animations_active: &Cell<bool>, mtm: MainThreadMarker, widget: &mut Widget) {
	let available = visible(&widget.view) && animations_active.get();
	let width = widget.view.bounds().size.width;
	let widget_progress = widget.props.progress.unwrap_or_default();

	match &mut widget.control {
		Control::Activity(indicator) => {
			let mut requested = animations_active.get()
				&& widget.props.running.unwrap_or(true)
				&& !widget.props.hidden.unwrap_or(false)
				&& widget.props.opacity.unwrap_or(1.0) > 0.01;
			let mut parent = indicator.superview();

			while let Some(view) = parent {
				requested &= visible(&view);
				parent = view.superview();
			}
			if requested {
				indicator.startAnimating();
			} else {
				indicator.stopAnimating();
			}

			indicator.setAccessibilityElementsHidden(!requested, mtm);
		}
		Control::Switch { switch, .. } => {
			let mut enabled = widget.props.enabled.unwrap_or(true);
			let mut parent = switch.superview();

			while let Some(view) = parent {
				enabled &= view.isUserInteractionEnabled();
				parent = view.superview();
			}

			switch.setEnabled(enabled);
		}
		Control::Progress {
			progress,
			fill,
			animating,
		} => {
			sync_progress(progress, fill, animating, available, widget_progress, width);
		}
		_ => {}
	}
}

/// Shows the progress bar or its sweep, and animates the sweep while asked.
fn sync_progress(
	progress: &UIProgressView,
	fill: &UIView,
	animating: &Cell<bool>,
	available: bool,
	value: Progress,
	width: f64,
) {
	let indeterminate = matches!(value, Progress::Indeterminate);
	progress.setHidden(indeterminate);
	fill.setHidden(!indeterminate);

	if available && indeterminate && !animating.get() {
		let animation = CABasicAnimation::animationWithKeyPath(Some(&NSString::from_str(
			"transform.translation.x",
		)));
		animation.setDuration(1.2);
		animation.setRepeatCount(f32::INFINITY);
		// SAFETY: A translation-x animation expects NSNumber values.
		unsafe {
			animation.setFromValue(Some(&NSNumber::new_f64(0.0)));
			animation.setToValue(Some(&NSNumber::new_f64(width * 1.4)));
			fill.layer().addAnimation_forKey(
				&animation,
				Some(&NSString::from_str("leptoskit.indeterminate")),
			);
		}
		animating.set(true);
	} else if (!available || !indeterminate) && animating.get() {
		fill.layer().removeAllAnimations();

		animating.set(false);
	}
}

fn connect(control: &UIControl, target: &ActionTarget, selector: Sel, event: UIControlEvents) {
	// SAFETY: The selector names an ActionTarget method with this UIControl
	// sender. The owning Widget retains the target until registration is
	// removed.
	unsafe {
		control.addTarget_action_forControlEvents(Some(target), selector, event);
	}
}

fn appearance(dark: bool) -> UIUserInterfaceStyle {
	if dark {
		UIUserInterfaceStyle::Dark
	} else {
		UIUserInterfaceStyle::Light
	}
}

pub(crate) fn color(color: Color) -> Retained<UIColor> {
	UIColor::colorWithRed_green_blue_alpha(
		f64::from(color.red()) / 255.0,
		f64::from(color.green()) / 255.0,
		f64::from(color.blue()) / 255.0,
		f64::from(color.alpha()) / 255.0,
	)
}

fn sync_corner_radius(view: &UIView, requested: Option<f32>) {
	let size = view.bounds().size;
	view.layer().setCornerRadius(
		f64::from(requested.unwrap_or(0.0))
			.max(0.0)
			.min(size.width / 2.0)
			.min(size.height / 2.0),
	);
}

fn apply_props(widget: &mut Widget, props: &NativeProps, mtm: MainThreadMarker) {
	let view = &widget.view;
	let foreground = props.color.map_or_else(UIColor::labelColor, color);
	let enabled = props.enabled.unwrap_or(true);
	view.setOpaque(false);
	// A sheet dims the screen behind it, so the backdrop a modal draws on the
	// web has nothing to cover here.
	let background = props
		.background
		.filter(|_| widget.kind != NativeKind::Modal);
	view.setBackgroundColor(Some(&background.map_or_else(UIColor::clearColor, color)));
	view.setHidden(props.hidden.unwrap_or(false));
	view.setAlpha(f64::from(props.opacity.unwrap_or(1.0)));

	view.setUserInteractionEnabled(enabled);

	view.setSemanticContentAttribute(
		if props.text_style().direction == leptoskit_yoga::Direction::Rtl {
			objc2_ui_kit::UISemanticContentAttribute::ForceRightToLeft
		} else {
			objc2_ui_kit::UISemanticContentAttribute::ForceLeftToRight
		},
	);
	view.setClipsToBounds(
		props.clip.unwrap_or(false)
			|| props.corner_radius.unwrap_or(0.0) > 0.0
			|| matches!(
				widget.kind,
				NativeKind::LinearProgressIndicator | NativeKind::ScrollView
			),
	);
	sync_corner_radius(view, props.corner_radius);
	view.layer()
		.setBorderWidth(f64::from(props.border_width.unwrap_or(0.0)));
	// SAFETY: UIColor supplies a valid retained CGColor for Core Animation.
	unsafe {
		view.layer().setBorderColor(
			props
				.border_color
				.map(color)
				.map(|color| color.CGColor())
				.as_deref(),
		);
		view.setTintColor(Some(&foreground));
	}

	view.setAccessibilityLabel(
		props
			.accessibility_label
			.as_ref()
			.map(|text| NSString::from_str(text))
			.as_deref(),
		mtm,
	);
	crate::accessibility::apply(view, props, widget.kind, mtm);

	if let Some(control) = view.downcast_ref::<UIControl>() {
		control.setEnabled(enabled);
	}

	if let Some(target) = widget.target() {
		target.sync(props);
	}

	let font = font(props.text_style());

	match &mut widget.control {
		Control::Plain | Control::Overlay(_) => {
			crate::accessibility::apply_container(view, props, !widget.children.is_empty(), mtm);
		}
		Control::Label(label) => {
			label.setAttributedText(Some(&attributed(
				props.text.as_deref().unwrap_or_default(),
				props.text_style(),
				&foreground,
			)));
			label.setTextAlignment(alignment(props.text_style()));
			label.set_insets(props.content_insets);
		}
		Control::Button { button, .. } => {
			apply_button_props(button, widget.kind, props, &foreground, &font, mtm);
		}
		Control::Switch { switch, .. } => {
			switch.setOn(props.checked.unwrap_or(false));
			switch.setEnabled(enabled);
			switch.setOnTintColor(props.color.map(color).as_deref());
			switch.setAccessibilityLabel(
				props
					.accessibility_label
					.as_ref()
					.map(|text| NSString::from_str(text))
					.as_deref(),
				mtm,
			);
			view.setIsAccessibilityElement(false, mtm);
		}
		Control::Slider { slider, .. } => {
			let state = props.slider.unwrap_or_default();
			slider.setValue(slider_coordinate(state));
			let announced = props
				.aria()
				.value_text
				.as_deref()
				.map_or_else(|| state.value().to_string(), str::to_owned);
			slider.setAccessibilityValue(Some(&NSString::from_str(&announced)), mtm);
		}
		Control::Input { field, .. } => {
			apply_input_props(field, &widget.props, props, widget.kind, &foreground, &font);
		}
		Control::Area {
			text, placeholder, ..
		} => apply_area_props(text, placeholder, &widget.props, props, &foreground, &font),
		Control::Image { image, source } => {
			if source != &props.source {
				let loaded = props.source.as_deref().and_then(load_image);
				image.setImage(loaded.as_deref());
				source.clone_from(&props.source);
			}

			crate::accessibility::apply_picture(view, props, mtm);
		}
		Control::Vector(layers) => {
			if widget.props.drawing != props.drawing {
				layers.draw(view, props.drawing.as_ref());
			}

			crate::accessibility::apply_picture(view, props, mtm);
		}
		Control::Scroll { scroll, .. } => {
			scroll.setScrollEnabled(enabled);
		}
		Control::Progress { progress, fill, .. } => {
			apply_progress_props(view, progress, fill, props, &foreground, mtm);
		}
		Control::Activity(indicator) => {
			// SAFETY: The owned UIKit color has the expected UIColor type.
			unsafe {
				indicator.setColor(Some(&foreground));
			}
			indicator.setIsAccessibilityElement(true, mtm);
			if props.accessibility_label.is_none() {
				indicator.setAccessibilityLabel(Some(&NSString::from_str("Loading")), mtm);
			}
		}
	}

	if let Some((text, _)) = props.aria().news(widget.props.aria(), widget.kind) {
		crate::accessibility::announce(text);
	}

	if props.backdrop.is_some() || widget.backdrop.is_some() {
		crate::backdrop::sync(&widget.view, &mut widget.backdrop, props.backdrop, mtm);
	}

	widget.props.clone_from(props);
}

fn apply_button_props(
	button: &UIButton,
	kind: NativeKind,
	props: &NativeProps,
	foreground: &UIColor,
	font: &UIFont,
	mtm: MainThreadMarker,
) {
	let toggle = matches!(kind, NativeKind::Checkbox | NativeKind::Radio);
	let enabled = props.enabled.unwrap_or(true);
	button.setSelected(props.checked.unwrap_or(false));
	button.setTitle_forState(
		props
			.text
			.as_ref()
			.filter(|_| kind != NativeKind::Pressable)
			.map(|text| NSString::from_str(text))
			.as_deref(),
		UIControlState::Normal,
	);
	button.setTitleColor_forState(Some(foreground), UIControlState::Normal);

	if let Some(label) = button.titleLabel() {
		unsafe {
			label.setFont(Some(font));
		}
	}

	if toggle {
		let mixed = kind == NativeKind::Checkbox && props.indeterminate();
		let (off, on) = if kind == NativeKind::Radio {
			("circle", "largecircle.fill.circle")
		} else if mixed {
			("minus.square.fill", "minus.square.fill")
		} else {
			("square", "checkmark.square.fill")
		};

		button.setImage_forState(
			UIImage::systemImageNamed(&NSString::from_str(off)).as_deref(),
			UIControlState::Normal,
		);
		button.setImage_forState(
			UIImage::systemImageNamed(&NSString::from_str(on)).as_deref(),
			UIControlState::Selected,
		);
		let checked = props.checked.unwrap_or(false);
		// SAFETY: UIKit exports immutable accessibility bit flags.
		let traits = unsafe {
			// A radio button is the selected one of its group, and a checkbox
			// is on or off as a switch is.
			UIAccessibilityTraitButton
				| if kind != NativeKind::Radio {
					crate::accessibility::toggle_button()
				} else if checked {
					UIAccessibilityTraitSelected
				} else {
					0
				} | if enabled {
				0
			} else {
				UIAccessibilityTraitNotEnabled
			}
		};
		button.setAccessibilityTraits(traits, mtm);
		let value = (kind != NativeKind::Radio).then(|| {
			NSString::from_str(if mixed {
				"2"
			} else if checked {
				"1"
			} else {
				"0"
			})
		});
		button.setAccessibilityValue(value.as_deref(), mtm);
	}
}

/// Masks passwords and prevents keyboard correction or capitalization.
fn apply_password_traits(field: &UITextField) {
	field.setSecureTextEntry(true);
	// SAFETY: each selector is a forwarded setter taking one NSInteger.
	unsafe {
		send_integer_traits(
			field,
			&[
				(sel!(setAutocorrectionType:), UITextAutocorrectionType::No.0),
				(sel!(setSpellCheckingType:), UITextSpellCheckingType::No.0),
				(
					sel!(setAutocapitalizationType:),
					UITextAutocapitalizationType::None.0,
				),
			],
		);
	}
}

/// Sends the `UITextInputTraits` setters objc2's direct Method lookup cannot
/// validate, one `NSInteger` each.
///
/// # Safety
///
/// Every selector must be a forwarded setter that takes one `NSInteger` and
/// returns void, and the field must remain alive on the main thread through
/// each synchronous send.
unsafe fn send_integer_traits(field: &objc2::runtime::NSObject, traits: &[(Sel, isize)]) {
	// SAFETY: each selector is checked before the send, which takes one
	// NSInteger and returns void. The field remains alive on the main thread
	// throughout each synchronous send.
	unsafe {
		let send: unsafe extern "C-unwind" fn(&objc2::runtime::NSObject, Sel, isize) =
			std::mem::transmute(objc2::ffi::objc_msgSend as unsafe extern "C-unwind" fn());

		for (selector, value) in traits {
			assert!(
				field.respondsToSelector(*selector),
				"the text control must support {selector}"
			);
			send(field, *selector, *value);
		}
	}
}

/// The keyboard layout a field asks for, from its `keyboard` prop.
fn keyboard_type(kind: NativeKind, keyboard: Option<Keyboard>) -> UIKeyboardType {
	match keyboard {
		// The keyboard Safari shows for one: the pads have no minus sign.
		None if kind == NativeKind::NumberInput => UIKeyboardType::NumbersAndPunctuation,
		Some(Keyboard::Email) => UIKeyboardType::EmailAddress,
		Some(Keyboard::Number) => UIKeyboardType::NumberPad,
		Some(Keyboard::Decimal) => UIKeyboardType::DecimalPad,
		Some(Keyboard::Phone) => UIKeyboardType::PhonePad,
		Some(Keyboard::Url) => UIKeyboardType::URL,
		Some(Keyboard::Search) => UIKeyboardType::WebSearch,
		// No picker: the ISO text's digits and separators.
		Some(Keyboard::Date | Keyboard::Time | Keyboard::DateTime) => {
			UIKeyboardType::NumbersAndPunctuation
		}
		Some(Keyboard::Text) | None => UIKeyboardType::Default,
	}
}

/// How the keyboard capitalizes typing, from the `capitalize` prop.
fn autocapitalization(capitalize: Option<Capitalize>) -> UITextAutocapitalizationType {
	match capitalize {
		Some(Capitalize::None) => UITextAutocapitalizationType::None,
		Some(Capitalize::Words) => UITextAutocapitalizationType::Words,
		Some(Capitalize::Characters) => UITextAutocapitalizationType::AllCharacters,
		// Sentence capitalization is also UIKit's default for a field that
		// asks for nothing.
		Some(Capitalize::Sentences) | None => UITextAutocapitalizationType::Sentences,
	}
}

/// What the return key is named, from the `submit_label` prop.
fn return_key(submit_label: Option<SubmitLabel>) -> UIReturnKeyType {
	match submit_label {
		Some(SubmitLabel::Done) => UIReturnKeyType::Done,
		Some(SubmitLabel::Go) => UIReturnKeyType::Go,
		Some(SubmitLabel::Next) => UIReturnKeyType::Next,
		Some(SubmitLabel::Search) => UIReturnKeyType::Search,
		Some(SubmitLabel::Send) => UIReturnKeyType::Send,
		None => UIReturnKeyType::Default,
	}
}

/// A single-line text field, secure for `PasswordInput`, whose edits and
/// submissions go to `target`.
fn build_input(
	mtm: MainThreadMarker,
	kind: NativeKind,
	target: Retained<ActionTarget>,
) -> (Retained<UIView>, Control) {
	let field = PaddedField::new(mtm);

	if kind == NativeKind::PasswordInput {
		apply_password_traits(&field);
	}

	field.setDelegate(Some(ProtocolObject::from_ref(&*target)));
	connect(
		&field,
		&target,
		sel!(edit:),
		UIControlEvents::EditingChanged,
	);
	(
		field.clone().into_super().into_super().into_super(),
		Control::Input { field, target },
	)
}

/// A multi-line text view whose edits go to `target`, with the label that
/// stands in for its placeholder.
fn build_area(
	mtm: MainThreadMarker,
	frame: CGRect,
	target: Retained<ActionTarget>,
) -> (Retained<UIView>, Control) {
	let text = UITextView::initWithFrame(UITextView::alloc(mtm), frame);
	// SAFETY: `ActionTarget` conforms to `UITextViewDelegate`, and the widget
	// keeps the target alive while the view can message it.
	unsafe {
		text.setDelegate(Some(ProtocolObject::from_ref(&*target)));
	}
	// A label ignores touches, so they reach the text view.
	let placeholder = UILabel::initWithFrame(UILabel::alloc(mtm), frame);
	placeholder.setNumberOfLines(0);
	text.addSubview(&placeholder);
	(
		text.clone().into_super().into_super(),
		Control::Area {
			text,
			placeholder,
			target,
		},
	)
}

/// Applies a `TextArea`'s value, hints, and placeholder, given the props it
/// had `before`.
fn apply_area_props(
	text: &UITextView,
	placeholder: &UILabel,
	before: &NativeProps,
	props: &NativeProps,
	foreground: &UIColor,
	font: &UIFont,
) {
	if let Some(value) = props.field_text_after(before) {
		write_area(text, value);
	}

	text.setFont(Some(font));
	text.setTextColor(Some(foreground));
	text.setTextAlignment(alignment(props.text_style()));
	// A read-only or disabled view refuses edits; only a disabled one also
	// refuses selection.
	let enabled = props.enabled.unwrap_or(true);
	text.setEditable(enabled && props.read_only != Some(true));
	text.setSelectable(enabled);

	if props.is_custom_drawn() {
		text.setBackgroundColor(Some(&UIColor::clearColor()));
	}

	let (correction, spelling) = if props.autocorrect == Some(false) {
		(UITextAutocorrectionType::No, UITextSpellCheckingType::No)
	} else {
		(
			UITextAutocorrectionType::Default,
			UITextSpellCheckingType::Default,
		)
	};

	// SAFETY: every selector is a `UITextInputTraits` setter taking one
	// NSInteger, which `UITextView` implements.
	unsafe {
		send_integer_traits(
			text,
			&[
				(
					sel!(setAutocapitalizationType:),
					autocapitalization(props.capitalize).0,
				),
				(sel!(setAutocorrectionType:), correction.0),
				(sel!(setSpellCheckingType:), spelling.0),
			],
		);
	}

	placeholder.setText(
		props
			.placeholder
			.as_ref()
			.map(|text| NSString::from_str(text))
			.as_deref(),
	);
	placeholder.setTextAlignment(alignment(props.text_style()));
	// SAFETY: both setters receive a live, non-null object.
	unsafe {
		placeholder.setFont(Some(font));
		placeholder.setTextColor(Some(&placeholder_color(props)));
	}
	fit_placeholder(text, placeholder, props.content_insets);

	show_placeholder(text);
}

/// How strongly a placeholder shows its field's text color, as in
/// `leptoskit_appkit`.
const PLACEHOLDER_OPACITY: f64 = 0.45;

/// The text color, faded, so the placeholder reads on any background the app
/// paints. Without a text color it is the system's placeholder color, which
/// adapts to the appearance as the text does.
fn placeholder_color(props: &NativeProps) -> Retained<UIColor> {
	props
		.color
		.map_or_else(UIColor::placeholderTextColor, |text| {
			color(text)
				.colorWithAlphaComponent(PLACEHOLDER_OPACITY * f64::from(text.alpha()) / 255.0)
		})
}

fn apply_input_props(
	field: &PaddedField,
	before: &NativeProps,
	props: &NativeProps,
	kind: NativeKind,
	foreground: &UIColor,
	font: &UIFont,
) {
	field.set_insets(props.content_insets);

	if let Some(value) = props.field_text_after(before) {
		write_field(field, value);
	}
	let style = TextStyle {
		line_height: None,
		..props.text_style()
	};
	let placeholder = props
		.placeholder
		.as_deref()
		.map(|text| attributed(text, style, &placeholder_color(props)));
	field.setAttributedPlaceholder(placeholder.as_deref());
	let selector = sel!(setTextContentType:);
	assert!(
		field.respondsToSelector(selector),
		"UITextField must support {selector}"
	);
	// UIKit forwards this setter, so objc2's direct Method lookup cannot
	// validate it. SAFETY: the public setter takes an optional NSString and
	// returns void; both objects remain alive for the synchronous message.
	unsafe {
		let send: unsafe extern "C-unwind" fn(&UITextField, Sel, Option<&NSString>) =
			std::mem::transmute(objc2::ffi::objc_msgSend as unsafe extern "C-unwind" fn());
		send(field, selector, content_type(props.text_content()));
	}

	// Keyboard shape, capitalization, correction, and the return key's name
	// are forwarded `UITextInputTraits`, which objc2's direct Method lookup
	// cannot find: send their documented NSInteger ABI. A password field
	// already pins its own correction and capitalization when it is built,
	// and masking is the one keyboard shape that matters there.
	if kind != NativeKind::PasswordInput {
		let mut traits = vec![
			(
				sel!(setKeyboardType:),
				keyboard_type(kind, props.keyboard).0,
			),
			(
				sel!(setAutocapitalizationType:),
				autocapitalization(props.capitalize).0,
			),
		];

		// Unset or `true` hands correction back to the platform's default,
		// so a field that turns `autocorrect(false)` off again recovers it.
		let (correction, spelling) = if props.autocorrect == Some(false) {
			(UITextAutocorrectionType::No, UITextSpellCheckingType::No)
		} else {
			(
				UITextAutocorrectionType::Default,
				UITextSpellCheckingType::Default,
			)
		};

		traits.push((sel!(setAutocorrectionType:), correction.0));
		traits.push((sel!(setSpellCheckingType:), spelling.0));

		if let Some(label) = props.submit_label {
			traits.push((sel!(setReturnKeyType:), return_key(Some(label)).0));
		}

		// SAFETY: every selector is a forwarded setter taking one NSInteger.
		unsafe { send_integer_traits(field, &traits) };
	}

	field.setFont(Some(font));
	field.setTextColor(Some(foreground));

	field.setTextAlignment(alignment(props.text_style()));
	let beginning = field.beginningOfDocument();
	let end = field.endOfDocument();

	if let Some(range) = field.textRangeFromPosition_toPosition(&beginning, &end) {
		field.setBaseWritingDirection_forRange(
			if props.text_style().direction == leptoskit_yoga::Direction::Rtl {
				objc2_ui_kit::NSWritingDirection::RightToLeft
			} else {
				objc2_ui_kit::NSWritingDirection::LeftToRight
			},
			&range,
		);
	}
}

/// The content type that tells autofill and password managers what a field
/// holds, from its `autocomplete` hint.
fn content_type(content: Option<TextContent>) -> Option<&'static UITextContentType> {
	// SAFETY: UIKit exports immutable content-type strings.
	content.map(|content| unsafe {
		match content {
			TextContent::Username => UITextContentTypeUsername,
			TextContent::Email => UITextContentTypeEmailAddress,
			TextContent::CurrentPassword => UITextContentTypePassword,
			TextContent::NewPassword => UITextContentTypeNewPassword,
		}
	})
}

/// Loads an image from the app's bundled `asset://` folder, a bundle
/// `resource://` name, a local `file:` URL, or a plain path. Other URL
/// schemes, and file URLs naming a remote host, load nothing. A bundled
/// asset that is missing is reported through
/// [`leptoskit_native::asset::report_missing`].
fn load_image(source: &str) -> Option<Retained<UIImage>> {
	if let Some(loaded) = leptoskit_native::asset::load_bundled(source, |path| {
		UIImage::imageWithContentsOfFile(&NSString::from_str(&path.to_string_lossy()))
	}) {
		return loaded;
	}

	if let Some(name) = source.strip_prefix("resource://") {
		return UIImage::imageNamed(&NSString::from_str(name));
	}

	if source.starts_with("file:") {
		let url = NSURL::URLWithString(&NSString::from_str(source))?;

		if !url.isFileURL()
			|| url.host().is_some_and(|host| {
				!host.is_empty() && !host.isEqualToString(&NSString::from_str("localhost"))
			}) {
			return None;
		}
		let path = url.path()?;

		return UIImage::imageWithContentsOfFile(&path);
	}

	if source.contains("://") {
		return None;
	}

	UIImage::imageWithContentsOfFile(&NSString::from_str(source))
}

fn apply_progress_props(
	view: &UIView,
	progress: &UIProgressView,
	fill: &UIView,
	props: &NativeProps,
	foreground: &UIColor,
	mtm: MainThreadMarker,
) {
	progress.setProgressTintColor(Some(foreground));
	progress.setTrackTintColor(props.background.map(color).as_deref());
	fill.setBackgroundColor(Some(foreground));

	let words = if let Progress::Determinate(value) = props.progress.unwrap_or_default() {
		progress.setProgress(value.get() as f32);
		format!("{}%", (value.get() * 100.0).round())
	} else {
		"Loading".to_owned()
	};
	let words = props.aria().value_text.as_ref().unwrap_or(&words);
	view.setAccessibilityValue(Some(&NSString::from_str(words)), mtm);
	view.setIsAccessibilityElement(true, mtm);
}

impl UIKitBackend {
	/// Whether a `Modal`'s sheet or a `Popover` is on screen. Other node
	/// kinds return `None`.
	///
	/// An open overlay is only shown once its parent, or a popover's anchor,
	/// is in a window, and a modal only once it holds something.
	pub fn overlay_shown(&self, id: NodeId) -> Option<bool> {
		match &self.live(id)?.control {
			Control::Overlay(presented) => Some(presented.is_shown()),
			_ => None,
		}
	}

	/// The view controller UIKit presents for a `Modal` or `Popover`,
	/// whether or not it is on screen now.
	pub fn overlay_controller(&self, id: NodeId) -> Option<Retained<UIViewController>> {
		match &self.live(id)?.control {
			Control::Overlay(presented) => Some(presented.controller().retain()),
			_ => None,
		}
	}

	/// Asks an overlay to close as the Escape key and the `VoiceOver` escape
	/// gesture do: [`NativeEvent::Dismiss`](leptoskit_native::NativeEvent)
	/// reaches the listener, and the overlay stays until the next tree
	/// closes it. Returns `false` when the node is not an overlay on screen.
	pub fn perform_dismiss(&self, id: NodeId) -> bool {
		match self.live(id).map(|widget| &widget.control) {
			Some(Control::Overlay(presented)) if presented.is_shown() => {
				presented.cancel();
				true
			}

			_ => false,
		}
	}

	/// Shows each open `Modal` and `Popover` that is not on screen yet, and
	/// takes down each closed one.
	///
	/// Every batch does this by itself. Call it when the controller holding
	/// the tree has joined a window, for example from `viewDidAppear:`,
	/// because an overlay that was open before then had nothing to show
	/// over. [`UIKitHost`](crate::UIKitHost) does so for its own controller.
	pub fn present_overlays(&self) {
		let _events = self.sink.suppress();
		self.refresh_overlays();
	}

	fn live(&self, id: NodeId) -> Option<&Widget> {
		self.widgets
			.get(id.index())
			.and_then(Option::as_ref)
			.filter(|widget| widget.id == id)
	}

	/// The widget the app gave this `id`.
	fn named(&self, name: &str) -> Option<&Widget> {
		self.widgets
			.iter()
			.flatten()
			.find(|widget| widget.props.id.as_deref() == Some(name))
	}

	/// Whether presentations animate: not while the host has paused
	/// animations, and not while UIKit has them switched off.
	fn animated(&self) -> bool {
		self.animations_active.get() && UIView::areAnimationsEnabled(self.mtm)
	}

	/// The overlays, each with what it was last told and its presentation.
	fn live_overlays(&self) -> impl Iterator<Item = (&Widget, &Overlay, &Presented)> {
		self.overlays.iter().filter_map(|&id| {
			let widget = self.live(id)?;
			let Control::Overlay(presented) = &widget.control else {
				return None;
			};

			Some((widget, widget.overlay()?, presented))
		})
	}

	fn refresh_overlays(&self) {
		self.turns.clear();

		// The closed ones go first, so one that opens in their place, as a
		// question does after a press in a menu, sees that it has to wait.
		for (.., presented) in self.live_overlays().filter(|(_, overlay, _)| !overlay.open) {
			presented.hide(self.animated());
		}

		for (widget, overlay, presented) in
			self.live_overlays().filter(|(_, overlay, _)| overlay.open)
		{
			let popover = widget.kind == NativeKind::Popover;
			let from = if popover {
				overlay.anchor.as_deref().and_then(|name| self.named(name))
			} else {
				self.fit_sheet(widget, presented)
			};

			// It shows once its parent or its anchor is in a window.
			let Some(from) = from.filter(|from| from.view.window().is_some()) else {
				presented.hide(self.animated());
				continue;
			};
			let focus = overlay
				.initial_focus
				.as_deref()
				.and_then(|name| self.named(name))
				.map(Widget::focus_target);

			presented.show(
				&from.view,
				popover.then_some(overlay.placement),
				focus,
				self.animated(),
			);
		}
	}

	/// Sizes a modal's sheet to what the modal holds, which covers the
	/// viewport itself. Returns the widget whose page the sheet goes over, or
	/// `None` while the modal holds nothing.
	fn fit_sheet(&self, widget: &Widget, presented: &Presented) -> Option<&Widget> {
		let content = widget
			.children
			.iter()
			.filter_map(|&child| self.live(child))
			.filter(|child| !child.is_overlay() && !child.view.isHidden())
			.map(|child| child.view.frame())
			.reduce(|a, b| objc2_core_graphics::CGRectUnion(a, b))
			.filter(|content| content.size.width > 0.0 && content.size.height > 0.0)?;
		presented.fit_sheet(&widget.view, content);

		self.live(widget.parent?)
	}

	/// Moves focus to the widget the batch asks to focus, once its views
	/// are in place.
	///
	/// A text field or text area becomes first responder, which raises the
	/// keyboard. iOS has no keyboard focus for anything else without a
	/// hardware keyboard. The `VoiceOver` cursor goes to any widget. Events
	/// stay held back as for the rest of the batch.
	fn focus_requested(&mut self, mutations: &MutationList) {
		let rechosen = self.rechosen.take();
		let Some(id) = mutations.focus_target() else {
			// `VoiceOver` says that a control is the selected one now only
			// when it is sent there again.
			if let Some(view) = rechosen {
				crate::accessibility::move_cursor(&view);

				return;
			}

			let rearranged = mutations.mutations().iter().any(|mutation| {
				matches!(
					mutation,
					Mutation::InsertChild { .. } | Mutation::RemoveChild { .. }
				)
			});

			if rearranged {
				crate::accessibility::rearranged();
			}

			return;
		};
		let Some(widget) = self
			.widgets
			.get(id.index())
			.and_then(Option::as_ref)
			.filter(|widget| widget.id == id)
		else {
			return;
		};

		widget.focus_target().take(&self.turns, None);
	}
}

impl NativeBackend for UIKitBackend {
	fn rive_visible(&self, id: NodeId) -> bool {
		let Some(view) = self.view(id) else {
			return false;
		};
		let Some(window) = view.window() else {
			return false;
		};
		let mut rect = view.convertRect_toView(view.bounds(), Some(&window));
		let mut ancestor = view.superview();

		while let Some(parent) = ancestor {
			if parent.isHidden() || parent.alpha() == 0.0 {
				return false;
			}

			if parent.clipsToBounds() {
				rect = objc2_core_graphics::CGRectIntersection(
					rect,
					parent.convertRect_toView(parent.bounds(), Some(&window)),
				);

				if objc2_core_graphics::CGRectIsEmpty(rect) {
					return false;
				}
			}

			ancestor = parent.superview();
		}

		let bounds = window.bounds();
		!view.isHidden()
			&& view.alpha() > 0.0
			&& rect.size.width > 0.0
			&& rect.size.height > 0.0
			&& rect.origin.x < bounds.size.width
			&& rect.origin.y < bounds.size.height
			&& rect.origin.x + rect.size.width > 0.0
			&& rect.origin.y + rect.size.height > 0.0
	}

	fn present_rive(&mut self, id: NodeId, frame: &leptoskit_native::RiveFrame<'_>) -> bool {
		let Some(widget) = self.widgets.get(id.index()).and_then(Option::as_ref) else {
			return false;
		};
		let Control::Image { image, .. } = &widget.control else {
			return false;
		};
		autoreleasepool(|_| {
			let Some(upload) = crate::rive::image(frame) else {
				return false;
			};
			image.setImage(Some(&upload));
			true
		})
	}

	fn apply(&mut self, mutations: &MutationList) {
		let _events = self.sink.suppress();

		for mutation in mutations.mutations() {
			if let Mutation::Delete { id } = mutation {
				self.widget(*id).deactivate();
			}
		}

		autoreleasepool(|_| {
			self.applying = true;
			for mutation in mutations.mutations() {
				self.apply_one(mutation);
			}

			self.applying = false;
			self.refresh();
			self.refresh_overlays();
			self.focus_requested(mutations);
		});
	}

	fn create(&mut self, id: NodeId, kind: NativeKind, props: &NativeProps) {
		let _events = self.sink.suppress();
		let mut widget = self.build(id, kind);
		apply_props(&mut widget, props, self.mtm);

		if kind == NativeKind::ScrollView && props.scroll_offset.is_some() {
			self.scrolls.push(id);
		}

		if self.widgets.len() <= id.index() {
			self.widgets.resize_with(id.index() + 1, || None);
		}

		if widget.is_overlay() {
			self.overlays.push(id);
		}

		self.widgets[id.index()] = Some(widget);
		self.refresh_unbatched();
	}

	fn update_props(&mut self, id: NodeId, props: &NativeProps) {
		let _events = self.sink.suppress();
		let mtm = self.mtm;
		let widget = self.widget_mut(id);
		// A scroll view scrolls when its offset changes, and not again while
		// it holds the same one.
		let scrolls = widget.kind == NativeKind::ScrollView
			&& props.scroll_offset.is_some()
			&& props.scroll_offset != widget.props.scroll_offset;
		let was_selected = crate::accessibility::selected_under_cursor(&widget.view, mtm);
		apply_props(widget, props, mtm);
		let is_selected = crate::accessibility::selected_under_cursor(&widget.view, mtm);
		let rechosen = (is_selected != was_selected).then(|| widget.view.clone());

		if rechosen.is_some() {
			self.rechosen = rechosen;
		}

		if scrolls {
			self.scrolls.push(id);
		}

		self.refresh_unbatched();
	}

	fn update_layout(&mut self, id: NodeId, x: f32, y: f32, width: f32, height: f32) {
		let _events = self.sink.suppress();
		let widget = self.widget_mut(id);
		let size = CGSize::new(f64::from(width), f64::from(height));
		let resized = widget.view.frame().size != size;
		// UIKit places an overlay. Its frame says only how large it is: a
		// sheet shifts its view to show what it holds, and a popover's view
		// fills the popover.
		let origin = if widget.is_overlay() {
			CGPoint::ZERO
		} else {
			CGPoint::new(f64::from(x), f64::from(y))
		};

		widget.view.setFrame(CGRect::new(origin, size));

		if let (NativeKind::Popover, Control::Overlay(presented)) = (widget.kind, &widget.control) {
			presented.resize(size);
		}

		sync_corner_radius(&widget.view, widget.props.corner_radius);
		// Only a new size changes where the drawing maps; moving the frame
		// carries its layers along.
		if resized && let Control::Vector(layers) = &mut widget.control {
			layers.draw(&widget.view, widget.props.drawing.as_ref());
		}

		if resized
			&& let Control::Area {
				text, placeholder, ..
			} = &widget.control
		{
			fit_placeholder(text, placeholder, widget.props.content_insets);
		}

		if let Control::Switch { switch, .. } = &widget.control {
			let native = switch.bounds().size;
			let scale = if native.width > 0.0 && native.height > 0.0 {
				(f64::from(width) / native.width).min(f64::from(height) / native.height)
			} else {
				1.0
			};

			switch.setTransform(objc2_core_foundation::CGAffineTransform {
				a: scale,
				b: 0.0,
				c: 0.0,
				d: scale,
				tx: 0.0,
				ty: 0.0,
			});
			switch.setCenter(CGPoint::new(
				f64::from(width) / 2.0,
				f64::from(height) / 2.0,
			));
		}

		if let Control::Progress {
			progress,
			fill,
			animating,
		} = &mut widget.control
		{
			progress.setTransform(objc2_core_foundation::CGAffineTransform {
				a: 1.0,
				b: 0.0,
				c: 0.0,
				d: 1.0,
				tx: 0.0,
				ty: 0.0,
			});
			progress.setFrame(widget.view.bounds());

			let native_height = progress.bounds().size.height;

			if native_height > 0.0 {
				progress.setTransform(objc2_core_foundation::CGAffineTransform {
					a: 1.0,
					b: 0.0,
					c: 0.0,
					d: f64::from(height) / native_height,
					tx: 0.0,
					ty: 0.0,
				});
				progress.setCenter(CGPoint::new(
					f64::from(width) / 2.0,
					f64::from(height) / 2.0,
				));
			}

			fill.setFrame(CGRect::new(
				CGPoint::new(-f64::from(width) * 0.3, 0.0),
				CGSize::new(f64::from(width) * 0.3, f64::from(height)),
			));
			fill.layer().removeAllAnimations();
			animating.set(false);
		}

		self.refresh_unbatched();
	}

	fn insert_child(&mut self, parent: NodeId, child: NodeId, index: usize) {
		let _events = self.sink.suppress();
		let child_widget = self.widget(child);
		let presented = child_widget.is_overlay();
		let view = child_widget.view.clone();
		let parent_widget = self.widget(parent);
		let index = index.min(parent_widget.children.len());

		// An overlay's view is not among its parent's subviews, so the
		// overlays before this child do not count towards where it goes.
		if !presented {
			// A backdrop is the first subview, below every child.
			let below = parent_widget.children[..index]
				.iter()
				.filter(|&&sibling| !self.widget(sibling).is_overlay())
				.count() + usize::from(parent_widget.backdrop.is_some());
			parent_widget
				.view
				.insertSubview_atIndex(&view, below as isize);
		}

		if parent_widget.kind == NativeKind::Pressable {
			view.setUserInteractionEnabled(false);
			view.setAccessibilityElementsHidden(true, self.mtm);

			view.setIsAccessibilityElement(false, self.mtm);
		}

		self.widget_mut(parent).children.insert(index, child);
		self.widget_mut(child).parent = Some(parent);
		self.refresh_element(parent);
		self.refresh_unbatched();
	}

	fn remove_child(&mut self, parent: NodeId, child: NodeId) {
		let _events = self.sink.suppress();
		let animated = self.animated();
		let child_widget = self.widget_mut(child);
		child_widget.parent = None;

		// An overlay keeps its view in its own controller, and comes down
		// now that it has no parent to show over.
		match &child_widget.control {
			Control::Overlay(presented) => presented.hide(animated),
			_ => child_widget.view.removeFromSuperview(),
		}

		self.widget_mut(parent)
			.children
			.retain(|node| *node != child);
		self.refresh_element(parent);
		self.refresh_unbatched();
	}

	fn delete(&mut self, id: NodeId) {
		let _events = self.sink.suppress();
		let widget = self
			.widgets
			.get_mut(id.index())
			.and_then(Option::take)
			.filter(|widget| widget.id == id)
			.expect("mutation deletes a live UIKit node");
		widget.deactivate();

		if let Control::Overlay(presented) = &widget.control {
			presented.hide(false);
			self.overlays.retain(|&existing| existing != id);
		}

		widget.view.removeFromSuperview();
		self.refresh_unbatched();
	}

	fn text_measurer(&self) -> SharedTextMeasurer {
		Arc::new(UIKitTextMeasurer::new())
	}

	fn set_dark_mode(&mut self, dark: bool) {
		let _events = self.sink.suppress();
		self.dark = Some(dark);

		for widget in self.widgets.iter().flatten() {
			widget.view.setOverrideUserInterfaceStyle(appearance(dark));

			if let Control::Overlay(presented) = &widget.control {
				presented.set_appearance(appearance(dark));
			}
		}
	}

	fn presents_overlays(&self) -> bool {
		true
	}
}

impl Drop for UIKitBackend {
	fn drop(&mut self) {
		let _events = self.sink.suppress();

		for widget in self.widgets.iter().flatten() {
			widget.deactivate();

			if let Control::Overlay(presented) = &widget.control {
				presented.hide(false);
			}
		}
	}
}
