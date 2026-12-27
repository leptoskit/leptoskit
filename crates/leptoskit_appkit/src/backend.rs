//! The AppKit implementation of the native backend contract.

use std::rc::Rc;
use std::sync::Arc;

use leptoskit_native::Aria;
use leptoskit_native::Live;
use leptoskit_native::Mutation;
use leptoskit_native::MutationList;
use leptoskit_native::NativeBackend;
use leptoskit_native::NativeEvent;
use leptoskit_native::NativeKind;
use leptoskit_native::NativeProps;
use leptoskit_native::Overlay;
use leptoskit_native::Progress;
use leptoskit_native::SharedTextMeasurer;
use leptoskit_native::TextAlign;
use leptoskit_native::TextContent;
use leptoskit_native::TextStyle;
use leptoskit_yoga::NodeId;
use objc2::AnyThread;
use objc2::MainThreadMarker;
use objc2::MainThreadOnly;
use objc2::Message;
use objc2::rc::Retained;
use objc2::rc::Weak;
use objc2::rc::autoreleasepool;
use objc2::sel;
use objc2_app_kit::NSAccessibility;
use objc2_app_kit::NSAppearance;
use objc2_app_kit::NSAppearanceCustomization;
use objc2_app_kit::NSAppearanceNameAqua;
use objc2_app_kit::NSAppearanceNameDarkAqua;
use objc2_app_kit::NSAutoresizingMaskOptions;
use objc2_app_kit::NSBezelStyle;
use objc2_app_kit::NSBorderType;
use objc2_app_kit::NSButton;
use objc2_app_kit::NSButtonType;
use objc2_app_kit::NSColor;
use objc2_app_kit::NSControlSize;
use objc2_app_kit::NSFocusRingType;
use objc2_app_kit::NSImage;
use objc2_app_kit::NSImageScaling;
use objc2_app_kit::NSImageView;
use objc2_app_kit::NSLineBreakMode;
use objc2_app_kit::NSProgressIndicator;
use objc2_app_kit::NSProgressIndicatorStyle;
use objc2_app_kit::NSScrollView;
use objc2_app_kit::NSScroller;
use objc2_app_kit::NSScrollerStyle;
use objc2_app_kit::NSSecureTextField;
use objc2_app_kit::NSSlider;
use objc2_app_kit::NSSwitch;
use objc2_app_kit::NSText;
use objc2_app_kit::NSTextContent;
use objc2_app_kit::NSTextContentType;
use objc2_app_kit::NSTextContentTypeEmailAddress;
use objc2_app_kit::NSTextContentTypeNewPassword;
use objc2_app_kit::NSTextContentTypePassword;
use objc2_app_kit::NSTextContentTypeUsername;
use objc2_app_kit::NSTextField;
use objc2_app_kit::NSTextFieldBezelStyle;
use objc2_app_kit::NSUserInterfaceLayoutDirection;
use objc2_app_kit::NSView;
use objc2_app_kit::NSViewBoundsDidChangeNotification;
use objc2_app_kit::NSWindowOrderingMode;
use objc2_foundation::NSNotificationCenter;
use objc2_foundation::NSPoint;
use objc2_foundation::NSRange;
use objc2_foundation::NSRect;
use objc2_foundation::NSSize;
use objc2_foundation::NSString;
use objc2_quartz_core::kCACornerCurveCircular;
use objc2_quartz_core::kCACornerCurveContinuous;

use crate::measure::AppKitTextMeasurer;
use crate::overlay::Hanging;
use crate::overlay::Sheet;
use crate::pointer::Pointer;
use crate::pressable::content_button;
use crate::text::attributed_string;
use crate::text::font;
use crate::text::ns_alignment;
use crate::text::ns_color;
use crate::text::ns_writing_direction;
use crate::text::text_color;
use crate::text_box;
use crate::text_box::AreaTextView;
use crate::vector::VectorLayers;
use crate::vector::VectorView;
use crate::views::ActionTarget;
use crate::views::ControlledSlider;
pub use crate::views::EventListener;
use crate::views::EventSink;
use crate::views::EventSuppression;
use crate::views::FlippedView;
use crate::views::PlaceholderLabel;
use crate::views::PressButton;
use crate::views::RadioButton;
use crate::views::RadioMember;
use crate::views::show_placeholder;

/// A [`NativeBackend`] that renders into real AppKit views.
///
/// Every node becomes one `NSView` (see the [crate docs](crate) for the
/// mapping). The backend owns the views; [`view`](Self::view) hands out the
/// one for a node, typically the root, to put in a window or snapshot.
///
/// # Events
///
/// Controls report user interaction through one listener, installed with
/// [`set_event_listener`](Self::set_event_listener):
///
/// - a `Button` click delivers [`NativeEvent::Press`];
/// - a `TextInput` delivers [`NativeEvent::Change`] on every edit,
///   [`NativeEvent::Submit`] on return, and [`NativeEvent::Focus`] /
///   [`NativeEvent::Blur`] as editing begins and ends.
/// - `Switch`, `Checkbox`, and `Radio` deliver [`NativeEvent::Toggle`];
/// - `Slider` delivers [`NativeEvent::ValueChange`] on its shared step grid;
/// - `ScrollView` delivers [`NativeEvent::Scroll`] with the content offset
///   whenever its content moves;
/// - `PasswordInput` uses the same editing events as `TextInput`.
///
/// The listener receives the node id the surface committed, so the usual
/// listener forwards to
/// [`NativeSurface::dispatch_event`](leptoskit_native::NativeSurface::dispatch_event)
/// and re-renders. It runs on the main thread from inside the AppKit event
/// loop, never during [`apply`](NativeBackend::apply), so it may freely
/// borrow the surface that owns this backend. Events that arrive while no
/// listener is installed are dropped.
///
/// The backend is `!Send`: AppKit views live on the main thread, which the
/// [`MainThreadMarker`] passed to [`new`](Self::new) proves.
pub struct AppKitBackend {
	mtm: MainThreadMarker,
	/// Widgets indexed by node index; deleted nodes leave `None`.
	widgets: Vec<Option<Widget>>,
	/// Scroll views, whose document size follows their children.
	scroll_views: Vec<NodeId>,
	/// Modals and popovers, shown and taken down after each batch.
	overlays: Vec<NodeId>,
	/// The scroll views given a new offset, scrolled once the batch's
	/// layout says how far each one can go.
	scrolls: Vec<NodeId>,
	sink: Rc<EventSink>,
	measurer: SharedTextMeasurer,
	applying: bool,
	appearance: Option<Retained<NSAppearance>>,
}

impl std::fmt::Debug for AppKitBackend {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("AppKitBackend")
			.field("widgets", &self.widgets.iter().flatten().count())
			.finish_non_exhaustive()
	}
}

/// One node's views.
struct Widget {
	id: NodeId,
	kind: NativeKind,
	/// The view positioned inside the parent.
	view: Retained<NSView>,
	/// The kind-specific control behind `view`.
	control: Control,
	/// The children, in order.
	children: Vec<NodeId>,
	/// The node this one was inserted into. An overlay's view is not in its
	/// parent's view, so this is how it finds the window to show on.
	parent: Option<NodeId>,
	/// The `id` the app gave the element, which popovers name as their
	/// anchor and overlays as what takes focus.
	name: Option<String>,
	/// What a `Modal` or `Popover` was last told to show.
	overlay: Option<Overlay>,
	/// What the widget holds while it is a live region, so that each change
	/// is announced once.
	announced: Option<String>,
	/// Whether the app hides it, from everyone or from assistive technology.
	silent: bool,
	/// The offset a scroll view was last told to scroll to. It scrolls when
	/// the offset changes, and not again while it holds the same one.
	scroll_offset: Option<leptoskit_native::ScrollOffset>,
	/// The glass or blur behind the children, when the props ask for one.
	backdrop: Option<crate::backdrop::BackdropView>,
	/// The corner radius the props ask for, kept to the view's size again
	/// on each layout.
	corner_radius: Option<f32>,
	/// The tooltip, hover tracking, and secondary clicks of `view`.
	pointer: Pointer,
	/// Whether the text needs a dark fill (`true`) or a light one, when the
	/// app's color for it settles that.
	dark_fill: Option<bool>,
}

impl Widget {
	/// Redraws custom-drawn content against the view's current bounds.
	fn redraw(&mut self) {
		if let Control::Vector(layers) = &mut self.control {
			layers.redraw();
		}
	}

	/// Shows the view in the theme its text can be read in, or else in the
	/// application's.
	fn set_theme(&self, theme: Option<&NSAppearance>) {
		let own = self.dark_fill.map(aqua);
		self.view.setAppearance(own.as_deref().or(theme));
	}

	/// The view children are added to.
	fn content(&self) -> &NSView {
		match &self.control {
			Control::Scroll { document, .. } => document,
			_ => &self.view,
		}
	}

	/// Whether AppKit presents this widget above the window, so its view
	/// never goes into its parent's.
	const fn is_overlay(&self) -> bool {
		matches!(self.control, Control::Sheet(_) | Control::Popover(_))
	}

	/// Shows, updates, or takes down the material behind the children.
	fn sync_backdrop(&mut self, props: &NativeProps) {
		if props.backdrop.is_none() && self.backdrop.is_none() {
			return;
		}

		crate::backdrop::sync(
			&self.view,
			&mut self.backdrop,
			props.backdrop,
			self.view.mtm(),
		);
	}

	/// Keeps what later batches look this widget up by.
	fn remember(&mut self, props: &NativeProps) {
		self.name.clone_from(&props.id);
		self.corner_radius = props.corner_radius;
		self.overlay.clone_from(&props.overlay);
		self.announced = (props.aria().effective_live(self.kind) != Live::Off)
			.then(|| props.aria().live_text.clone().unwrap_or_default());
		self.silent = props.hidden == Some(true) || props.aria().is_hidden();

		// A sheet dims the window behind it, so the backdrop a modal draws
		// on the web has nothing to cover here.
		if matches!(self.control, Control::Sheet(_))
			&& let Some(layer) = self.view.layer()
		{
			layer.setBackgroundColor(None);
		}
	}

	/// The view that takes keyboard focus for this widget, when one can.
	///
	/// macOS gives buttons, switches and sliders key focus only while
	/// Keyboard Navigation is on in System Settings, and never gives it to
	/// text or containers.
	fn key_view(&self) -> Option<&NSView> {
		Some(match &self.control {
			Control::Button { button, .. }
			| Control::Pressable { button, .. }
			| Control::Toggle { button, .. } => button,
			Control::Switch { switch, .. } => switch,
			Control::Slider { slider, .. } => slider,
			Control::Input { field, .. } => field,
			Control::Area { text, .. } => text,
			Control::Scroll { scroll, .. } => scroll,
			Control::Container
			| Control::Label(_)
			| Control::Progress { .. }
			| Control::Image { .. }
			| Control::Vector(_)
			| Control::Sheet(_)
			| Control::Popover(_) => return None,
		})
	}

	/// The editor of a text field that is being typed in.
	fn editor(&self) -> Option<Retained<NSText>> {
		match &self.control {
			Control::Input { field, .. } => field.currentEditor(),
			_ => None,
		}
	}
}

/// The concrete AppKit control of a widget.
enum Control {
	/// A plain flipped container.
	Container,
	/// A modal: a flipped container shown as a sheet.
	Sheet(Sheet),
	/// A popover: a flipped container shown in an `NSPopover`.
	Popover(Hanging),
	/// A text label.
	Label(Retained<NSTextField>),
	/// A button and the target its clicks go to. Controls hold their target
	/// weakly, so the widget keeps it alive.
	Button {
		button: Retained<NSButton>,
		target: Retained<ActionTarget>,
	},
	/// Native button tracking over a flipped decorative content hierarchy.
	Pressable {
		button: Retained<NSButton>,
		target: Retained<ActionTarget>,
	},
	/// A checkbox or radio button retains its controlled action target.
	Toggle {
		button: Retained<NSButton>,
		target: Retained<ActionTarget>,
		radio: bool,
	},
	/// An on/off switch, using the native accessibility and keyboard behavior.
	Switch {
		switch: Retained<NSSwitch>,
		target: Retained<ActionTarget>,
	},
	/// A continuous slider whose proposals use the shared range and step grid.
	Slider {
		slider: Retained<NSSlider>,
		target: Retained<ActionTarget>,
	},
	/// A native loading animation or determinate progress bar.
	Progress {
		indicator: Retained<NSProgressIndicator>,
		requested: bool,
		animating: bool,
	},
	/// An editable text field, with the target of its action and delegate.
	Input {
		field: Retained<NSTextField>,
		target: Retained<ActionTarget>,
	},
	/// A multi-line text view in its scroll view, the placeholder drawn over
	/// it while it is empty, and the delegate its edits go to.
	Area {
		scroll: Retained<NSScrollView>,
		text: Retained<AreaTextView>,
		placeholder: Retained<PlaceholderLabel>,
		target: Retained<ActionTarget>,
	},
	/// An image view and the source it last loaded.
	Image {
		image_view: Retained<NSImageView>,
		source: Option<String>,
		rive: Option<crate::rive::Bitmap>,
	},
	/// A flipped view drawing the paths as shape layers, redrawn when the
	/// drawing or the frame's size changes.
	Vector(VectorLayers),
	/// A scroll view, its flipped document view, and the target that
	/// observes its clip view's scrolling.
	Scroll {
		scroll: Retained<NSScrollView>,
		document: Retained<FlippedView>,
		target: Retained<ActionTarget>,
	},
}

impl AppKitBackend {
	/// A backend with no views, measuring text with
	/// [`AppKitTextMeasurer`].
	pub fn new(mtm: MainThreadMarker) -> Self {
		Self {
			mtm,
			widgets: Vec::new(),
			scroll_views: Vec::new(),
			overlays: Vec::new(),
			scrolls: Vec::new(),
			sink: Rc::new(EventSink::default()),
			measurer: Arc::new(AppKitTextMeasurer::new()),
			applying: false,
			appearance: None,
		}
	}

	/// The main-thread marker the backend was created with.
	pub fn main_thread_marker(&self) -> MainThreadMarker {
		self.mtm
	}

	/// Installs the listener controls deliver their events to, replacing any
	/// previous one. See [the type docs](Self#events).
	pub fn set_event_listener(&self, listener: impl Fn(NodeId, &NativeEvent) + 'static) {
		self.sink.set_listener(Some(Rc::new(listener)));
	}

	/// Removes the event listener; later events are dropped.
	pub fn clear_event_listener(&self) {
		self.sink.set_listener(None);
	}

	/// Holds back widget events while the backend itself drives AppKit, so
	/// the notifications AppKit posts synchronously never re-enter a host
	/// that is still inside its call.
	pub(crate) fn suppress_events(&self) -> EventSuppression {
		self.sink.suppress()
	}

	/// The view of a live node: the one positioned inside its parent.
	pub fn view(&self, id: NodeId) -> Option<&NSView> {
		self.widget(id).map(|widget| &*widget.view)
	}

	/// Whether the backend has started a live indicator's native animation.
	///
	/// Hidden ancestors, a stopped activity indicator, determinate progress,
	/// and deletion all stop the animation. Other node kinds return `None`.
	pub fn is_animating(&self, id: NodeId) -> Option<bool> {
		match &self.widget(id)?.control {
			Control::Progress { animating, .. } => Some(*animating),
			_ => None,
		}
	}

	/// Whether a `Modal`'s sheet or a `Popover` is on screen. Other node
	/// kinds return `None`.
	///
	/// An open overlay is only shown once its parent, or a popover's anchor,
	/// is in a window, and a modal only once it holds something.
	pub fn overlay_shown(&self, id: NodeId) -> Option<bool> {
		match &self.widget(id)?.control {
			Control::Sheet(sheet) => Some(sheet.is_shown()),
			Control::Popover(popover) => Some(popover.is_shown()),
			_ => None,
		}
	}

	/// The window AppKit shows an overlay's content in: a modal's sheet, or
	/// a popover's own window while it is on screen.
	pub fn overlay_window(&self, id: NodeId) -> Option<Retained<objc2_app_kit::NSWindow>> {
		let widget = self.widget(id)?;

		match &widget.control {
			Control::Sheet(sheet) => Some(sheet.window().retain()),
			Control::Popover(_) => widget.view.window(),
			_ => None,
		}
	}

	/// Asks an overlay to close as Escape does, through the same path a real
	/// key takes: [`NativeEvent::Dismiss`] reaches the listener, and the
	/// overlay stays until the next tree closes it. Returns `false` when the
	/// node is not an overlay on screen.
	pub fn perform_dismiss(&self, id: NodeId) -> bool {
		match self.widget(id).map(|widget| &widget.control) {
			Some(Control::Sheet(sheet)) if sheet.is_shown() => {
				sheet.cancel();
				true
			}

			Some(Control::Popover(popover)) if popover.is_shown() => {
				popover.cancel();
				true
			}

			_ => false,
		}
	}

	/// Sends `NativeEvent::Press` from a `Button` node as if it were clicked,
	/// through the same action a real click triggers. Returns `false` when
	/// the node is not a live button.
	pub fn perform_press(&self, id: NodeId) -> bool {
		match self.widget(id).map(|widget| &widget.control) {
			Some(Control::Button { button, .. } | Control::Pressable { button, .. }) => {
				// SAFETY: `performClick:` accepts any sender, including none.
				unsafe { button.performClick(None) };
				true
			}
			_ => false,
		}
	}

	fn widget(&self, id: NodeId) -> Option<&Widget> {
		self.widgets.get(id.index()).and_then(Option::as_ref)
	}

	/// The widget a mutation names.
	///
	/// The renderer only names nodes it created and has not deleted, so a
	/// miss is a renderer bug and panics rather than corrupting the tree.
	fn expect_widget(&self, id: NodeId) -> &Widget {
		self.widget(id).unwrap_or_else(|| {
			panic!("mutation names {id:?}, which the AppKit backend does not hold")
		})
	}

	fn expect_widget_mut(&mut self, id: NodeId) -> &mut Widget {
		self.widgets
			.get_mut(id.index())
			.and_then(Option::as_mut)
			.unwrap_or_else(|| {
				panic!("mutation names {id:?}, which the AppKit backend does not hold")
			})
	}

	fn build(&self, id: NodeId, kind: NativeKind) -> Widget {
		let mtm = self.mtm;
		let target = || ActionTarget::new(mtm, id, Rc::clone(&self.sink));

		let (view, control): (Retained<NSView>, Control) = match kind {
			NativeKind::Modal => {
				let view = Retained::into_super(FlippedView::new(mtm));
				let sheet = Sheet::new(mtm, id, Rc::clone(&self.sink), &view);

				(view, Control::Sheet(sheet))
			}
			NativeKind::Popover => {
				let view = Retained::into_super(FlippedView::new(mtm));
				let popover = Hanging::new(mtm, id, Rc::clone(&self.sink), &view);

				(view, Control::Popover(popover))
			}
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
				Retained::into_super(FlippedView::new(mtm)),
				Control::Container,
			),
			NativeKind::Text | NativeKind::TextRun | NativeKind::RichText => build_label(mtm),
			NativeKind::Button | NativeKind::Pressable => build_button(mtm, kind, target()),
			NativeKind::Switch => build_switch(mtm, target()),
			NativeKind::Checkbox | NativeKind::Radio => build_toggle(mtm, kind, target()),
			NativeKind::Slider => build_slider(mtm, target()),
			NativeKind::LinearProgressIndicator | NativeKind::ActivityIndicator => {
				build_progress(mtm, kind)
			}
			NativeKind::TextInput | NativeKind::PasswordInput | NativeKind::NumberInput => {
				build_input(mtm, kind, target())
			}
			NativeKind::TextArea => build_area(mtm, target()),
			NativeKind::Image | NativeKind::Rive => build_image(mtm),
			NativeKind::Vector => {
				let view = VectorView::new(mtm);
				(
					Retained::into_super(view.clone()),
					Control::Vector(VectorLayers::new(view)),
				)
			}
			NativeKind::ScrollView => build_scroll(mtm, target()),
		};

		Widget {
			id,
			kind,
			view,
			control,
			children: Vec::new(),
			parent: None,
			name: None,
			overlay: None,
			announced: None,
			silent: false,
			scroll_offset: None,
			backdrop: None,
			corner_radius: None,
			dark_fill: None,
			pointer: Pointer::default(),
		}
	}

	/// Has `VoiceOver` say a hint that has just opened. Nothing in it takes
	/// focus, so nobody would come to its words.
	fn say_hint(&self, id: NodeId) {
		let hint = &self.expect_widget(id).view;

		if crate::accessibility::is_hint(hint) {
			crate::accessibility::announce(hint, &self.words(id), Live::Polite);
		}
	}

	/// What there is to read in a widget: its own label or value, or else all
	/// the text in it.
	fn words(&self, id: NodeId) -> String {
		let Some(widget) = self.widget(id).filter(|widget| !widget.silent) else {
			return String::new();
		};

		crate::accessibility::own_words(&widget.view).unwrap_or_else(|| {
			widget
				.children
				.iter()
				.map(|child| self.words(*child))
				.filter(|words| !words.is_empty())
				.collect::<Vec<_>>()
				.join(" ")
		})
	}

	/// The widget the app gave this `id`.
	fn named(&self, name: &str) -> Option<&Widget> {
		self.widgets
			.iter()
			.flatten()
			.find(|widget| widget.name.as_deref() == Some(name))
	}

	/// Shows each open overlay and takes down each closed one, once the
	/// views it holds and hangs from are in place.
	///
	/// An overlay needs a window: a modal's parent, or a popover's anchor,
	/// must be in one. Until then it stays down, and a later batch shows it.
	pub(crate) fn refresh_overlays(&self) {
		for index in 0..self.overlays.len() {
			let id = self.overlays[index];
			let Some(overlay) = self.widget(id).and_then(|widget| widget.overlay.clone()) else {
				continue;
			};

			let field = overlay
				.initial_focus
				.as_deref()
				.filter(|_| overlay.open)
				.and_then(|name| self.named(name))
				.and_then(Widget::editor);
			let selection = field.map(|editor| editor.selectedRange());

			let shown = match self.widget(id).map(|widget| &widget.control) {
				Some(Control::Sheet(_)) => self.refresh_sheet(id, overlay.open),
				Some(Control::Popover(_)) => self.refresh_popover(id, &overlay),
				_ => false,
			};

			if shown {
				self.focus_overlay(id, overlay.initial_focus.as_deref(), selection);
				self.say_hint(id);
			}
		}
	}

	/// Shows or takes down a modal's sheet. Returns whether it was shown by
	/// this call.
	fn refresh_sheet(&self, id: NodeId, open: bool) -> bool {
		let widget = self.expect_widget(id);
		// What the modal holds decides the sheet's size: the modal itself
		// covers the viewport.
		let content = widget
			.children
			.iter()
			.filter_map(|&child| self.widget(child))
			.filter(|child| !child.is_overlay() && !child.view.isHidden())
			.map(|child| child.view.frame())
			.reduce(union)
			.filter(|content| content.size.width > 0.0 && content.size.height > 0.0);
		let window = widget
			.parent
			.and_then(|parent| self.widget(parent))
			.and_then(|parent| parent.view.window());
		let Control::Sheet(sheet) = &widget.control else {
			return false;
		};

		if let (true, Some(content), Some(window)) = (open, content, window) {
			sheet.show(&widget.view, content, &window)
		} else {
			sheet.hide();
			false
		}
	}

	/// Shows or takes down a popover. Returns whether it was shown by this
	/// call.
	fn refresh_popover(&self, id: NodeId, overlay: &Overlay) -> bool {
		let Control::Popover(popover) = &self.expect_widget(id).control else {
			return false;
		};
		let anchor = overlay
			.anchor
			.as_deref()
			.and_then(|name| self.named(name))
			.map(|anchor| &*anchor.view);

		if let (true, Some(anchor)) = (overlay.open, anchor) {
			popover.show(anchor, overlay.placement)
		} else {
			popover.hide();
			false
		}
	}

	/// Moves keyboard focus to the widget named `initial`, now that an
	/// overlay has just been shown. Without a name, AppKit picks what the
	/// overlay's window focuses first.
	///
	/// A popover can name a widget outside it: the field above a list of
	/// suggestions, which goes on being typed in. AppKit may have moved
	/// focus into the list, so the field gets it back, with the text in it
	/// selected as it was in `selection`.
	fn focus_overlay(&self, id: NodeId, initial: Option<&str>, selection: Option<NSRange>) {
		let Some(named) = initial.and_then(|name| self.named(name)) else {
			return;
		};
		let Some(target) = named.key_view().filter(|_| named.editor().is_none()) else {
			return;
		};
		let window = match &self.expect_widget(id).control {
			Control::Sheet(sheet) => Some(sheet.window().retain()),
			_ => target.window(),
		};

		if let Some(window) = window {
			window.makeFirstResponder(Some(target));
		}

		if let (Some(selection), Some(editor)) = (selection, named.editor()) {
			editor.setSelectedRange(selection);
		}
	}

	/// Sizes each scroll view's document to the union of its children, so
	/// the whole content scrolls.
	fn refresh_scroll_documents(&self) {
		for &id in &self.scroll_views {
			let Some(widget) = self.widget(id) else {
				continue;
			};
			let Control::Scroll {
				scroll, document, ..
			} = &widget.control
			else {
				continue;
			};
			let mut content = NSSize::ZERO;

			for child in &document.subviews() {
				let frame = child.frame();
				content.width = content.width.max(frame.origin.x + frame.size.width);
				content.height = content.height.max(frame.origin.y + frame.size.height);
			}

			let fitted = || {
				let visible = scroll.contentSize();
				NSSize::new(
					content.width.max(visible.width),
					content.height.max(visible.height),
				)
			};

			if document.frame().size == fitted() {
				continue;
			}

			// The bars that the content needs come up first. A document as
			// wide as the view was without them would bring up a second one
			// below, only for the room that the first one takes.
			document.setFrameSize(content);
			scroll.reflectScrolledClipView(&scroll.contentView());
			document.setFrameSize(fitted());
		}
	}

	/// Notes a scroll view's new offset, to scroll to once layout is in.
	fn note_scroll_offset(&mut self, id: NodeId, props: &NativeProps) {
		let widget = self.expect_widget_mut(id);

		if !matches!(widget.control, Control::Scroll { .. }) {
			return;
		}

		let changed = props.scroll_offset.is_some() && props.scroll_offset != widget.scroll_offset;
		widget.scroll_offset = props.scroll_offset;

		if changed {
			self.scrolls.push(id);
		}
	}

	/// Scrolls each scroll view that was given a new offset, as far as its
	/// document allows. This backend does not animate the scroll.
	fn scroll_to_offsets(&mut self) {
		for id in std::mem::take(&mut self.scrolls) {
			let Some(widget) = self.widget(id) else {
				continue;
			};
			let (
				Some(offset),
				Control::Scroll {
					scroll, document, ..
				},
			) = (widget.scroll_offset, &widget.control)
			else {
				continue;
			};
			let visible = scroll.contentSize();
			let extent = document.frame().size;

			let clip = scroll.contentView();
			clip.scrollToPoint(NSPoint::new(
				f64::from(offset.x).clamp(0.0, (extent.width - visible.width).max(0.0)),
				f64::from(offset.y).clamp(0.0, (extent.height - visible.height).max(0.0)),
			));
			scroll.reflectScrolledClipView(&clip);
		}
	}

	/// Builds radio navigation order from the committed view tree, across
	/// wrappers.
	fn refresh_radios(&self) {
		let mut children = std::collections::HashSet::new();

		for widget in self.widgets.iter().flatten() {
			children.extend(widget.children.iter().copied());
		}

		let mut stack: Vec<_> = self
			.widgets
			.iter()
			.flatten()
			.filter_map(|widget| (!children.contains(&widget.id)).then_some(widget.id))
			.collect();
		stack.reverse();
		let mut radios = Vec::new();

		while let Some(id) = stack.pop() {
			let widget = self.expect_widget(id);

			if let Control::Toggle {
				button,
				target,
				radio: true,
			} = &widget.control
			{
				radios.push(RadioMember {
					button: Weak::new(button),
					target: Weak::new(target),
				});
			}

			stack.extend(widget.children.iter().rev().copied());
		}

		self.sink.set_radios(radios);
	}

	fn refresh_animations(&mut self) {
		for widget in self.widgets.iter_mut().flatten() {
			if let Control::Progress {
				indicator,
				requested,
				animating,
			} = &mut widget.control
			{
				let next = *requested && !indicator.isHiddenOrHasHiddenAncestor();

				if next != *animating {
					// SAFETY: these standard actions accept an optional sender,
					// and the backend owns the indicator
					// throughout its animation.
					unsafe {
						if next {
							indicator.startAnimation(None);
						} else {
							indicator.stopAnimation(None);
						}
					}
					*animating = next;
				}
			}
		}
	}

	fn refresh_controls_if_unbatched(&mut self) {
		if !self.applying {
			self.refresh_radios();
			self.refresh_animations();
			self.refresh_overlays();
		}
	}
}

/// The smallest rectangle holding both.
fn union(a: NSRect, b: NSRect) -> NSRect {
	let left = a.origin.x.min(b.origin.x);
	let top = a.origin.y.min(b.origin.y);
	let right = (a.origin.x + a.size.width).max(b.origin.x + b.size.width);
	let bottom = (a.origin.y + a.size.height).max(b.origin.y + b.size.height);

	NSRect::new(
		NSPoint::new(left, top),
		NSSize::new(right - left, bottom - top),
	)
}

/// Frames snap to this many divisions per point: half points, the device
/// pixels of a Retina display.
const PIXELS_PER_POINT: f64 = 2.0;

/// Snaps a layout frame to the pixel grid.
///
/// Layout produces fractional frames (a third of a row, say). Snapping both
/// edges to the grid keeps the gaps between siblings even, and keeps AppKit
/// from snapping on its own, which can shave a fraction off a label and wrap
/// its last word. A view whose size was measured from its text is never
/// narrower or shorter than measured, so its text always fits.
fn pixel_aligned(x: f32, y: f32, width: f32, height: f32, measured: bool) -> NSRect {
	let snap = |value: f64| (value * PIXELS_PER_POINT).round() / PIXELS_PER_POINT;
	let snap_up = |value: f64| (value * PIXELS_PER_POINT).ceil() / PIXELS_PER_POINT;
	let (x, y, width, height) = (
		f64::from(x),
		f64::from(y),
		f64::from(width),
		f64::from(height),
	);
	let left = snap(x);
	let top = snap(y);
	let mut snapped_width = snap(x + width) - left;
	let mut snapped_height = snap(y + height) - top;

	if measured {
		snapped_width = snapped_width.max(snap_up(width));
		snapped_height = snapped_height.max(snap_up(height));
	}

	NSRect::new(
		NSPoint::new(left, top),
		NSSize::new(snapped_width, snapped_height),
	)
}

/// A non-editable, wrapping label for `Text` and `TextRun`.
fn build_label(mtm: MainThreadMarker) -> (Retained<NSView>, Control) {
	let label = NSTextField::wrappingLabelWithString(&NSString::new(), mtm);
	text_box::wrap_inside_padding(&label, mtm);
	label.setEditable(false);
	label.setSelectable(false);
	label.setBezeled(false);
	label.setBordered(false);
	label.setDrawsBackground(false);
	label.setLineBreakMode(NSLineBreakMode::ByWordWrapping);
	label.setUsesSingleLineMode(false);

	label.setMaximumNumberOfLines(0);
	label.setWantsLayer(true);
	(label_view(&label), Control::Label(label))
}

/// A push button for `Button`, or a content-hosting button for `Pressable`,
/// whose clicks go to `target`.
fn build_button(
	mtm: MainThreadMarker,
	kind: NativeKind,
	target: Retained<ActionTarget>,
) -> (Retained<NSView>, Control) {
	let button = if kind == NativeKind::Pressable {
		content_button(mtm, &target)
	} else {
		Retained::into_super(PressButton::new(mtm, &target))
	};

	button.setButtonType(NSButtonType::MomentaryPushIn);
	button.setBezelStyle(NSBezelStyle::Push);
	// SAFETY: `press:` is implemented by `ActionTarget` and takes
	// the sender, as an action must; the widget keeps the target
	// alive for as long as the button can send to it.
	unsafe {
		button.setTarget(Some(&target));
		button.setAction(Some(sel!(press:)));
	}
	button.setWantsLayer(true);

	let view = Retained::into_super(Retained::into_super(button.retain()));
	let control = if kind == NativeKind::Pressable {
		Control::Pressable { button, target }
	} else {
		Control::Button { button, target }
	};

	(view, control)
}

/// An on/off switch whose toggles go to `target`.
fn build_switch(
	mtm: MainThreadMarker,
	target: Retained<ActionTarget>,
) -> (Retained<NSView>, Control) {
	let switch = NSSwitch::initWithFrame(NSSwitch::alloc(mtm), NSRect::ZERO);
	// SAFETY: the retained target implements toggle: with an action
	// signature.
	unsafe {
		switch.setTarget(Some(&target));
		switch.setAction(Some(sel!(toggle:)));
	}
	switch.setWantsLayer(true);
	let view = Retained::into_super(Retained::into_super(switch.retain()));
	(view, Control::Switch { switch, target })
}

/// A checkbox, or a radio button for `Radio`, whose toggles go to `target`.
fn build_toggle(
	mtm: MainThreadMarker,
	kind: NativeKind,
	target: Retained<ActionTarget>,
) -> (Retained<NSView>, Control) {
	let radio = kind == NativeKind::Radio;
	let button = if radio {
		Retained::into_super(RadioButton::new(mtm, &target))
	} else {
		NSButton::initWithFrame(NSButton::alloc(mtm), NSRect::ZERO)
	};
	button.setButtonType(if radio {
		NSButtonType::Radio
	} else {
		NSButtonType::Switch
	});

	// SAFETY: the retained target implements toggle: with an action
	// signature.
	unsafe {
		button.setTarget(Some(&target));
		button.setAction(Some(sel!(toggle:)));
	}

	button.setWantsLayer(true);
	let view = Retained::into_super(Retained::into_super(button.retain()));
	(
		view,
		Control::Toggle {
			button,
			target,
			radio,
		},
	)
}

/// A continuous horizontal slider whose proposals go to `target`.
fn build_slider(
	mtm: MainThreadMarker,
	target: Retained<ActionTarget>,
) -> (Retained<NSView>, Control) {
	let slider = Retained::into_super(ControlledSlider::new(mtm, &target));
	slider.setContinuous(true);
	slider.setVertical(false);
	// SAFETY: the retained target implements slide: with an action
	// signature.
	unsafe {
		slider.setTarget(Some(&target));
		slider.setAction(Some(sel!(slide:)));
	}
	slider.setWantsLayer(true);
	let view = Retained::into_super(Retained::into_super(slider.retain()));
	(view, Control::Slider { slider, target })
}

/// A spinner for `ActivityIndicator`, or a bar over `0..=1` for
/// `LinearProgressIndicator`, not yet animating.
fn build_progress(mtm: MainThreadMarker, kind: NativeKind) -> (Retained<NSView>, Control) {
	let indicator =
		NSProgressIndicator::initWithFrame(NSProgressIndicator::alloc(mtm), NSRect::ZERO);
	indicator.setMinValue(0.0);
	indicator.setMaxValue(1.0);
	indicator.setStyle(if kind == NativeKind::ActivityIndicator {
		NSProgressIndicatorStyle::Spinning
	} else {
		NSProgressIndicatorStyle::Bar
	});

	indicator.setDisplayedWhenStopped(kind != NativeKind::ActivityIndicator);
	indicator.setWantsLayer(true);
	let view = Retained::into_super(indicator.retain());

	(
		view,
		Control::Progress {
			indicator,
			requested: false,
			animating: false,
		},
	)
}

/// A single-line text field, secure for `PasswordInput`, whose edits and
/// submissions go to `target`.
fn build_input(
	mtm: MainThreadMarker,
	kind: NativeKind,
	target: Retained<ActionTarget>,
) -> (Retained<NSView>, Control) {
	let secure = kind == NativeKind::PasswordInput;
	let field = if secure {
		Retained::into_super(NSSecureTextField::initWithFrame(
			NSSecureTextField::alloc(mtm),
			NSRect::ZERO,
		))
	} else {
		NSTextField::textFieldWithString(&NSString::new(), mtm)
	};

	text_box::center_inside_padding(&field, secure, mtm);
	field.setBezelStyle(NSTextFieldBezelStyle::RoundedBezel);
	field.setUsesSingleLineMode(true);
	field.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
	// SAFETY: `submit:` is implemented by `ActionTarget` and takes
	// the sender, and `ActionTarget` conforms to
	// `NSTextFieldDelegate`; the widget keeps the target alive for
	// as long as the field can message it.
	unsafe {
		field.setTarget(Some(&target));
		field.setAction(Some(sel!(submit:)));
		field.setDelegate(Some(objc2::runtime::ProtocolObject::from_ref(&*target)));
	}

	field.setWantsLayer(true);
	(label_view(&field), Control::Input { field, target })
}

/// A multi-line text view that wraps at its width and scrolls vertically
/// inside its frame, whose edits go to `target`.
fn build_area(
	mtm: MainThreadMarker,
	target: Retained<ActionTarget>,
) -> (Retained<NSView>, Control) {
	let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), NSRect::ZERO);
	show_bars(&scroll, false);

	let text = AreaTextView::new(mtm);
	text.setRichText(false);
	text.setAllowsUndo(true);
	text.setVerticallyResizable(true);
	text.setHorizontallyResizable(false);
	text.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);

	// SAFETY: a text view created by `initWithFrame:` owns a text container.
	if let Some(container) = unsafe { text.textContainer() } {
		container.setWidthTracksTextView(true);
	}

	// The widget keeps the target alive for as long as the view can
	// message it.
	text.setDelegate(Some(objc2::runtime::ProtocolObject::from_ref(&*target)));

	let placeholder = PlaceholderLabel::new(mtm);
	text.addSubview(&placeholder);
	scroll.setDocumentView(Some(&text));
	scroll.setWantsLayer(true);

	let view = Retained::into_super(scroll.retain());
	(
		view,
		Control::Area {
			scroll,
			text,
			placeholder,
			target,
		},
	)
}

/// The content type that tells autofill and password managers what a field
/// holds, from its `autocomplete` hint.
fn content_type(content: Option<TextContent>) -> Option<&'static NSTextContentType> {
	// SAFETY: AppKit exports immutable content-type strings.
	content.map(|content| unsafe {
		match content {
			TextContent::Username => NSTextContentTypeUsername,
			TextContent::Email => NSTextContentTypeEmailAddress,
			TextContent::CurrentPassword => NSTextContentTypePassword,
			TextContent::NewPassword => NSTextContentTypeNewPassword,
		}
	})
}

/// An image view that scales its image to fit, with nothing loaded yet.
fn build_image(mtm: MainThreadMarker) -> (Retained<NSView>, Control) {
	let image_view = NSImageView::initWithFrame(NSImageView::alloc(mtm), NSRect::ZERO);
	image_view.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
	image_view.setWantsLayer(true);
	let view = Retained::into_super(Retained::into_super(image_view.retain()));
	(
		view,
		Control::Image {
			image_view,
			source: None,
			rive: None,
		},
	)
}

/// Shows bars while there is something to scroll. They refuse the keyboard:
/// while Keyboard Navigation is on, AppKit counts them among the controls that
/// Tab goes to.
fn show_bars(scroll: &NSScrollView, horizontal: bool) {
	scroll.setHasVerticalScroller(true);
	scroll.setHasHorizontalScroller(horizontal);
	scroll.setAutohidesScrollers(true);

	for bar in [scroll.verticalScroller(), scroll.horizontalScroller()]
		.into_iter()
		.flatten()
	{
		bar.setRefusesFirstResponder(true);
	}
}

/// A scroll view over a flipped document view, reporting its scrolling to
/// `target`.
fn build_scroll(
	mtm: MainThreadMarker,
	target: Retained<ActionTarget>,
) -> (Retained<NSView>, Control) {
	let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), NSRect::ZERO);
	show_bars(&scroll, true);
	scroll.setDrawsBackground(false);
	let document = FlippedView::new(mtm);
	scroll.setDocumentView(Some(&document));
	scroll.setWantsLayer(true);

	observe_scrolling(&scroll, &target);
	let view = Retained::into_super(scroll.retain());
	(
		view,
		Control::Scroll {
			scroll,
			document,
			target,
		},
	)
}

/// A text field as a plain view.
fn label_view(field: &NSTextField) -> Retained<NSView> {
	Retained::into_super(Retained::into_super(field.retain()))
}

/// Applies the visual props every widget shares: background, corners,
/// border, clipping, and opacity on the layer, plus visibility and
/// accessibility.
fn apply_common(view: &NSView, props: &NativeProps, kind: NativeKind) {
	view.setHidden(props.hidden.unwrap_or(false));
	view.setAlphaValue(f64::from(props.opacity.unwrap_or(1.0).clamp(0.0, 1.0)));
	// Sliders, progress bars, and switches fill from the side a line starts.
	view.setUserInterfaceLayoutDirection(if props.is_rtl() {
		NSUserInterfaceLayoutDirection::RightToLeft
	} else {
		NSUserInterfaceLayoutDirection::LeftToRight
	});
	crate::accessibility::apply(view, props, kind);
	let Some(layer) = view.layer() else {
		return;
	};
	let background = props.background.map(|color| ns_color(color).CGColor());
	layer.setBackgroundColor(background.as_deref());
	let rounded = props.corner_radius.is_some_and(|radius| radius > 0.0);

	sync_corners(view, kind, props.corner_radius);
	layer.setMasksToBounds(rounded || props.clip.unwrap_or(false));
	layer.setBorderWidth(f64::from(props.border_width.unwrap_or(0.0).max(0.0)));
	let border = props.border_color.map(|color| ns_color(color).CGColor());
	layer.setBorderColor(border.as_deref());
}

/// Rounds the view's corners for its current size and picks their curve.
///
/// The radius is kept to half the shorter side, as UIKit's backend does:
/// `rounded-full` asks for 9999, and a masked layer with a radius past half
/// its size draws nothing at all, so a capsule would vanish.
///
/// Continuous corners (the smooth "squircle" curve) suit cards and buttons,
/// but a radius of half the side would draw a lumpy circle with them, so a
/// fully rounded view gets circular corners.
fn sync_corners(view: &NSView, kind: NativeKind, requested: Option<f32>) {
	let Some(layer) = view.layer() else {
		return;
	};
	let size = view.frame().size;
	layer.setCornerRadius(
		f64::from(requested.unwrap_or(0.0))
			.max(0.0)
			.min(size.width / 2.0)
			.min(size.height / 2.0),
	);
	let fully_rounded = layer.cornerRadius() >= size.width.min(size.height) / 2.0 - 0.5;
	// SAFETY: both curve names are immutable `NSString` statics exported by
	// QuartzCore.
	let curve = unsafe {
		if fully_rounded || kind == NativeKind::Pressable {
			kCACornerCurveCircular
		} else {
			kCACornerCurveContinuous
		}
	};

	layer.setCornerCurve(curve);
}

/// The light or the dark appearance `AppKit` supplies.
fn aqua(dark: bool) -> Retained<NSAppearance> {
	// SAFETY: AppKit exports immutable appearance-name strings.
	let name = unsafe {
		if dark {
			NSAppearanceNameDarkAqua
		} else {
			NSAppearanceNameAqua
		}
	};

	NSAppearance::appearanceNamed(name).expect("AppKit supplies Aqua appearances")
}

/// Whether a control's text needs a dark fill (`true`) or a light one.
///
/// `AppKit` picks the fill of a field and a button, and the color of a
/// selection, to suit its own text. An application's color goes with its page
/// instead: white text on a dark page cannot be read on the light theme's
/// white field. A color that shows on either fill gives `None`.
fn dark_fill(kind: NativeKind, props: &NativeProps) -> Option<bool> {
	if !matches!(
		kind,
		NativeKind::TextInput
			| NativeKind::PasswordInput
			| NativeKind::NumberInput
			| NativeKind::TextArea
			| NativeKind::Button
	) {
		return None;
	}

	let color = props.color?;
	let linear = |channel: u8| {
		let value = f64::from(channel) / 255.0;

		if value <= 0.040_45 {
			value / 12.92
		} else {
			((value + 0.055) / 1.055).powf(2.4)
		}
	};
	let luminance = 0.2126 * linear(color.red())
		+ 0.7152 * linear(color.green())
		+ 0.0722 * linear(color.blue());

	// Where the contrast with the light theme's white field, and with the
	// dark one's #1e1e1e, falls under 2 to 1.
	if luminance > 0.475 {
		Some(true)
	} else if luminance < 0.076 {
		Some(false)
	} else {
		None
	}
}

/// How strongly a placeholder shows its field's text color.
const PLACEHOLDER_OPACITY: f64 = 0.45;

fn apply_control(control: &mut Control, props: &NativeProps) {
	let enabled = props.enabled.unwrap_or(true);

	match control {
		Control::Container | Control::Scroll { .. } | Control::Sheet(_) | Control::Popover(_) => {}
		Control::Vector(layers) => layers.set_drawing(props.drawing.as_ref()),
		Control::Label(label) => {
			let text = props.text.as_deref().unwrap_or_default();
			label.setAttributedStringValue(&attributed_string(
				text,
				props.text_style(),
				&text_color(props.color),
			));
			text_box::set_insets(label, props.content_insets);
		}
		Control::Switch { switch, target } => {
			let _ = target.sync_props(props);
			switch.setState(isize::from(props.checked.unwrap_or(false)));
			switch.setEnabled(enabled);
		}
		Control::Toggle { button, target, .. } => {
			let _ = target.sync_props(props);
			button.setAllowsMixedState(props.indeterminate());
			button.setState(target.choice());
			button.setTitle(&NSString::from_str(
				props.text.as_deref().unwrap_or_default(),
			));
			button.setFont(Some(&font(props.text_style())));
			button.setEnabled(enabled);
		}
		Control::Slider { slider, target } => {
			let _ = target.sync_props(props);
			let state = props.slider.unwrap_or_default();
			slider.setMinValue(state.min());
			slider.setMaxValue(state.max());
			slider.setDoubleValue(state.value());
			slider.setAltIncrementValue(state.step().unwrap_or((state.max() - state.min()) / 10.0));
			slider.setEnabled(enabled);
			// Without words `VoiceOver` says how far along the slider is, "25%"
			// for 3 of 1 to 9.
			let words = props
				.aria()
				.value_text
				.as_deref()
				.map_or_else(|| state.value().to_string(), str::to_owned);
			slider.setAccessibilityValueDescription(Some(&NSString::from_str(&words)));
		}
		Control::Progress {
			indicator,
			requested,
			..
		} => {
			let spinning = indicator.style() == NSProgressIndicatorStyle::Spinning;
			let progress = props.progress.unwrap_or_default();
			let indeterminate = spinning || matches!(progress, Progress::Indeterminate);
			indicator.setIndeterminate(indeterminate);

			if let Progress::Determinate(value) = progress {
				indicator.setDoubleValue(value.get());
			}

			*requested = if spinning {
				props.running.unwrap_or(true)
			} else {
				indeterminate
			};

			indicator.setHidden(props.hidden.unwrap_or(false) || (spinning && !*requested));
		}
		Control::Button { button, .. } => {
			let custom = props.is_custom_drawn();
			button.setBordered(!custom);
			button.setFocusRingType(focus_ring(props));
			let text = props.text.as_deref().unwrap_or_default();
			// Button titles center unless told otherwise.
			let style = TextStyle {
				text_align: props.text_align.unwrap_or(TextAlign::Center),
				..props.text_style()
			};
			button.setAttributedTitle(&attributed_string(text, style, &text_color(props.color)));
			button.setEnabled(enabled);
		}
		Control::Pressable { button, .. } => {
			button.setBordered(false);
			button.setFocusRingType(focus_ring(props));
			button.setTitle(&NSString::new());
			button.setEnabled(enabled);
		}
		Control::Input { field, target } => {
			let written = target.sync_props(props);
			let custom = props.is_custom_drawn();
			field.setBezeled(!custom);
			field.setDrawsBackground(!custom);
			field.setFocusRingType(focus_ring(props));

			field.setFont(Some(&font(props.text_style())));
			field.setTextColor(props.color.map(ns_color).as_deref());
			field.setAlignment(ns_alignment(props.text_style()));
			field.setBaseWritingDirection(ns_writing_direction(props.text_style().direction));

			// A placeholder is the text color, faded; without a text color it
			// is the system's secondary label color, which adapts to the
			// appearance like the text does.
			let placeholder_color =
				props
					.color
					.map_or_else(NSColor::secondaryLabelColor, |color| {
						ns_color(color).colorWithAlphaComponent(
							PLACEHOLDER_OPACITY * f64::from(color.alpha()) / 255.0,
						)
					});
			let placeholder = props.placeholder.as_deref().map(|placeholder| {
				attributed_string(placeholder, props.text_style(), &placeholder_color)
			});
			field.setPlaceholderAttributedString(placeholder.as_deref());
			text_box::set_insets(field, props.content_insets);
			field.setContentType(content_type(props.text_content()));
			// A read-only field refuses edits but stays selectable, so its
			// value can still be selected and copied.
			field.setEditable(props.read_only != Some(true));
			field.setSelectable(true);
			if let Some(value) = written {
				text_box::write_field(field, &value);
			}

			field.setEnabled(enabled);
		}
		Control::Area {
			scroll,
			text,
			placeholder,
			target,
		} => apply_area(scroll, text, placeholder, target, props, enabled),
		Control::Image {
			image_view,
			source,
			rive,
		} => {
			if *source != props.source {
				*rive = None;
				let image = props.source.as_deref().and_then(load_image);
				image_view.setImage(image.as_deref());
				source.clone_from(&props.source);
			}
		}
	}
}

/// Applies a `TextArea`'s props to its scroll view, text view, and the
/// placeholder label drawn over the empty view.
fn apply_area(
	scroll: &NSScrollView,
	text: &AreaTextView,
	placeholder: &PlaceholderLabel,
	target: &ActionTarget,
	props: &NativeProps,
	enabled: bool,
) {
	let written = target.sync_props(props);
	let custom = props.is_custom_drawn();
	scroll.setBorderType(if custom {
		NSBorderType::NoBorder
	} else {
		NSBorderType::BezelBorder
	});

	scroll.setDrawsBackground(!custom);
	text.setDrawsBackground(!custom);

	let font = font(props.text_style());
	text.setFont(Some(&font));
	text.setTextColor(Some(&text_color(props.color)));
	text.setAlignment(ns_alignment(props.text_style()));
	text.setBaseWritingDirection(ns_writing_direction(props.text_style().direction));

	// A read-only or disabled view refuses edits; only a disabled
	// one also refuses selection.
	text.setEditable(enabled && props.read_only != Some(true));
	text.setSelectable(enabled);

	let corrects = props.autocorrect != Some(false);
	text.setAutomaticSpellingCorrectionEnabled(corrects);
	text.setContinuousSpellCheckingEnabled(corrects);

	if let Some(value) = written {
		text_box::write_area(text, &value);
	}

	// A text view has no placeholder, so a label over it stands in
	// while the value is empty, faded like a text field's.
	let placeholder_color = props
		.color
		.map_or_else(NSColor::secondaryLabelColor, |color| {
			ns_color(color)
				.colorWithAlphaComponent(PLACEHOLDER_OPACITY * f64::from(color.alpha()) / 255.0)
		});
	placeholder.setAttributedStringValue(&attributed_string(
		props.placeholder.as_deref().unwrap_or_default(),
		props.text_style(),
		&placeholder_color,
	));
	text.setAccessibilityPlaceholderValue(
		props
			.placeholder
			.as_deref()
			.map(NSString::from_str)
			.as_deref(),
	);
	placeholder.sizeToFit();
	// The placeholder sits where the text would.
	placeholder.setFrameOrigin(text.set_insets(props.content_insets));
	show_placeholder(text);
}

/// Loads an image from a `source`: an `asset://` file in the bundle's
/// `Contents/Resources/assets`, a plain file path, or a `file://` URL.
///
/// Other schemes (`https://`, …) are not loaded and leave the image view
/// empty, as does a file that is missing or not an image. A bundled asset
/// that is missing is reported through
/// [`leptoskit_native::asset::report_missing`].
fn load_image(source: &str) -> Option<Retained<NSImage>> {
	if let Some(loaded) = leptoskit_native::asset::load_bundled(source, |path| {
		NSImage::initWithContentsOfFile(
			NSImage::alloc(),
			&NSString::from_str(&path.to_string_lossy()),
		)
	}) {
		return loaded;
	}

	let path = match source.split_once("://") {
		Some(("file", path)) => path,
		Some(_) => return None,
		None => source,
	};

	NSImage::initWithContentsOfFile(NSImage::alloc(), &NSString::from_str(path))
}

impl AppKitBackend {
	/// Has a screen reader say the alerts that came with a batch, once they are
	/// in place.
	fn say_new_alerts(&self, mutations: &MutationList) {
		let absent = Aria::default();

		for mutation in mutations.mutations() {
			if let Mutation::Create { id, kind, props } = mutation
				&& let Some((text, live)) = props.aria().news(&absent, *kind)
				&& let Some(widget) = self.widget(*id)
			{
				crate::accessibility::announce(&widget.view, text, live);
			}
		}
	}

	/// Has the Tab key visit the views that came with a batch.
	///
	/// AppKit works out where Tab goes as a window opens, and leaves out every
	/// view that comes later. Asked again, it does so at the next press.
	fn refresh_tab_order(&self, mutations: &MutationList) {
		let parents = mutations
			.mutations()
			.iter()
			.filter_map(|mutation| match mutation {
				Mutation::InsertChild { parent, .. } => self.widget(*parent),
				_ => None,
			});

		for window in parents.filter_map(|parent| parent.view.window()) {
			window.recalculateKeyViewLoop();
		}
	}

	/// Moves keyboard focus to the widget the batch asks to focus, once its
	/// views are in place.
	///
	/// A control that takes key focus becomes the window's first responder.
	/// macOS gives buttons, switches and sliders key focus only while
	/// Keyboard Navigation is on in System Settings, and never gives it to
	/// text or containers, so those requests leave focus where it was. A
	/// screen reader says the text instead.
	/// Events stay held back as for the rest of the batch.
	fn focus_requested(&self, mutations: &MutationList) {
		let Some(id) = mutations.focus_target() else {
			return;
		};
		let Some(widget) = self.widget(id) else {
			return;
		};

		if let Some(target) = widget.key_view() {
			if let Some(window) = target.window() {
				window.makeFirstResponder(Some(target));
			}

			return;
		}

		let words = mutations
			.mutations()
			.iter()
			.rev()
			.find_map(|mutation| match mutation {
				Mutation::Create {
					id: named, props, ..
				}
				| Mutation::UpdateProps { id: named, props }
					if *named == id =>
				{
					Some(props.spoken_text())
				}
				_ => None,
			});

		if let Some(words) = words.flatten() {
			crate::accessibility::announce(&widget.view, words, Live::Polite);
		}
	}
}

impl NativeBackend for AppKitBackend {
	fn scroll_bar_width(&self) -> f32 {
		if NSScroller::preferredScrollerStyle(self.mtm) != NSScrollerStyle::Legacy {
			return 0.0;
		}

		NSScroller::scrollerWidthForControlSize_scrollerStyle(
			NSControlSize::Regular,
			NSScrollerStyle::Legacy,
			self.mtm,
		) as f32
	}

	fn presents_overlays(&self) -> bool {
		true
	}

	fn rive_visible(&self, id: NodeId) -> bool {
		self.view(id).is_some_and(|view| {
			let mut ancestor = Some(view.retain());
			while let Some(parent) = ancestor {
				if parent.alphaValue() == 0.0 {
					return false;
				}

				// SAFETY: All views belong to this UI-thread hierarchy. Retain
				// each ancestor while inspecting it; no hierarchy mutation
				// occurs.
				ancestor = unsafe { parent.superview() };
			}

			let rect = view.visibleRect();
			view.window()
				.is_some_and(|window| window.isVisible() && !window.isMiniaturized())
				&& !view.isHiddenOrHasHiddenAncestor()
				&& rect.size.width > 0.0
				&& rect.size.height > 0.0
		})
	}

	fn present_rive(&mut self, id: NodeId, frame: &leptoskit_native::RiveFrame<'_>) -> bool {
		let Some(widget) = self.widgets.get_mut(id.index()).and_then(Option::as_mut) else {
			return false;
		};
		let Control::Image {
			image_view, rive, ..
		} = &mut widget.control
		else {
			return false;
		};

		if rive.as_ref().is_none_or(|bitmap| !bitmap.matches(frame)) {
			*rive = crate::rive::Bitmap::new(frame);
		}

		let Some(bitmap) = rive else {
			return false;
		};

		if !bitmap.update(frame) {
			return false;
		}

		image_view.setImage(Some(&bitmap.image));
		NSView::setNeedsDisplay(image_view, true);
		true
	}

	fn set_dark_mode(&mut self, dark: bool) {
		let _events = self.sink.suppress();
		let appearance = aqua(dark);

		if self
			.appearance
			.as_ref()
			.is_some_and(|current| current.name().isEqualToString(&appearance.name()))
		{
			return;
		}

		for widget in self.widgets.iter().flatten() {
			widget.set_theme(Some(&appearance));
		}

		self.appearance = Some(appearance);
	}

	fn apply(&mut self, mutations: &MutationList) {
		let _events = self.sink.suppress();
		// Detaching a focused field can synchronously submit/end its editor.
		// Unhook controls that are leaving before any hierarchy mutation.
		for mutation in mutations.mutations() {
			if let Mutation::Delete { id } = mutation {
				deactivate_control(&self.expect_widget(*id).control);
			}
		}

		// AppKit's convenience constructors autorelease; draining a pool per
		// batch keeps a long-running surface from accumulating them.
		autoreleasepool(|_| {
			self.applying = true;
			for mutation in mutations.mutations() {
				self.apply_one(mutation);
			}

			self.applying = false;
			let moves_views = mutations.mutations().iter().any(|mutation| {
				matches!(
					mutation,
					Mutation::UpdateLayout { .. }
						| Mutation::InsertChild { .. }
						| Mutation::RemoveChild { .. }
				)
			});
			if moves_views {
				self.refresh_scroll_documents();
			}

			self.scroll_to_offsets();

			self.refresh_radios();
			self.refresh_animations();
			self.refresh_overlays();
			self.refresh_tab_order(mutations);
			self.focus_requested(mutations);
			self.say_new_alerts(mutations);
		});
	}

	fn create(&mut self, id: NodeId, kind: NativeKind, props: &NativeProps) {
		let mut widget = self.build(id, kind);
		apply_common(&widget.view, props, widget.kind);
		widget.sync_backdrop(props);
		widget
			.pointer
			.sync(self.mtm, &widget.view, id, &self.sink, props);
		apply_control(&mut widget.control, props);
		widget.dark_fill = dark_fill(kind, props);
		widget.set_theme(self.appearance.as_deref());
		widget.remember(props);

		if self.widgets.len() <= id.index() {
			self.widgets.resize_with(id.index() + 1, || None);
		}

		if kind == NativeKind::ScrollView {
			self.scroll_views.push(id);
		}

		if widget.is_overlay() {
			self.overlays.push(id);
		}

		self.widgets[id.index()] = Some(widget);
		self.note_scroll_offset(id, props);

		self.refresh_controls_if_unbatched();
	}

	fn update_props(&mut self, id: NodeId, props: &NativeProps) {
		let mtm = self.mtm;
		let sink = Rc::clone(&self.sink);
		let widget = self.expect_widget_mut(id);
		apply_common(&widget.view, props, widget.kind);
		widget.sync_backdrop(props);
		widget.pointer.sync(mtm, &widget.view, id, &sink, props);
		apply_control(&mut widget.control, props);
		let dark_fill = dark_fill(widget.kind, props);
		let refilled = widget.dark_fill != dark_fill;
		widget.dark_fill = dark_fill;
		let before = Aria {
			live: widget.announced.is_some().then_some(Live::Polite),
			live_text: widget.announced.take(),
			..Aria::default()
		};

		if let Some((text, live)) = props.aria().news(&before, widget.kind) {
			crate::accessibility::announce(&widget.view, text, live);
		}

		widget.remember(props);

		if refilled {
			self.expect_widget(id).set_theme(self.appearance.as_deref());
		}

		self.note_scroll_offset(id, props);
		self.refresh_controls_if_unbatched();

		if !self.applying {
			self.scroll_to_offsets();
		}
	}

	fn update_layout(&mut self, id: NodeId, x: f32, y: f32, width: f32, height: f32) {
		let widget = self.expect_widget_mut(id);
		let measured = matches!(widget.control, Control::Label(_) | Control::Button { .. });
		let mut frame = pixel_aligned(x, y, width, height, measured);

		// AppKit places an overlay. Its frame says only how large it is: a
		// sheet shifts its view to show what it holds, and a popover's view
		// fills the popover.
		if widget.is_overlay() {
			frame.origin = NSPoint::ZERO;
		}

		if let Control::Popover(popover) = &widget.control {
			popover.resize(frame.size);
		}

		let resized = widget.view.frame().size != frame.size;
		widget.view.setFrame(frame);
		sync_corners(&widget.view, widget.kind, widget.corner_radius);

		if let Some(backdrop) = &widget.backdrop {
			crate::backdrop::fit(backdrop, &widget.view);
		}

		if resized {
			widget.redraw();
		}
	}

	fn insert_child(&mut self, parent: NodeId, child: NodeId, index: usize) {
		let child_widget = self.expect_widget(child);
		let child_view = child_widget.view.clone();
		let presented = child_widget.is_overlay();
		let parent_widget = self.expect_widget(parent);
		let index = index.min(parent_widget.children.len());
		// An overlay's view is not among its parent's subviews, so the view
		// to go below is the next sibling that is.
		let below = parent_widget.children[index..]
			.iter()
			.copied()
			.find(|&sibling| !self.expect_widget(sibling).is_overlay());

		match below {
			_ if presented => {}
			Some(sibling) => {
				let sibling_view = self.expect_widget(sibling).view.clone();
				// Below the current occupant of the slot means just before it
				// in the subview order, which is drawing order.
				parent_widget.content().addSubview_positioned_relativeTo(
					&child_view,
					NSWindowOrderingMode::Below,
					Some(&sibling_view),
				);
			}
			None => parent_widget.content().addSubview(&child_view),
		}

		self.expect_widget_mut(parent).children.insert(index, child);
		self.expect_widget_mut(child).parent = Some(parent);
		self.refresh_controls_if_unbatched();
	}

	fn remove_child(&mut self, parent: NodeId, child: NodeId) {
		let child_widget = self.expect_widget_mut(child);
		child_widget.parent = None;

		// An overlay keeps its view in its own sheet or popover, and comes
		// down with the refresh, now that it has no parent to show on.
		match &child_widget.control {
			Control::Sheet(sheet) => sheet.hide(),
			Control::Popover(popover) => popover.hide(),
			_ => child_widget.view.removeFromSuperview(),
		}

		self.expect_widget_mut(parent)
			.children
			.retain(|&existing| existing != child);
		self.refresh_controls_if_unbatched();
	}

	fn delete(&mut self, id: NodeId) {
		let Some(mut widget) = self.widgets.get_mut(id.index()).and_then(Option::take) else {
			panic!("mutation deletes {id:?}, which the AppKit backend does not hold");
		};
		// The renderer detaches before deleting; this only guards against a
		// view outliving its node inside a still-live parent.
		deactivate_control(&widget.control);
		widget.pointer.stop(&widget.view);

		if widget.is_overlay() {
			self.overlays.retain(|&existing| existing != id);
		} else {
			widget.view.removeFromSuperview();
		}

		if widget.kind == NativeKind::ScrollView {
			self.scroll_views.retain(|&existing| existing != id);
		}

		self.refresh_controls_if_unbatched();
	}

	fn text_measurer(&self) -> SharedTextMeasurer {
		Arc::clone(&self.measurer)
	}
}

/// Delivers a scroll view's offset changes to `target` as
/// [`NativeEvent::Scroll`]: its clip view posts a bounds notification
/// whenever the content moves.
fn observe_scrolling(scroll: &NSScrollView, target: &ActionTarget) {
	let clip = scroll.contentView();
	clip.setPostsBoundsChangedNotifications(true);
	// SAFETY: `boundsDidChange:` is implemented by `ActionTarget` and takes
	// the posted `NSNotification`; the name is AppKit's immutable constant;
	// `deactivate_control` removes the observer before the target can go.
	unsafe {
		NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
			target,
			sel!(boundsDidChange:),
			Some(NSViewBoundsDidChangeNotification),
			Some(&clip),
		);
	}
}

/// Invalidates weak actions before dropping their controls, and always stops
/// native timers even when a caller retains a detached indicator view.
fn deactivate_control(control: &Control) {
	match control {
		Control::Button { button, target }
		| Control::Pressable { button, target }
		| Control::Toggle { button, target, .. } => {
			target.invalidate();
			// SAFETY: clearing a target/action leaves a retained detached
			// control inert.
			unsafe {
				button.setTarget(None);
				button.setAction(None);
			}
		}
		Control::Input { field, target } => {
			target.invalidate();
			// SAFETY: the owned field no longer has a live node or delegate.
			unsafe {
				field.setTarget(None);
				field.setAction(None);
				field.setDelegate(None);
			}
		}
		Control::Area { text, target, .. } => {
			target.invalidate();
			text.setDelegate(None);
		}
		Control::Switch { switch, target } => {
			target.invalidate();
			// SAFETY: clearing a target/action leaves a retained detached
			// control inert.
			unsafe {
				switch.setTarget(None);
				switch.setAction(None);
			}
		}
		Control::Slider { slider, target } => {
			target.invalidate();
			// SAFETY: clearing a target/action leaves a retained detached
			// control inert.
			unsafe {
				slider.setTarget(None);
				slider.setAction(None);
			}
		}
		Control::Scroll { target, .. } => {
			target.invalidate();
			// SAFETY: the target is a live object registered by
			// `observe_scrolling`; removing an observer is idempotent.
			unsafe {
				NSNotificationCenter::defaultCenter().removeObserver(target);
			}
		}
		Control::Progress { indicator, .. } => {
			// SAFETY: stopAnimation: accepts an optional sender and is
			// idempotent.
			unsafe {
				indicator.stopAnimation(None);
			}
		}
		Control::Sheet(sheet) => sheet.hide(),
		Control::Popover(popover) => popover.deactivate(),
		_ => {}
	}
}

impl Drop for AppKitBackend {
	fn drop(&mut self) {
		for widget in self.widgets.iter().flatten() {
			deactivate_control(&widget.control);
		}
	}
}

/// AppKit's focus ring, unless the app draws the control's focus indicator
/// itself ([`NativeProps::draws_own_focus`]), so the two never stack.
fn focus_ring(props: &NativeProps) -> NSFocusRingType {
	if props.draws_own_focus() {
		NSFocusRingType::None
	} else {
		NSFocusRingType::Default
	}
}
