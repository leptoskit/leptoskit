//! Crash reports from the browser: panics, errors nothing caught, and
//! promises that failed with nothing waiting for them.
//!
//! **Nothing is sent until the person has agreed.** An app calls [`init`]
//! when it starts, asks when it suits the app, and passes the answer to
//! [`set_consent`], which remembers it. Until then, crashes aren't sent, and
//! aren't kept to send later either.
//!
//! A report is a [`Report`], which has no message in it. It's sent without
//! cookies and without the page's address, so nothing in it, or beside it,
//! says who the person is.
//!
//! This is separate from analytics: it has a consent of its own, and works
//! in an app that records no events.

use std::cell::Cell;
use std::cell::RefCell;

use wasm_bindgen::JsValue;
use wasm_bindgen::closure::Closure;

use super::Platform as _;
use super::stack;
use super::web::Browser;
use crate::crash::ErrorName;
use crate::crash::Few;
use crate::crash::Frame;
use crate::crash::Id;
use crate::crash::Kind;
use crate::crash::Place;
use crate::crash::Platform;
use crate::crash::Report;
use crate::crash::Reports;
use crate::crash::Route;
use crate::crash::SourceFile;
use crate::crash::Version;

/// How the browser reports crashes.
#[derive(Clone, Debug)]
pub struct Options {
	/// The app's version: `env!("CARGO_PKG_VERSION")`. One that isn't
	/// written like a version is sent as `0`.
	pub version: &'static str,
	/// The pattern of the route now shown, as
	/// [`web::Options::route`](super::web::Options::route) is. By default
	/// it's empty, and reports don't say which.
	pub route: fn() -> String,
	/// Whether the person is asked first.
	pub consent: Consent,
	/// Where reports go: the service's route on the app's origin.
	pub endpoint: String,
}

impl Default for Options {
	fn default() -> Self {
		Self {
			version: "0",
			route: String::new,
			consent: Consent::Ask,
			endpoint: "/_leptoskit/services/analytics/v1/crashes".into(),
		}
	}
}

/// Whether reports wait for the person's answer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Consent {
	/// Nothing is sent until [`set_consent`] is told yes.
	#[default]
	Ask,
	/// Reports are sent without asking, for an app whose people agreed some
	/// other way, such as staff on an internal tool. [`set_consent`] can
	/// still turn them off.
	NotNeeded,
}

/// The most different crashes one page load reports.
const MAX_CRASHES: usize = 10;

const CONSENT_KEY: &str = "lk_crash_reports";

struct State {
	options: Options,
	/// The person's answer, or `None` before they gave one.
	answer: Option<bool>,
	/// This page load.
	session: Id,
	/// Which build this is, when it kept its functions' names.
	build: Option<Id>,
	/// What was already reported, so a crash in a loop is sent once.
	sent: Vec<Crash>,
}

/// What makes two crashes the same to this page.
#[derive(PartialEq)]
struct Crash {
	kind: Kind,
	error: ErrorName,
	place: Option<Place>,
	frames: Vec<Frame>,
}

thread_local! {
	static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
	/// Whether a panic was just reported. It stops the module, which the
	/// browser then reports as an error of its own.
	static PANICKED: Cell<bool> = const { Cell::new(false) };
}

/// Starts reporting this page's crashes, once the person agreed: now, if they
/// did on an earlier visit. Calling it again does nothing.
///
/// Call it before the app renders, so a crash while it does is seen.
pub fn init(options: Options) {
	if !in_page() || STATE.with_borrow(Option::is_some) {
		return;
	}

	let answer = match storage_get(CONSENT_KEY).as_deref() {
		Some("1") => Some(true),
		Some("0") => Some(false),
		_ => None,
	};
	let mut session = [0; 16];
	Browser.fill_random(&mut session);
	STATE.set(Some(State {
		options,
		answer,
		session: Id(session),
		build: build_id(&wasm_bindgen::module()).try_into().ok().map(Id),
		sent: Vec::new(),
	}));

	let previous = std::panic::take_hook();
	std::panic::set_hook(Box::new(move |panic| {
		previous(panic);
		// What it panicked with isn't read: it can quote what the person was
		// doing.
		let place = panic.location().and_then(|location| {
			Some(Place {
				file: SourceFile::within_project(location.file())?,
				line: location.line(),
				column: location.column(),
			})
		});
		PANICKED.set(true);
		report(Crash {
			kind: Kind::Panic,
			error: ErrorName::panic(),
			place,
			frames: stack::frames(&stack_here()),
		});
	}));

	let failed =
		Closure::<dyn FnMut(bool, String, String)>::new(|is_rejection, name, stack: String| {
			failed(is_rejection, name, &stack);
		});
	watch_errors(&failed);
	failed.forget();
}

/// The person's answer: `true` when they agreed to crash reports, `false`
/// when they didn't, and `None` when they haven't been asked, which is when
/// an app asks.
pub fn consent() -> Option<bool> {
	STATE.with_borrow(|state| state.as_ref()?.answer)
}

/// Remembers the person's answer, in `localStorage`, and follows it from now
/// on. They can change it whenever the app lets them.
pub fn set_consent(agreed: bool) {
	STATE.with_borrow_mut(|state| {
		if let Some(state) = state {
			state.answer = Some(agreed);
			storage_set(CONSENT_KEY, Some(if agreed { "1" } else { "0" }));
		}
	});
}

/// An error nothing caught, or a promise's when `is_rejection`: its name and
/// its stack, without its message, which never leaves JavaScript.
fn failed(is_rejection: bool, name: String, stack: &str) {
	if PANICKED.replace(false) && name == "RuntimeError" {
		return;
	}

	let frames = stack::frames(stack);
	report(Crash {
		kind: if is_rejection {
			Kind::Rejection
		} else {
			Kind::Error
		},
		error: ErrorName::new(name).unwrap_or_else(ErrorName::unknown),
		place: frames
			.first()
			.filter(|frame| frame.function.is_none())
			.and_then(|frame| frame.place.clone()),
		frames,
	});
}

/// Sends `crash`, if the person agreed and this page hasn't sent it.
fn report(crash: Crash) {
	// A panic can come from anywhere, so nothing here may panic: not even
	// when the state is in use.
	let route = STATE
		.with(|state| Some(state.try_borrow().ok()?.as_ref()?.options.route))
		.map(|route| route())
		.and_then(Route::new);
	STATE.with(|state| {
		let Ok(mut state) = state.try_borrow_mut() else {
			return;
		};
		let Some(state) = state.as_mut() else { return };
		let agreed = state
			.answer
			.unwrap_or(state.options.consent == Consent::NotNeeded);

		if !agreed || state.sent.len() >= MAX_CRASHES || state.sent.contains(&crash) {
			return;
		}

		let mut id = [0; 16];
		Browser.fill_random(&mut id);
		let report = Report {
			id: Id(id),
			session: state.session,
			ago: 0,
			kind: crash.kind,
			error: crash.error.clone(),
			place: crash.place.clone(),
			frames: Few::first(crash.frames.clone()),
			version: Version::or_zero(state.options.version),
			build: state.build,
			platform: Platform::Web,
			os: None,
			route,
			times: 1,
		};
		let reports = Reports {
			reports: Few::first([report]),
		};
		send_report(&state.options.endpoint, &reports.to_json());
		state.sent.push(crash);
	});
}

// Small functions rather than web-sys, as in `web`. `watch_errors` passes on
// an error's name and its stack without the message a browser puts in front
// of it, and only when the app's own code is in it: browser extensions fail
// on the same page. `send_report` leaves out cookies and the page's address,
// and no answer is waited for.
#[wasm_bindgen::prelude::wasm_bindgen(inline_js = r#"
const g=globalThis,c=(f,e)=>{try{return f()}catch(_){return e}};
export const in_page=()=>typeof window!=="undefined";
export const storage_get=k=>c(()=>g.localStorage.getItem(k),null);
export const storage_set=(k,v)=>c(()=>g.localStorage.setItem(k,v));
export const build_id=m=>c(()=>new Uint8Array(WebAssembly.Module.customSections(m,"build_id")[0]),new Uint8Array());
export const stack_here=()=>{const E=Error,l=E.stackTraceLimit;E.stackTraceLimit=50;const s=new E().stack;E.stackTraceLimit=l;return s||""};
export const watch_errors=f=>{const h=(r,e,w)=>c(()=>{const n=String(e?.name||""),m=String(e?.message||"");let s=String(e?.stack||"");const i=m?s.indexOf(m):-1;if(i>=0&&i<=n.length+2)s=s.slice(i+m.length);s=s||w;if(s.includes(location.origin)||s.includes("wasm-function"))f(r,n,s)});addEventListener("error",e=>h(false,e.error,e.filename?`@${e.filename}:${e.lineno}:${e.colno}`:""));addEventListener("unhandledrejection",e=>h(true,e.reason,""))};
export const send_report=(u,b)=>{c(()=>{fetch(u,{method:"POST",body:b,keepalive:true,credentials:"omit",referrerPolicy:"no-referrer"}).catch(()=>{})})};
"#)]
extern "C" {
	fn in_page() -> bool;
	fn storage_get(key: &str) -> Option<String>;
	fn storage_set(key: &str, value: Option<&str>);
	fn build_id(module: &JsValue) -> Vec<u8>;
	fn stack_here() -> String;
	fn watch_errors(failed: &Closure<dyn FnMut(bool, String, String)>);
	fn send_report(url: &str, body: &str);
}
