//! What a screen reader hears of an announcement, asked for the way Narrator
//! and NVDA do: through UI Automation, from outside the window's own thread.
#![cfg(target_os = "windows")]
#![allow(
	unsafe_code,
	clippy::inline_always,
	clippy::ref_as_ptr,
	reason = "UI Automation's client interfaces are COM objects"
)]

use std::sync::mpsc;
use std::time::Duration;
use std::time::Instant;

use leptoskit_plugin_accessibility::Announcement;
use leptoskit_plugin_accessibility::Urgency;
use leptoskit_plugin_accessibility::desktop::announce;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::CLSCTX_INPROC_SERVER;
use windows::Win32::System::Com::COINIT_MULTITHREADED;
use windows::Win32::System::Com::CoCreateInstance;
use windows::Win32::System::Com::CoInitializeEx;
use windows::Win32::UI::Accessibility::CUIAutomation8;
use windows::Win32::UI::Accessibility::IUIAutomation5;
use windows::Win32::UI::Accessibility::IUIAutomationElement;
use windows::Win32::UI::Accessibility::IUIAutomationNotificationEventHandler;
use windows::Win32::UI::Accessibility::IUIAutomationNotificationEventHandler_Impl;
use windows::Win32::UI::Accessibility::NotificationKind;
use windows::Win32::UI::Accessibility::NotificationProcessing;
use windows::Win32::UI::Accessibility::NotificationProcessing_All;
use windows::Win32::UI::Accessibility::NotificationProcessing_ImportantAll;
use windows::Win32::UI::Accessibility::TreeScope_Subtree;
use windows::Win32::UI::WindowsAndMessaging::CreateWindowExW;
use windows::Win32::UI::WindowsAndMessaging::DestroyWindow;
use windows::Win32::UI::WindowsAndMessaging::DispatchMessageW;
use windows::Win32::UI::WindowsAndMessaging::MSG;
use windows::Win32::UI::WindowsAndMessaging::PM_REMOVE;
use windows::Win32::UI::WindowsAndMessaging::PeekMessageW;
use windows::Win32::UI::WindowsAndMessaging::TranslateMessage;
use windows::Win32::UI::WindowsAndMessaging::WINDOW_EX_STYLE;
use windows::Win32::UI::WindowsAndMessaging::WS_OVERLAPPEDWINDOW;
use windows::Win32::UI::WindowsAndMessaging::WS_VISIBLE;
use windows::core::BSTR;
use windows::core::Ref;
use windows::core::Result;
use windows::core::implement;
use windows::core::w;

/// How long UI Automation may take to pass something on.
const PATIENCE: Duration = Duration::from_secs(60);

type Heard = (String, NotificationProcessing);

#[implement(IUIAutomationNotificationEventHandler)]
struct Listener(mpsc::Sender<Heard>);

impl IUIAutomationNotificationEventHandler_Impl for Listener_Impl {
	fn HandleNotificationEvent(
		&self,
		_sender: Ref<'_, IUIAutomationElement>,
		_kind: NotificationKind,
		processing: NotificationProcessing,
		text: &BSTR,
		_activity: &BSTR,
	) -> Result<()> {
		let _ = self.0.send((text.to_string(), processing));
		Ok(())
	}
}

/// Listens to a window until `done` closes, from an apartment of its own.
fn listen(
	window: isize,
	heard: mpsc::Sender<Heard>,
	ready: &mpsc::Sender<()>,
	done: &mpsc::Receiver<()>,
) -> Result<()> {
	let listener: IUIAutomationNotificationEventHandler = Listener(heard).into();
	// SAFETY: This thread owns its apartment, and the window outlives it,
	// because the test joins this thread first.
	unsafe {
		CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
		let automation: IUIAutomation5 =
			CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
		let element = automation.ElementFromHandle(HWND(window as *mut _))?;
		automation.AddNotificationEventHandler(&element, TreeScope_Subtree, None, &listener)?;
		let _ = ready.send(());
		let _ = done.recv();
		automation.RemoveNotificationEventHandler(&element, &listener)
	}
}

/// Runs the window's messages until `answer` has something, which UI
/// Automation needs to reach the window.
fn wait<T>(answer: &mpsc::Receiver<T>) -> Option<T> {
	let start = Instant::now();

	while start.elapsed() < PATIENCE {
		let mut message = MSG::default();
		// SAFETY: The message is this function's own.
		unsafe {
			while PeekMessageW(&raw mut message, None, 0, 0, PM_REMOVE).as_bool() {
				let _ = TranslateMessage(&raw const message);
				DispatchMessageW(&raw const message);
			}
		}

		match answer.recv_timeout(Duration::from_millis(10)) {
			Ok(answer) => return Some(answer),
			Err(mpsc::RecvTimeoutError::Timeout) => {}
			Err(mpsc::RecvTimeoutError::Disconnected) => return None,
		}
	}

	None
}

#[test]
fn a_screen_reader_hears_announcements_with_their_urgency() {
	// SAFETY: A plain window of a class that Windows has registered.
	let window = unsafe {
		CreateWindowExW(
			WINDOW_EX_STYLE::default(),
			w!("STATIC"),
			w!("Announcements"),
			WS_OVERLAPPEDWINDOW | WS_VISIBLE,
			0,
			0,
			320,
			200,
			None,
			None,
			None,
			None,
		)
	}
	.unwrap();
	let (heard, spoken) = mpsc::channel();
	let (ready, listens) = mpsc::channel();
	let (stop, done) = mpsc::channel::<()>();
	let handle = window.0 as isize;
	let listener = std::thread::spawn(move || listen(handle, heard, &ready, &done));
	assert!(wait(&listens).is_some(), "{:?}", listener.join());

	for (text, urgency, processing) in [
		("Saved ✓", Urgency::Polite, NotificationProcessing_All),
		(
			"Signing out",
			Urgency::Assertive,
			NotificationProcessing_ImportantAll,
		),
	] {
		announce(&Announcement {
			text: text.into(),
			urgency,
		})
		.unwrap();
		assert_eq!(wait(&spoken), Some((text.to_owned(), processing)));
	}

	drop(stop);
	// The listener needs the window's messages to say goodbye.
	let (left, leaves) = mpsc::channel();
	std::thread::spawn(move || left.send(listener.join().map(|ended| ended.is_ok())));
	assert!(wait(&leaves).is_some_and(|ended| ended.unwrap()));
	// SAFETY: This thread made the window.
	unsafe { DestroyWindow(window) }.unwrap();
}
