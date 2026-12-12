//! The root layout: the frame around every screen, with a stack navigator for
//! push / sheet / modal presentations.

use leptoskit::prelude::*;
use leptoskit_router::navigators::Presentation;
use leptoskit_router::navigators::Stack;
use leptoskit_router::navigators::StackGesture;

use crate::routes::Route;

/// Push routes by default; compose is a sheet and a photo is a modal.
pub fn navigator() -> Stack<Route> {
	Stack::new()
		.gesture(StackGesture::EdgeSwipe)
		.present(Presentation::Sheet, |route| {
			matches!(route, Route::Compose(_))
		})
		.present(Presentation::Modal, |route| {
			matches!(route, Route::Photo(_))
		})
}

/// The page inset is shared across the tab, sheet and standalone routes.
pub(crate) const PAGE: &str = "gap-4 p-4 sm:p-8 sm:gap-6";
pub(crate) const TITLE: &str = "text-3xl sm:text-4xl tracking-tight font-bold leading-tight";
pub(crate) const ACTION: &str = "min-h-12 justify-center items-center rounded-lg px-4 py-3 \
	 bg-slate-900 text-white font-semibold hover:bg-slate-700 dark:bg-slate-100 \
	 dark:text-slate-950 dark:hover:bg-slate-300";
pub(crate) const ROW: &str = "min-h-12 flex-row items-center justify-between rounded-lg border \
	 border-slate-300 \
	 p-4 font-semibold hover:bg-slate-100 dark:border-slate-700 dark:hover:bg-slate-800";
pub(crate) const BACK: &str = "min-h-11 self-start rounded-lg px-4 py-2 font-medium \
	 bg-slate-100 hover:bg-slate-200 dark:bg-slate-800 dark:hover:bg-slate-700";

/// Wraps the matched route in the app's frame.
#[component]
pub fn Layout(children: Children) -> Element {
	View()
		.class("flex-1 text-base bg-slate-50 text-slate-900 dark:bg-slate-950 dark:text-slate-100")
		.child(
			View()
				.class("flex-1 w-full max-w-3xl self-center bg-white dark:bg-slate-950")
				.child(
					View()
						.class("flex-row items-center gap-3 px-4 sm:px-8 pt-5")
						.child(Text("Field").class("text-2xl font-serif font-bold tracking-tight"))
						.child(View().class("flex-1 h-px bg-teal-200 dark:bg-teal-800")),
				)
				.children(children),
		)
}
