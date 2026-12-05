//! Backdrop materials behind a view's content: the system's Liquid Glass
//! (`UIGlassEffect`) on iOS 26 and later, and a thin blur (`UIBlurEffect`)
//! before it.

use leptoskit_native::Backdrop;
use leptoskit_native::BackdropStyle;
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2::runtime::AnyClass;
use objc2_ui_kit::UIBlurEffect;
use objc2_ui_kit::UIBlurEffectStyle;
use objc2_ui_kit::UIGlassEffect;
use objc2_ui_kit::UIGlassEffectStyle;
use objc2_ui_kit::UIView;
use objc2_ui_kit::UIViewAutoresizing;
use objc2_ui_kit::UIVisualEffect;
use objc2_ui_kit::UIVisualEffectView;

use crate::backend::color;

/// Whether this device has Liquid Glass. The class is new in iOS 26, and
/// messaging a class that is not there would abort.
fn has_glass() -> bool {
	AnyClass::get(c"UIGlassEffect").is_some()
}

/// The effect a backdrop asks for on this device.
fn effect(backdrop: Backdrop, mtm: MainThreadMarker) -> Retained<UIVisualEffect> {
	if has_glass() {
		let glass = UIGlassEffect::effectWithStyle(
			match backdrop.style {
				BackdropStyle::Regular => UIGlassEffectStyle::Regular,
				BackdropStyle::Clear => UIGlassEffectStyle::Clear,
			},
			mtm,
		);
		let tint = backdrop.tint.map(color);
		glass.setTintColor(tint.as_deref());
		Retained::into_super(glass)
	} else {
		Retained::into_super(UIBlurEffect::effectWithStyle(
			match backdrop.style {
				BackdropStyle::Regular => UIBlurEffectStyle::SystemThinMaterial,
				BackdropStyle::Clear => UIBlurEffectStyle::SystemUltraThinMaterial,
			},
			mtm,
		))
	}
}

/// Shows, updates, or takes down `host`'s backdrop so it matches `backdrop`.
///
/// The material is the host's first subview and follows its size, so
/// children still draw on top in their own order, and the host clips it to
/// its corners. It takes no touches.
pub(crate) fn sync(
	host: &UIView,
	current: &mut Option<(Retained<UIVisualEffectView>, Backdrop)>,
	backdrop: Option<Backdrop>,
	mtm: MainThreadMarker,
) {
	let Some(backdrop) = backdrop else {
		if let Some((old, _)) = current.take() {
			old.removeFromSuperview();
		}
		return;
	};

	match current {
		Some((_, shown)) if *shown == backdrop => {}
		Some((view, shown)) => {
			view.setEffect(Some(&effect(backdrop, mtm)));
			*shown = backdrop;
		}
		None => {
			let view = UIVisualEffectView::initWithEffect(
				mtm.alloc::<UIVisualEffectView>(),
				Some(&effect(backdrop, mtm)),
			);
			view.setFrame(host.bounds());
			view.setAutoresizingMask(
				UIViewAutoresizing::FlexibleWidth | UIViewAutoresizing::FlexibleHeight,
			);
			view.setUserInteractionEnabled(false);
			host.insertSubview_atIndex(&view, 0);
			*current = Some((view, backdrop));
		}
	}
}
