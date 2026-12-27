//! Browser-side timers, window event listeners, keyboard shortcuts, HTML
//! launch-screen dismissal, and optional Rive runtime context.
//!
//! Replaces `leptos::prelude::{set_timeout, set_interval, IntervalHandle,
//! window_event_listener}` and the former `leptoskit_native::web::{shortcuts,
//! rive}` browser hooks with zero external Leptos dependencies.

use std::time::Duration;

/// Handle returned by [`set_interval_with_handle`] that clears the browser
/// interval when cleared or dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IntervalHandle {
	#[cfg(all(target_arch = "wasm32", feature = "csr"))]
	id: i32,
	#[cfg(not(all(target_arch = "wasm32", feature = "csr")))]
	_unit: (),
}

impl IntervalHandle {
	/// Cancels the interval timer.
	pub fn clear(self) {
		#[cfg(all(target_arch = "wasm32", feature = "csr"))]
		if let Some(window) = web_sys::window() {
			window.clear_interval_with_handle(self.id);
		}
	}
}

/// Schedules `cb` to run once after `duration` in a browser window (no-op on
/// non-browser targets).
pub fn set_timeout(cb: impl FnOnce() + 'static, duration: Duration) {
	#[cfg(all(target_arch = "wasm32", feature = "csr"))]
	{
		use wasm_bindgen::JsCast as _;
		use wasm_bindgen::closure::Closure;

		let Some(window) = web_sys::window() else {
			return;
		};
		let ms = i32::try_from(duration.as_millis()).unwrap_or(i32::MAX);
		let closure = Closure::once_into_js(cb);
		let _ = window
			.set_timeout_with_callback_and_timeout_and_arguments_0(closure.unchecked_ref(), ms);
	}
	#[cfg(not(all(target_arch = "wasm32", feature = "csr")))]
	let _ = (cb, duration);
}

/// Schedules `cb` to run repeatedly every `duration` in a browser window,
/// automatically cleared when the current reactive [`leptoskit_reactive::Owner`]
/// cleans up (no-op on non-browser targets).
pub fn set_interval(cb: impl Fn() + 'static, duration: Duration) {
	let _ = set_interval_with_handle(cb, duration);
}

/// Like [`set_interval`], returning an [`IntervalHandle`] so callers can cancel
/// the timer manually as well as via owner cleanup.
///
/// # Errors
///
/// Returns `Err(())` if no browser window is available or `setInterval` fails.
#[allow(
	clippy::result_unit_err,
	reason = "matches simple browser timer fallibility without an extra error enum"
)]
pub fn set_interval_with_handle(
	cb: impl Fn() + 'static,
	duration: Duration,
) -> Result<IntervalHandle, ()> {
	#[cfg(all(target_arch = "wasm32", feature = "csr"))]
	{
		use wasm_bindgen::JsCast as _;
		use wasm_bindgen::closure::Closure;

		let window = web_sys::window().ok_or(())?;
		let ms = i32::try_from(duration.as_millis()).unwrap_or(i32::MAX);
		let closure = Closure::<dyn Fn()>::new(cb);
		let id = window
			.set_interval_with_callback_and_timeout_and_arguments_0(
				closure.as_ref().unchecked_ref(),
				ms,
			)
			.map_err(|_| ())?;
		let handle = IntervalHandle { id };
		let guard = send_wrapper::SendWrapper::new(closure);
		leptoskit_reactive::on_cleanup(move || {
			handle.clear();
			drop(guard);
		});
		Ok(handle)
	}
	#[cfg(not(all(target_arch = "wasm32", feature = "csr")))]
	{
		let _ = (cb, duration);
		Ok(IntervalHandle { _unit: () })
	}
}

/// Attaches a DOM event listener for `event_name` on `window` and removes it
/// automatically when the current reactive [`leptoskit_reactive::Owner`] cleans
/// up (no-op on non-browser targets).
pub fn window_event_listener(
	event_name: &'static str,
	cb: impl Fn(web_sys_event::Event) + 'static,
) {
	#[cfg(all(target_arch = "wasm32", feature = "csr"))]
	{
		use wasm_bindgen::JsCast as _;
		use wasm_bindgen::closure::Closure;

		let Some(window) = web_sys::window() else {
			return;
		};
		let closure = Closure::<dyn Fn(web_sys::Event)>::new(cb);

		if window
			.add_event_listener_with_callback(event_name, closure.as_ref().unchecked_ref())
			.is_ok()
		{
			let guard = send_wrapper::SendWrapper::new((window, closure));
			leptoskit_reactive::on_cleanup(move || {
				let (window, closure) = guard.take();
				let _ = window.remove_event_listener_with_callback(
					event_name,
					closure.as_ref().unchecked_ref(),
				);
			});
		}
	}
	#[cfg(not(all(target_arch = "wasm32", feature = "csr")))]
	let _ = (event_name, cb);
}

/// Cross-target event type wrapper for [`window_event_listener`].
pub mod web_sys_event {
	#[cfg(all(target_arch = "wasm32", feature = "csr"))]
	pub use web_sys::Event;

	/// Placeholder event type on non-browser targets where
	/// [`super::window_event_listener`] is a no-op.
	#[cfg(not(all(target_arch = "wasm32", feature = "csr")))]
	#[derive(Clone, Debug)]
	pub struct Event;
}

/// Global window keyboard-shortcut listener forwarding unhandled keydowns to
/// `leptoskit_native::shortcut::dispatch`.
pub mod shortcuts {
	/// Starts listening for shortcut keys on `window`, once.
	pub fn listen() {
		#[cfg(all(target_arch = "wasm32", feature = "csr"))]
		imp::listen();
	}

	#[cfg(all(target_arch = "wasm32", feature = "csr"))]
	mod imp {
		use std::cell::Cell;

		use wasm_bindgen::JsCast as _;
		use wasm_bindgen::closure::Closure;

		thread_local! {
			static LISTENING: Cell<bool> = const { Cell::new(false) };
		}

		pub(super) fn listen() {
			if LISTENING.with(|listening| listening.replace(true)) {
				return;
			}

			let Some(window) = web_sys::window() else {
				return;
			};
			let listener =
				Closure::<dyn Fn(web_sys::KeyboardEvent)>::new(|event| on_keydown(&event));

			if window
				.add_event_listener_with_callback("keydown", listener.as_ref().unchecked_ref())
				.is_ok()
			{
				listener.forget();
			} else {
				LISTENING.with(|listening| listening.set(false));
			}
		}

		fn on_keydown(event: &web_sys::KeyboardEvent) {
			if event.default_prevented() || event.is_composing() || modal_open() {
				return;
			}

			let press = leptoskit_native::KeyPress {
				key: event.key(),
				ctrl: event.ctrl_key(),
				alt: event.alt_key(),
				shift: event.shift_key(),
				meta: event.meta_key(),
			};

			if leptoskit_native::shortcut::dispatch(&press, typing(event)) {
				event.prevent_default();
			}
		}

		fn modal_open() -> bool {
			web_sys::window()
				.and_then(|window| window.document())
				.and_then(|document| document.query_selector("dialog:modal").ok().flatten())
				.is_some()
		}

		fn typing(event: &web_sys::KeyboardEvent) -> bool {
			let Some(target) = event.target() else {
				return false;
			};

			if let Some(input) = target.dyn_ref::<web_sys::HtmlInputElement>() {
				return !matches!(
					input.type_().as_str(),
					"button"
						| "checkbox" | "color"
						| "file" | "image" | "radio"
						| "range" | "reset"
						| "submit"
				);
			}

			target.is_instance_of::<web_sys::HtmlTextAreaElement>()
				|| target.is_instance_of::<web_sys::HtmlSelectElement>()
				|| target
					.dyn_ref::<web_sys::HtmlElement>()
					.is_some_and(web_sys::HtmlElement::is_content_editable)
		}
	}
}

/// Browser HTML launch-screen dismissal matching `leptoskit_native::splash`.
pub mod splash {
	/// Lifts the HTML launch screen (`leptoskit_native::splash::HTML_ID`) via
	/// `window.leptoskitDismissSplash()` or direct DOM removal.
	pub fn lift_splash() {
		#[cfg(all(target_arch = "wasm32", feature = "csr"))]
		imp::lift_splash();
	}

	/// Schedules splash dismissal after the first rendered browser frame unless
	/// `leptoskit_native::splash::is_held()`.
	pub fn lift_splash_after_render() {
		#[cfg(all(target_arch = "wasm32", feature = "csr"))]
		imp::lift_splash_after_render();
	}

	#[cfg(all(target_arch = "wasm32", feature = "csr"))]
	mod imp {
		use std::cell::Cell;

		use wasm_bindgen::JsCast as _;
		use wasm_bindgen::closure::Closure;

		thread_local! {
			static SPLASH_LIFTED: Cell<bool> = const { Cell::new(false) };
		}

		#[wasm_bindgen::prelude::wasm_bindgen]
		extern "C" {
			#[wasm_bindgen(js_namespace = window, js_name = leptoskitDismissSplash, catch)]
			fn dismiss_html_splash() -> Result<(), wasm_bindgen::JsValue>;
		}

		fn splash_element() -> Option<web_sys::Element> {
			web_sys::window()?
				.document()?
				.get_element_by_id(leptoskit_native::splash::HTML_ID)
		}

		pub(super) fn lift_splash() {
			if SPLASH_LIFTED.get() {
				return;
			}

			SPLASH_LIFTED.set(true);

			if dismiss_html_splash().is_err()
				&& let Some(splash) = splash_element()
			{
				splash.remove();
			}
		}

		pub(super) fn lift_splash_after_render() {
			if SPLASH_LIFTED.get() || leptoskit_native::splash::is_held() {
				return;
			}

			if splash_element().is_none() {
				SPLASH_LIFTED.set(true);

				return;
			}

			let Some(window) = web_sys::window() else {
				return;
			};
			let cb = Closure::once_into_js(|| {
				if !leptoskit_native::splash::is_held() {
					lift_splash();
				}
			});

			let _ = window.request_animation_frame(cb.unchecked_ref());
		}
	}

	#[cfg(test)]
	mod tests {
		#[test]
		fn web_renderer_imports_the_fade_out_the_cli_defines() {
			let source = include_str!("browser.rs");
			let expected_js = format!("js_name = {},", leptoskit_native::splash::HTML_DISMISS);
			assert!(
				source.contains(&expected_js),
				"browser.rs must import window.{}",
				leptoskit_native::splash::HTML_DISMISS
			);
			assert!(
				source.contains("leptoskit_native::splash::HTML_ID"),
				"browser.rs must look the splash up by splash::HTML_ID"
			);
		}
	}
}

/// Optional browser Rive runtime provider (behind the `rive` feature).
#[cfg(all(target_arch = "wasm32", feature = "csr", feature = "rive"))]
pub mod rive {
	use leptoskit_reactive::LocalStoredValue;
	use leptoskit_reactive::provide_context;
	use leptoskit_reactive::use_context;
	use leptoskit_rive::web::Runtime;
	use send_wrapper::SendWrapper;

	#[derive(Clone)]
	struct RuntimeContext(SendWrapper<LocalStoredValue<Runtime>>);

	/// Supplies the shared Rive canvas element's app-owned browser runtime.
	pub fn provide_rive_runtime(runtime: Runtime) {
		provide_context(RuntimeContext(SendWrapper::new(LocalStoredValue::new(
			runtime,
		))));
	}

	/// Reads the provided Rive runtime, if any.
	#[must_use]
	pub fn current_rive_runtime() -> Option<Runtime> {
		use_context::<RuntimeContext>().and_then(|ctx| ctx.0.try_with_value(Clone::clone))
	}
}

/// Registers browser platform hooks (`navigator.platform` shortcut modifier,
/// `<html>` dark-mode attribute mirroring, global keyboard shortcut listener,
/// and HTML splash dismissal) into `leptoskit_native`.
pub fn install_platform_hooks() {
	#[cfg(all(target_arch = "wasm32", feature = "csr"))]
	{
		use std::sync::Once;
		use wasm_bindgen::JsCast as _;

		static INSTALLED: Once = Once::new();
		INSTALLED.call_once(|| {
			leptoskit_native::props::register_primary_is_command_hook(|| {
				thread_local! {
					static APPLE: bool = web_sys::window()
						.and_then(|window| window.navigator().platform().ok())
						.is_some_and(|platform| leptoskit_native::props::is_apple_platform(&platform));
				}
				APPLE.with(|apple| *apple)
			});

			leptoskit_native::appearance::register_change_hook(|appearance| {
				let Some(root) = web_sys::window()
					.and_then(|window| window.document())
					.and_then(|document| document.document_element())
				else {
					return;
				};

				let _ = match appearance {
					leptoskit_native::Appearance::System => {
						root.remove_attribute(leptoskit_native::appearance::ATTRIBUTE)
					}
					chosen => {
						root.set_attribute(leptoskit_native::appearance::ATTRIBUTE, chosen.as_str())
					}
				};

				if let Some(root) = root.dyn_ref::<web_sys::HtmlElement>() {
					let style = root.style();
					let _ = match appearance {
						leptoskit_native::Appearance::System => {
							style.remove_property("color-scheme").map(drop)
						}
						chosen => style.set_property("color-scheme", chosen.as_str()),
					};
				}
			});

			leptoskit_native::shortcut::register_listen_hook(shortcuts::listen);
			leptoskit_native::splash::register_dismiss_hook(splash::lift_splash);
		});
	}
}
