//! Built-in components shared by native apps and the web renderer.
//!
//! A screen returns one [`Element`] tree on every platform. These Rust builder
//! components accept Tailwind through [`Element::class`] by default; HTML and
//! platform widget types stay inside the renderers.
//!
//! ```
//! use leptoskit_native::components::Button;
//! use leptoskit_native::components::Text;
//! use leptoskit_native::components::View;
//!
//! let screen = View()
//! 	.class("p-6 gap-4 md:flex-row")
//! 	.child(Text("Hello, leptoskit").class("text-2xl font-bold"))
//! 	.child(Button("Continue").class("rounded-lg px-4 py-2"));
//! assert_eq!(screen.children.len(), 2);
//! ```
#![allow(non_snake_case)]

use crate::Element;
use crate::Role;

/// Declares the `view!` tag of a built-in component: a type with the
/// function's name, which has no values, whose `builder()` starts the element.
/// The tag's attributes call the [`Element`] builder method of the same name.
macro_rules! tag {
	($name:ident => $start:expr) => {
		#[doc = concat!(
			"The `view!` tag for [`", stringify!($name), "()`](fn@", stringify!($name), ").\n\n",
			"`<", stringify!($name), ">` starts from [`", stringify!($name), "::builder`], and each ",
			"attribute calls the [`Element`](crate::Element) method of the same name."
		)]
		#[allow(clippy::empty_enums)]
		pub enum $name {}

		impl $name {
			/// Starts this component's element for `view!`.
			#[cfg_attr(feature = "devtools", track_caller)]
			pub fn builder() -> crate::Element {
				$start
			}
		}
	};
}

mod controls;

/// Optional layout and presentation compositions built from the core
/// primitives.
///
/// Import helpers explicitly when useful. The same layouts can be expressed
/// with [`View`] and Tailwind classes; helpers introduce no native widget
/// kinds.
pub mod helpers;

/// Composable cross-platform UI kit components (`Accordion`, `AlertDialog`,
/// `Avatar`, `Breadcrumb`, `Callout`, `EmptyState`, `Pagination`,
/// `SegmentedControl`, `Sheet`, `Skeleton`, `StatCard`, `Tooltip`).
pub mod kit;

mod labels;

/// Ding-inspired toast notifications: morphing pills with spring motion.
pub mod toast;

pub use controls::*;
pub use kit::*;
pub use labels::ComponentLabels;
pub use labels::component_labels;
pub use labels::provide_component_labels;
pub(crate) use labels::provided_labels;
pub use toast::Toast;
pub use toast::ToastAction;
pub use toast::ToastIcon;
pub use toast::ToastItem;
pub use toast::ToastKind;
pub use toast::ToastOptions;
pub use toast::ToastPatch;
pub use toast::ToastPhase;
pub use toast::ToastPosition;
pub use toast::ToastViewport;
pub use toast::Toaster;
pub use toast::ToasterState;
pub use toast::WithToasts;

pub use crate::reactive::For;
pub use crate::reactive::Show;
pub use crate::vector::Affine;
pub use crate::vector::Drawing;
pub use crate::vector::FillRule;
pub use crate::vector::LineCap;
pub use crate::vector::LineJoin;
pub use crate::vector::Paint;
pub use crate::vector::PathData;
pub use crate::vector::Stroke;
pub use crate::vector::StrokeScaling;
#[cfg(feature = "svg")]
pub use crate::vector::SvgError;
pub use crate::vector::VectorAlign;
pub use crate::vector::VectorAlignment;
pub use crate::vector::VectorError;
pub use crate::vector::VectorPath;
pub use crate::vector::VectorScaling;
pub use crate::vector::ViewBox;

/// A container whose children use column layout by default.
#[inline]
#[cfg_attr(feature = "devtools", track_caller)]
pub fn View() -> Element {
	Element::view()
}

/// What a [`Text`] shows: a value, or a closure that reads one from
/// application state.
///
/// A closure is bound: the label follows the signals it reads without the
/// screen being rebuilt. It returns a `String`, or anything that becomes one,
/// such as the `&'static str` of a translated message. That is the form to
/// reach for when the text changes on its own — a timer, a frame callback, a
/// plugin reply — and it costs the same as a plain string when it does not.
pub trait IntoText {
	/// The label showing this content.
	#[cfg_attr(feature = "devtools", track_caller)]
	fn into_text(self) -> Element;
}

impl IntoText for &str {
	#[inline]
	#[cfg_attr(feature = "devtools", track_caller)]
	fn into_text(self) -> Element {
		Element::text(self)
	}
}

impl IntoText for String {
	#[inline]
	#[cfg_attr(feature = "devtools", track_caller)]
	fn into_text(self) -> Element {
		Element::text(self)
	}
}

impl IntoText for &String {
	#[inline]
	#[cfg_attr(feature = "devtools", track_caller)]
	fn into_text(self) -> Element {
		Element::text(self.clone())
	}
}

impl<F, T> IntoText for F
where
	F: Fn() -> T + Send + Sync + 'static,
	T: Into<String>,
{
	#[inline]
	#[cfg_attr(feature = "devtools", track_caller)]
	fn into_text(self) -> Element {
		Element::text_from(move || self().into())
	}
}

/// A text label with inherited font and foreground styling.
///
/// Pass a string for text that never changes, or a closure that reads a
/// signal — `Text(move || format!("Count: {}", count.get()))` — and the label
/// follows it, so writing the signal rewrites this node instead of rebuilding
/// the screen.
#[inline]
#[cfg_attr(feature = "devtools", track_caller)]
pub fn Text(content: impl IntoText) -> Element {
	content.into_text()
}

/// A section title at the given depth, starting at one for the page's prime
/// heading.
///
/// The web renderer emits a real heading element (`<h1>` to `<h6>` within
/// its range); native backends expose the heading trait, flag, or level.
#[inline]
#[cfg_attr(feature = "devtools", track_caller)]
pub fn Heading(level: u8, content: impl IntoText) -> Element {
	finish_heading(content.into_text(), level)
}

#[inline(never)]
fn finish_heading(element: Element, level: u8) -> Element {
	element
		.role(Role::Heading)
		.aria_level(u32::from(level.clamp(1, 9)))
}

/// A polite live region: screen readers announce changes to its text once
/// they are idle. The usual home of status messages.
#[inline]
#[cfg_attr(feature = "devtools", track_caller)]
pub fn Status(content: impl IntoText) -> Element {
	live_region(Role::Status, content.into_text())
}

/// An assertive live region for urgent messages, announced immediately.
#[inline]
#[cfg_attr(feature = "devtools", track_caller)]
pub fn Alert(content: impl IntoText) -> Element {
	live_region(Role::Alert, content.into_text())
}

#[inline(never)]
#[cfg_attr(feature = "devtools", track_caller)]
fn live_region(role: Role, child: Element) -> Element {
	View().role(role).child(child)
}

/// An accessible pressable control; register activation with `on_press`.
#[inline]
#[cfg_attr(feature = "devtools", track_caller)]
pub fn Button(label: impl Into<String>) -> Element {
	Element::button(label)
}

/// An image from a source understood by the platform backend.
///
/// `asset://<path>` names a PNG, JPEG, or WebP in the app's `assets/`
/// folder, and shows it on every platform: the browser loads
/// `/assets/<path>`, and the native apps read the copy `leptoskit build`
/// bundles with them (see [`crate::asset`]). A local `file://` URL also
/// works on the native hosts.
#[inline]
#[cfg_attr(feature = "devtools", track_caller)]
pub fn Image(source: impl Into<String>) -> Element {
	Element::image(source)
}

/// Filled and stroked vector paths, drawn natively on every platform.
///
/// Paths are in `view_box` coordinates. The drawing scales uniformly to fit
/// the element's frame and is centred in it; pass
/// [`VectorScaling::Stretch`](crate::VectorScaling::Stretch) to
/// [`Element::scaling`] to fill the frame on both axes instead. Stroke widths
/// are in layout units and never scale. The element has no size of its own:
/// size it with classes such as `w-6 h-6`, or `absolute inset-0` to cover its
/// parent.
///
/// A drawing with an `aria_label` is an image to assistive technology; one
/// without is decorative and hidden from it.
///
/// ```
/// use leptoskit_native::Color;
/// use leptoskit_native::PathData;
/// use leptoskit_native::Stroke;
/// use leptoskit_native::VectorPath;
/// use leptoskit_native::ViewBox;
/// use leptoskit_native::components::Vector;
///
/// let ink = Color::rgba(17, 17, 17, 255);
/// let tick = Vector(ViewBox::new(0.0, 0.0, 24.0, 24.0)?)
/// 	.class("w-6 h-6")
/// 	.aria_label("Done")
/// 	.path(
/// 		VectorPath::new(PathData::parse("M4 13 L9 18 L20 6")?)
/// 			.stroke(Stroke::new(ink, 2.0)?.round()),
/// 	);
/// # Ok::<(), leptoskit_native::VectorError>(())
/// ```
#[cfg_attr(feature = "devtools", track_caller)]
pub fn Vector(view_box: ViewBox) -> Element {
	Element::vector(view_box)
}

/// A Rive scene rendered by the native host, initially paused. Set an explicit
/// size, label or decorative state, and `running(true)` when it should animate.
#[cfg_attr(feature = "devtools", track_caller)]
pub fn Rive(playback: leptoskit_rive::Playback) -> Element {
	Element::rive(playback)
}

tag!(Rive => Element::new(crate::NativeKind::Rive));

/// A 3D scene the host owns and draws on the GPU: models from glTF, their
/// animation, lights, and the camera.
///
/// The element only says where the scene shows. Build and change the scene
/// with `leptoskit_3d::client::Scene` (`leptoskit::scene3d` with the `3d`
/// feature), whose ops go straight to the host without re-rendering this
/// element. Give it a size, such as `w-full h-96`, and an accessible label,
/// or mark it decorative with `aria_hidden(true)`.
#[cfg_attr(feature = "devtools", track_caller)]
pub fn Scene3d(scene: leptoskit_3d::SceneId) -> Element {
	Element::scene3d(scene)
}

tag!(Scene3d => Element::new(crate::NativeKind::Scene3d));

/// A 2D GPU canvas the host owns and draws with `leptoskit_canvas`: shapes,
/// Bezier paths, gradients, shadows, clips, and layers.
///
/// The element only says where the canvas shows. Build and update the canvas
/// with `leptoskit_canvas::CanvasOp` / `CanvasHub` (`leptoskit::canvas` with
/// the `canvas` feature), whose ops go straight to the host without
/// re-rendering this element. Give it a size, such as `w-full h-96`, and an
/// accessible label, or mark it decorative with `aria_hidden(true)`.
#[cfg_attr(feature = "devtools", track_caller)]
pub fn Canvas(canvas: leptoskit_canvas::CanvasId) -> Element {
	Element::canvas(canvas)
}

tag!(Canvas => Element::new(crate::NativeKind::Canvas));

/// A host-owned video player surface.
///
/// The element only says where the player shows. Create and control the player
/// with `leptoskit_plugin_video` (`guest::Video` from a Wasm guest). Give it a
/// size, such as `w-full h-64`, and an accessible label, or mark it decorative
/// with `aria_hidden(true)`.
#[cfg_attr(feature = "devtools", track_caller)]
pub fn Video(player: u32) -> Element {
	Element::video(player)
}

tag!(Video => Element::new(crate::NativeKind::Video));

/// A host-owned camera preview surface.
///
/// The element only says where the session shows. Create and control the
/// session with `leptoskit_plugin_camera` (`guest::Camera` from a Wasm guest).
/// Give it a size, such as `w-full h-64`, and an accessible label, or mark it
/// decorative with `aria_hidden(true)`.
#[cfg_attr(feature = "devtools", track_caller)]
pub fn Camera(session: u32) -> Element {
	Element::camera(session)
}

tag!(Camera => Element::new(crate::NativeKind::Camera));

/// A host-owned map surface.
///
/// The element only says where the map shows. Create and control the session
/// with `leptoskit_plugin_maps` (`guest::Maps` from a Wasm guest). Give it a
/// size, such as `w-full h-64`, and an accessible label, or mark it decorative
/// with `aria_hidden(true)`.
#[cfg_attr(feature = "devtools", track_caller)]
pub fn Map(session: u32) -> Element {
	Element::map(session)
}

tag!(Map => Element::new(crate::NativeKind::Map));

/// A host-owned Live Photo surface.
///
/// The element only says where the Live Photo shows. Create and control the
/// session with `leptoskit_plugin_live_photo` (`guest::LivePhoto` from a Wasm
/// guest). Give it a size, such as `w-full h-64`, and an accessible label, or
/// mark it decorative with `aria_hidden(true)`.
#[cfg_attr(feature = "devtools", track_caller)]
pub fn LivePhoto(session: u32) -> Element {
	Element::live_photo(session)
}

tag!(LivePhoto => Element::new(crate::NativeKind::LivePhoto));

/// Where a canvist text editor shows.
///
/// The app owns the editor through a state handle and gives this element the
/// handle's id; the document, its changes and its selection stay with the
/// handle and never pass through props. `placeholder`, `read_only`, and focus
/// work as on a [`TextArea`]. Give it an accessible label, a labelling
/// reference, or a placeholder, and a height or `min-h-*` to start from.
///
/// The editor itself comes from `leptoskit_canvist`, on the web only for now.
/// Everywhere else the element holds its place as an empty view.
#[cfg_attr(feature = "devtools", track_caller)]
pub fn CanvistEditor(editor: u32) -> Element {
	Element::canvist_editor(editor)
}

tag!(CanvistEditor => Element::new(crate::NativeKind::CanvistEditor));

/// A container whose overflowing children can scroll.
#[cfg_attr(feature = "devtools", track_caller)]
pub fn ScrollView() -> Element {
	Element::scroll_view()
}

/// An editable single-line text field.
///
/// It sizes itself from its displayed text, plus 12 layout units of height
/// for the native text-field chrome, so an unstyled field at the default font
/// size is 28 tall. A background, border, or corner radius replaces that
/// chrome, and the field is then as tall as its text plus its padding. A
/// height class such as `h-10` replaces the measured height.
#[cfg_attr(feature = "devtools", track_caller)]
pub fn TextInput() -> Element {
	Element::text_input()
}

/// An editable multi-line text field, for notes, messages, and anything else
/// longer than a line.
///
/// Enter adds a new line instead of submitting, so a `TextArea` raises no
/// `Submit` event; listen with `on_key` for a shortcut such as Ctrl+Enter.
/// It accepts the same hints as [`TextInput`]: `read_only`, `max_length`,
/// `capitalize`, `autocorrect`, and `autocomplete`. It announces itself as
/// multi-line to assistive technology.
///
/// It is as tall as its wrapped text plus 12 layout units of native chrome,
/// so it grows as the person types. A height class such as `min-h-[120px]`
/// keeps room for more lines; `h-*` fixes the height, and the field scrolls
/// past it.
#[cfg_attr(feature = "devtools", track_caller)]
pub fn TextArea() -> Element {
	Element::text_area()
}

tag!(View => View());
tag!(Text => Text(""));
tag!(Heading => Heading(2, ""));
// A live region starts empty: its text children become its one `Text`, as
// `Status(content)` builds it, rather than joining an empty one.
tag!(Status => View().role(Role::Status));
tag!(Alert => View().role(Role::Alert));
tag!(Button => Button(""));
tag!(Image => Image(""));
tag!(ScrollView => ScrollView());

tag!(Vector => Vector(ViewBox::UNIT));
tag!(TextInput => TextInput());
tag!(TextArea => TextArea());

/// Content that sits above the screen and blocks it while `open`: a
/// confirmation, a form that must be finished, an announcement.
///
/// While it is open, nothing behind it can be pressed or focused. Focus
/// moves inside when it opens, to [`initial_focus`](Element::initial_focus)
/// or the first focusable element, and returns to where it was when it
/// closes. Escape, a press on the area around the content, Android's Back
/// and a swipe down on an iOS sheet ask to close it through
/// [`on_dismiss`](Element::on_dismiss); the app closes it by building it
/// with `open` false.
///
/// The modal itself is the area around the content: it fills the screen and
/// centres its children. Style the dimming with a background class on the
/// modal, such as `bg-black/50`, and the panel with classes on the child.
/// Name it for assistive technology with `aria_label` or `aria_labelled_by`;
/// it is announced as a modal dialog.
///
/// Keep it in the tree while closed: it shows nothing and takes no space.
#[cfg_attr(feature = "devtools", track_caller)]
pub fn Modal(open: bool) -> Element {
	Element::modal(open)
}

/// Content that sits above the screen while `open`, hanging from the
/// element whose `id` is `anchor`: a menu under a button, a date picker
/// under a field.
///
/// The rest of the screen stays usable. Escape and a press anywhere outside
/// ask to close it through [`on_dismiss`](Element::on_dismiss); the app
/// closes it by building it with `open` false. Focus returns to where it was
/// when it closes. [`placement`](Element::placement) picks the side and the
/// edge that lines up with the anchor, and a popover that would leave the
/// screen flips or slides back inside it.
///
/// It is as large as its content. Keep it in the tree while closed: it
/// shows nothing and takes no space.
#[inline]
#[cfg_attr(feature = "devtools", track_caller)]
pub fn Popover(anchor: impl Into<String>, open: bool) -> Element {
	Element::popover(anchor, open)
}

/// A form container that groups named controls and coordinates submission.
///
/// On the web this renders a native `<form>` element supporting progressive
/// enhancement (`action`, `method`, `enctype`, `novalidate`) as well as
/// reactive `on_submit` handlers. On native platforms it lays out its children
/// like a `View` and dispatches `on_submit` when a descendant submit `Button`
/// is pressed or an input submits.
#[cfg_attr(feature = "devtools", track_caller)]
pub fn Form() -> Element {
	Element::form()
}

/// A non-visual named form field (`<input type="hidden">` on web, hidden
/// zero-size element on native) for posting tokens, identifiers, or state with
/// a [`Form`].
#[inline]
#[cfg_attr(feature = "devtools", track_caller)]
pub fn HiddenInput(name: impl Into<String>, value: impl Into<String>) -> Element {
	Element::hidden_input(name, value)
}

/// Renders a sanitized HTML fragment on the web (SSR and CSR) and a clean,
/// entity-decoded plain-text fallback on native platforms and terminals.
///
/// The input HTML is always sanitized through
/// [`crate::rich_text::sanitize_html`] to strip `<script>`, `<iframe>`, event
/// handlers, and unsafe URLs while keeping headings, paragraphs, links, lists,
/// code blocks, emphasis, and tables.
#[inline]
#[cfg_attr(feature = "devtools", track_caller)]
pub fn RichText(html: impl Into<String>) -> Element {
	Element::rich_text(html)
}

/// Alias for [`RichText`] for callers migrating from raw or pre-sanitized HTML
/// fragments.
#[inline]
#[cfg_attr(feature = "devtools", track_caller)]
pub fn SanitizedHtml(html: impl Into<String>) -> Element {
	Element::rich_text(html)
}

/// An accessible hyperlink (`<a href>` on web, pressable link on native) built
/// on [`Pressable`] with a visible text label.
///
/// Chain `.target(LinkTarget::NewTab)` or `.rel("nofollow")` to configure link
/// target and relation attributes.
#[inline]
#[cfg_attr(feature = "devtools", track_caller)]
pub fn Link(label: impl Into<String>, href: impl Into<String>) -> Element {
	new_link(label.into(), href.into())
}

#[inline(never)]
#[cfg_attr(feature = "devtools", track_caller)]
fn new_link(text: String, href: String) -> Element {
	Pressable(text.clone()).href(href).child(Text(text))
}

tag!(Modal => Modal(false));
tag!(Popover => Popover("", false));
tag!(Form => Form());
tag!(HiddenInput => HiddenInput("", ""));
tag!(RichText => RichText(""));
tag!(SanitizedHtml => SanitizedHtml(""));
tag!(Link => Element::new(crate::NativeKind::Pressable));
