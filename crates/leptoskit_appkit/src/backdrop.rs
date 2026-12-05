//! Backdrop materials behind a view's content: the system's Liquid Glass
//! (`NSGlassEffectView`) on macOS 26 and later, and a within-window blur
//! (`NSVisualEffectView`) before it.

use leptoskit_native::Backdrop;
use leptoskit_native::BackdropStyle;
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2::runtime::AnyClass;
use objc2_app_kit::NSAutoresizingMaskOptions;
use objc2_app_kit::NSGlassEffectView;
use objc2_app_kit::NSGlassEffectViewStyle;
use objc2_app_kit::NSView;
use objc2_app_kit::NSVisualEffectBlendingMode;
use objc2_app_kit::NSVisualEffectMaterial;
use objc2_app_kit::NSVisualEffectState;
use objc2_app_kit::NSVisualEffectView;
use objc2_app_kit::NSWindowOrderingMode;

use crate::text::ns_color;

/// The material view a widget shows behind its children.
pub(crate) enum BackdropView {
	/// Liquid Glass, on macOS 26 and later.
	Glass(Retained<NSGlassEffectView>),
	/// A blur of the window's content behind the view, on earlier macOS.
	Blur(Retained<NSVisualEffectView>),
}

impl BackdropView {
	/// The material as a plain view.
	fn view(&self) -> &NSView {
		match self {
			Self::Glass(glass) => glass,
			Self::Blur(blur) => blur,
		}
	}
}

/// Whether this Mac has Liquid Glass. The class is new in macOS 26, and
/// messaging a class that is not there would abort.
fn has_glass() -> bool {
	AnyClass::get(c"NSGlassEffectView").is_some()
}

/// Shows, updates, or takes down `host`'s backdrop so it matches `backdrop`.
///
/// The material goes below every other subview and follows the host's size,
/// so children still draw on top in their own order, and the host's layer
/// clips it to its corners.
pub(crate) fn sync(
	host: &NSView,
	current: &mut Option<BackdropView>,
	backdrop: Option<Backdrop>,
	mtm: MainThreadMarker,
) {
	let Some(backdrop) = backdrop else {
		if let Some(old) = current.take() {
			old.view().removeFromSuperview();
		}
		return;
	};

	let material = current.get_or_insert_with(|| {
		let material = if has_glass() {
			BackdropView::Glass(NSGlassEffectView::new(mtm))
		} else {
			BackdropView::Blur(NSVisualEffectView::new(mtm))
		};
		let view = material.view();
		view.setFrame(host.bounds());
		view.setAutoresizingMask(
			NSAutoresizingMaskOptions::ViewWidthSizable
				| NSAutoresizingMaskOptions::ViewHeightSizable,
		);
		host.addSubview_positioned_relativeTo(view, NSWindowOrderingMode::Below, None);
		material
	});

	match material {
		BackdropView::Glass(glass) => {
			glass.setStyle(match backdrop.style {
				BackdropStyle::Regular => NSGlassEffectViewStyle::Regular,
				BackdropStyle::Clear => NSGlassEffectViewStyle::Clear,
			});
			let tint = backdrop.tint.map(ns_color);
			glass.setTintColor(tint.as_deref());
		}
		BackdropView::Blur(blur) => {
			blur.setMaterial(match backdrop.style {
				BackdropStyle::Regular => NSVisualEffectMaterial::HeaderView,
				BackdropStyle::Clear => NSVisualEffectMaterial::FullScreenUI,
			});
			blur.setBlendingMode(NSVisualEffectBlendingMode::WithinWindow);
			blur.setState(NSVisualEffectState::Active);
		}
	}
	fit(material, host);
}

/// Rounds the glass like its host. Liquid Glass draws its own rounded
/// edge, so it takes the host's corner radius, kept to half the shorter
/// side so `rounded-full` draws a capsule. A blur is clipped by the host's
/// layer instead.
pub(crate) fn fit(material: &BackdropView, host: &NSView) {
	if let BackdropView::Glass(glass) = material {
		let size = host.bounds().size;
		let radius = host.layer().map_or(0.0, |layer| layer.cornerRadius());
		glass.setCornerRadius(radius.min(size.width.min(size.height) / 2.0).max(0.0));
	}
}
