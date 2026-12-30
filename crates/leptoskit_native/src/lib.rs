//! <!-- {=nativeSummary|trim|linePrefix:"//! ":true} -->
//!
//! Cross-platform UI primitives (`View`, `Text`, `Button`, `TextInput`, `ScrollView`, …),
//! built-in Tailwind style compiler, accessibility properties, and mutation tree protocol.
//! Native backends implement `NativeBackend` to render real OS widgets, while
//! `leptoskit_web` renders the exact same builder trees directly to the browser DOM and SSR
//! HTML. App code reaches it through `leptoskit::prelude`.
//!
//! <!-- {/nativeSummary} -->
//!
//! A React Native-style renderer, fully rewritten in Rust: apps describe their
//! interface as a tree of [`Element`]s, and the renderer turns successive
//! descriptions into minimal mutation batches that a platform
//! [`NativeBackend`] applies to real native widgets — never a web view.
//!
//! The pipeline per commit:
//!
//! 1. [`NativeSurface::set_root`] receives the new element tree.
//! 2. The surface diffs it against the committed shadow tree and produces a
//!    [`MutationList`] (create, update props, insert, remove, delete).
//! 3. The backend applies the batch to real widgets.
//! 4. [`leptoskit_yoga`] lays the tree out, and only changed frames are pushed
//!    as [`Mutation::UpdateLayout`].
//! 5. Events flow back through [`NativeSurface::dispatch_event`], bubbling
//!    through handlers exactly like the DOM.
#![doc(
	html_logo_url = "https://raw.githubusercontent.com/leptoskit/leptoskit/main/docs/src/assets/icon.svg"
)]
#![doc(
	html_favicon_url = "https://raw.githubusercontent.com/leptoskit/leptoskit/main/docs/src/assets/mark.svg"
)]

#[cfg(any(test, all(target_arch = "wasm32", feature = "allocator")))]
mod allocator;
pub mod appearance;

/// The native guest's allocator: free lists per size class over Rust's
/// default, which spends a fifth of a rebuilt frame placing blocks.
#[cfg(all(
	target_arch = "wasm32",
	feature = "allocator",
	not(target_feature = "atomics")
))]
#[global_allocator]
static ALLOCATOR: allocator::Allocator<std::alloc::System> =
	allocator::Allocator::new(std::alloc::System);

pub mod aria;
pub mod asset;
pub mod backend;
pub mod components;
pub mod controls;
pub mod date_time;
#[cfg(feature = "devtools")]
pub mod devtools;
#[cfg(any(not(target_arch = "wasm32"), feature = "surface"))]
pub mod direct;
pub mod element;
pub mod flatten;
pub mod focus;
pub mod fonts;
pub mod gesture;
pub mod splash;

mod hash;
mod keyed;
pub mod layout_style;
#[cfg(any(not(target_arch = "wasm32"), feature = "surface", feature = "guest"))]
mod links;
mod local;
pub mod memo;
pub mod motion;
pub mod overlay;
pub mod props;
pub mod reactive;
pub mod remember;
pub mod reveal;
pub mod rich_text;
mod select;
pub mod shortcut;
pub mod store;
#[cfg(any(not(target_arch = "wasm32"), feature = "surface"))]
pub mod surface;
#[cfg_attr(
	all(
		target_arch = "wasm32",
		any(feature = "static-tailwind", leptoskit_static_tailwind),
		not(feature = "guest")
	),
	allow(dead_code)
)]
pub mod tailwind;
pub mod target;
#[cfg(any(not(target_arch = "wasm32"), feature = "surface"))]
mod text_scale;
pub mod vector;

pub mod view;
#[cfg(feature = "serde")]
pub mod wire;

#[cfg(feature = "guest")]
pub mod guest;

pub use appearance::Appearance;
pub use aria::Aria;
pub use aria::Current;
pub use aria::HasPopup;
pub use aria::Invalid;
pub use aria::Live;
pub use aria::Orientation;
pub use aria::Role;
pub use aria::Tristate;
pub use backend::HeadlessBackend;
pub use backend::Mutation;
pub use backend::MutationList;
pub use backend::NativeBackend;
pub use controls::ControlTreeError;
pub use controls::ControlValueError;
pub use controls::Progress;
pub use controls::ProgressValue;
pub use controls::RadioGroup;
pub use controls::SliderState;
pub use date_time::DateTimeError;
#[cfg(any(not(target_arch = "wasm32"), feature = "surface"))]
pub use direct::DirectHost;
pub use element::Element;
pub use element::NativeEventSlot;
pub use focus::Arrival;
pub use focus::FocusRequest;
pub use gesture::Gesture;
pub use gesture::GestureAxis;
pub use gesture::GestureEvent;
pub use gesture::GestureGroupMode;
pub use gesture::GestureSpec;
pub use gesture::GestureState;
pub use gesture::MAX_GESTURE_DEPTH;
pub use gesture::MAX_GESTURE_NODES;
pub use gesture::PointerDecision;
pub use gesture::PointerKind;
pub use gesture::PointerPhase;
pub use gesture::PointerRoute;
pub use gesture::PointerSample;
pub use layout_style::LayoutStyle;
pub use leptoskit_animation as animation;
pub use leptoskit_animation::Animation;
pub use leptoskit_animation::Transform;
pub use leptoskit_canvas::CanvasId;
pub use leptoskit_rive::Error as RiveError;
pub use leptoskit_rive::Frame as RiveFrame;
pub use motion::Easing;
pub use motion::Inset;
pub use motion::Motion;
pub use motion::Pose;
pub use motion::Spring;
pub use motion::ViewPhase;
pub use motion::ViewRange;
pub use overlay::Overlay;
pub use overlay::Placement;
pub use props::ApproxTextMeasurer;
pub use props::Backdrop;
pub use props::BackdropStyle;
pub use props::BorderWidths;
pub use props::BoxShadow;
pub use props::ButtonType;
pub use props::Capitalize;
pub use props::Color;
pub use props::CornerRadii;
pub use props::EventOutcome;
pub use props::FocusIndicator;
pub use props::FontFamily;
pub use props::FontWeight;
pub use props::FormEnctype;
pub use props::FormMethod;
pub use props::GestureCallbackEvent;
pub use props::HoverTracking;
pub use props::KeyPress;
pub use props::Keyboard;
pub use props::LayoutRect;
pub use props::LineHeight;
pub use props::LinkTarget;
pub use props::NativeEvent;
pub use props::NativeKind;
pub use props::NativeProps;
pub use props::PointerEvent;
pub use props::PropValue;
pub use props::Rare;
pub use props::RareProps;
pub use props::ScrollOffset;
pub use props::SelectOption;
pub use props::SharedTextMeasurer;
pub use props::SubmitLabel;
pub use props::TextAlign;
pub use props::TextContent;
pub use props::TextMeasurer;
pub use props::TextSpan;
pub use props::TextStyle;
pub use props::WheelEvent;
pub use props::caret_in_new_text;
pub use reactive::ErrorBoundary;
pub use reactive::Suspense;
pub use reactive::ThemeScope;
pub use reveal::Reveal;
pub use reveal::RevealRequest;
pub use reveal::ScrollAlign;
pub use select::SelectRow;
#[cfg(any(not(target_arch = "wasm32"), feature = "surface"))]
pub use surface::Frame;
#[cfg(any(not(target_arch = "wasm32"), feature = "surface"))]
pub use surface::NativeSurface;
#[cfg(all(feature = "rive", not(target_arch = "wasm32")))]
pub use surface::RiveEnvironment;
#[cfg(all(feature = "rive", not(target_arch = "wasm32")))]
pub use surface::RivePresenter;
#[cfg(any(not(target_arch = "wasm32"), feature = "surface"))]
pub use surface::SourcePatch;
pub use tailwind::ClassError;
pub use tailwind::StyleContext;
pub use tailwind::Tailwind;
pub use tailwind::Theme;
pub use tailwind::ThemeLength;
pub use tailwind::ThemeOverrides;
#[cfg(any(not(target_arch = "wasm32"), feature = "surface"))]
pub use text_scale::TextScale;
pub use vector::Affine;
pub use vector::Drawing;
pub use vector::FillRule;
pub use vector::LineCap;
pub use vector::LineJoin;
pub use vector::Paint;
pub use vector::PathData;
pub use vector::Stroke;
pub use vector::StrokeScaling;
#[cfg(feature = "svg")]
pub use vector::SvgError;
pub use vector::VectorAlign;
pub use vector::VectorAlignment;
pub use vector::VectorError;
pub use vector::VectorPath;
pub use vector::VectorScaling;
pub use vector::ViewBox;
pub use view::Children;
pub use view::Fragment;
pub use view::IntoChildren;
pub use view::IntoView;
