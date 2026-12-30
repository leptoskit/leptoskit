//! Integration tests for opt-in controlled [`TextView`], `WindowsWindow` close
//! veto, and deterministic callback retirement.
#![cfg(target_os = "windows")]
#![allow(unsafe_code, reason = "exercises Win32 EDIT and clipboard messages")]

use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use leptoskit_native::Element;
use leptoskit_native::NativeSurface;
use leptoskit_native::components::*;
use leptoskit_windows::BulkTextError;
use leptoskit_windows::CloseDecision;
use leptoskit_windows::TextEditIntent;
use leptoskit_windows::TextEditKind;
use leptoskit_windows::TextSelection;
use leptoskit_windows::TextView;
use leptoskit_windows::TextViewConfig;
use leptoskit_windows::TextViewError;
use leptoskit_windows::TextViewImeMode;
use leptoskit_windows::Utf16Count;
use leptoskit_windows::WindowsBackend;
use leptoskit_windows::WindowsWindow;
use windows::Win32::Foundation::GlobalFree;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Foundation::HWND;
use windows::Win32::Foundation::LPARAM;
use windows::Win32::Foundation::WPARAM;
use windows::Win32::System::DataExchange::CloseClipboard;
use windows::Win32::System::DataExchange::EmptyClipboard;
use windows::Win32::System::DataExchange::OpenClipboard;
use windows::Win32::System::DataExchange::SetClipboardData;
use windows::Win32::System::Memory::GMEM_MOVEABLE;
use windows::Win32::System::Memory::GlobalAlloc;
use windows::Win32::System::Memory::GlobalLock;
use windows::Win32::System::Memory::GlobalUnlock;
use windows::Win32::UI::Controls::EM_CANUNDO;
use windows::Win32::UI::Controls::EM_GETSEL;
use windows::Win32::UI::Controls::EM_REPLACESEL;
use windows::Win32::UI::Controls::EM_SETREADONLY;
use windows::Win32::UI::Controls::EM_SETSEL;
use windows::Win32::UI::Controls::EM_UNDO;
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::EnumChildWindows;
use windows::Win32::UI::WindowsAndMessaging::GetClassNameW;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::Win32::UI::WindowsAndMessaging::SendMessageW;
use windows::Win32::UI::WindowsAndMessaging::WM_CHAR;
use windows::Win32::UI::WindowsAndMessaging::WM_CONTEXTMENU;
use windows::Win32::UI::WindowsAndMessaging::WM_DROPFILES;
use windows::Win32::UI::WindowsAndMessaging::WM_IME_CHAR;
use windows::Win32::UI::WindowsAndMessaging::WM_PASTE;
use windows::Win32::UI::WindowsAndMessaging::WM_SETTEXT;
use windows::Win32::UI::WindowsAndMessaging::WM_UNDO;
use windows::core::BOOL;
use windows::core::w;

const CF_UNICODETEXT: u32 = 13;

struct Fixture {
	window: WindowsWindow,
	surface: NativeSurface<WindowsBackend>,
	node: leptoskit_yoga::NodeId,
}

fn create_fixture(root: &Element) -> Fixture {
	let window = WindowsWindow::new("TextView", 480, 320).unwrap();
	let mut backend = WindowsBackend::new().unwrap();
	backend.set_dpi(window.dpi());
	let mut surface = NativeSurface::new(backend);
	let (width, height) = window.client_size().unwrap();
	surface.set_viewport(width, height);
	surface.set_root(root);
	let node = surface.root().unwrap();
	window.mount(surface.backend(), node).unwrap();
	window.show();
	window.pump_messages();
	Fixture {
		window,
		surface,
		node,
	}
}

fn edit_controls(root: HWND) -> Vec<HWND> {
	unsafe extern "system" fn visit(hwnd: HWND, out: LPARAM) -> BOOL {
		let mut class = [0_u16; 32];
		// SAFETY: `hwnd` is alive during enumeration.
		let len = unsafe { GetClassNameW(hwnd, &mut class) };
		let name = String::from_utf16_lossy(&class[..usize::try_from(len).unwrap()]);

		if name.eq_ignore_ascii_case("Edit") {
			// SAFETY: `out` points to a local `Vec<HWND>`.
			unsafe { (*(out.0 as *mut Vec<HWND>)).push(hwnd) };
		}

		true.into()
	}

	let mut found = Vec::new();
	// SAFETY: `found` lives for the duration of `EnumChildWindows`.
	let _ = unsafe { EnumChildWindows(Some(root), Some(visit), LPARAM((&raw mut found) as isize)) };
	found
}

fn first_textarea_node(
	surface: &NativeSurface<WindowsBackend>,
	root: HWND,
) -> leptoskit_yoga::NodeId {
	let edits = edit_controls(root);
	assert!(!edits.is_empty(), "expected at least one EDIT control");
	let _ = surface;
	// The fixture root is either the TextArea itself or a View containing it as child 0.
	surface.root().unwrap()
}

fn utf16(text: &str) -> Vec<u16> {
	text.encode_utf16().collect()
}

fn set_clipboard_utf16(owner: HWND, text: &[u16]) {
	let mut wide = Vec::with_capacity(text.len() + 1);
	wide.extend_from_slice(text);
	wide.push(0);
	let bytes = wide.len() * size_of::<u16>();

	// SAFETY: Allocates movable global memory, copies NUL-terminated UTF-16,
	// and transfers ownership to the clipboard on success.
	unsafe {
		let mut opened = false;

		for attempt in 0..5 {
			if OpenClipboard(Some(owner)).is_ok() {
				opened = true;
				break;
			}

			if attempt < 4 {
				std::thread::sleep(std::time::Duration::from_millis(10));
			}
		}

		assert!(opened, "OpenClipboard failed after retries");
		EmptyClipboard().unwrap();
		let mem = GlobalAlloc(GMEM_MOVEABLE, bytes).unwrap();
		let ptr = GlobalLock(mem);
		assert!(!ptr.is_null());
		std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr.cast::<u16>(), wide.len());
		let _ = GlobalUnlock(mem);

		if SetClipboardData(CF_UNICODETEXT, Some(HANDLE(mem.0))).is_err() {
			let _ = GlobalFree(Some(mem));
			let _ = CloseClipboard();
			panic!("SetClipboardData failed");
		}

		CloseClipboard().unwrap();
	}
}

fn em_getsel(hwnd: HWND) -> (u32, u32) {
	let mut start = 0_u32;
	let mut end = 0_u32;
	// SAFETY: Full 32-bit offsets on a live EDIT control.
	unsafe {
		SendMessageW(
			hwnd,
			EM_GETSEL,
			Some(WPARAM((&raw mut start) as usize)),
			Some(LPARAM((&raw mut end) as isize)),
		);
	}
	(start, end)
}

#[test]
fn exact_line_endings_and_bounded_readback() {
	let root = TextArea().class("w-60 h-32");
	let fixture = create_fixture(&root);
	let node = first_textarea_node(&fixture.surface, fixture.window.handle());
	let view = fixture
		.surface
		.backend()
		.attach_text_view(node, TextViewConfig::default(), Rc::new(|_| {}))
		.unwrap();

	let lf = utf16("a\nbc");
	view.publish(&lf, TextSelection::new(3, 4)).unwrap();
	assert_eq!(view.read_utf16(lf.len()).unwrap(), lf);
	assert_eq!(view.selection().unwrap(), TextSelection::new(3, 4));

	let crlf = utf16("a\r\nbc");
	view.publish(&crlf, TextSelection::new(4, 5)).unwrap();
	assert_eq!(view.read_utf16(crlf.len()).unwrap(), crlf);
	assert_eq!(view.selection().unwrap(), TextSelection::new(4, 5));

	assert_eq!(
		view.read_utf16(crlf.len() - 1),
		Err(TextViewError::ReadbackLimitExceeded {
			actual: crlf.len(),
			limit: crlf.len() - 1,
		})
	);
	assert_eq!(
		view.publish(
			&[u16::from(b'a'), 0, u16::from(b'b')],
			TextSelection::caret(0)
		),
		Err(TextViewError::InteriorNul)
	);
	assert_eq!(
		view.publish(&crlf, TextSelection::new(0, 6)),
		Err(TextViewError::SelectionOutOfBounds {
			selection: TextSelection::new(0, 6),
			len: 5,
		})
	);
}

#[test]
fn issue_1509_decline_accept_and_app_undo() {
	let root = TextArea().class("w-60 h-32");
	let fixture = create_fixture(&root);
	let edit = edit_controls(fixture.window.handle())[0];

	let seen = Rc::new(RefCell::new(Vec::<(TextSelection, Arc<[u16]>)>::new()));
	let accept = Rc::new(Cell::new(false));
	let view_slot: Rc<RefCell<Option<TextView>>> = Rc::new(RefCell::new(None));
	let history: Rc<RefCell<Vec<(Vec<u16>, TextSelection)>>> = Rc::new(RefCell::new(Vec::new()));

	let seen_cb = Rc::clone(&seen);
	let accept_cb = Rc::clone(&accept);
	let view_cb = Rc::clone(&view_slot);
	let history_cb = Rc::clone(&history);

	let view = fixture
		.surface
		.backend()
		.attach_text_view(
			fixture.node,
			TextViewConfig::default(),
			Rc::new(move |intent: &TextEditIntent| {
				if let TextEditKind::InsertText(units) = intent.kind() {
					seen_cb
						.borrow_mut()
						.push((intent.selection(), Arc::clone(units)));

					if accept_cb.get() {
						let view = view_cb.borrow().clone().unwrap();
						let current = view.read_utf16(1024).unwrap();
						let sel = intent.selection();
						history_cb.borrow_mut().push((current.clone(), sel));
						let mut next = current[..sel.start() as usize].to_vec();
						next.extend_from_slice(units);
						next.extend_from_slice(&current[sel.end() as usize..]);
						let caret = sel.start() + units.len() as u32;
						view.publish(&next, TextSelection::caret(caret)).unwrap();
					}
				}
			}),
		)
		.unwrap();
	*view_slot.borrow_mut() = Some(view.clone());

	let initial = utf16("a\r\nbc");
	for selection in [TextSelection::new(4, 5), TextSelection::new(5, 4)] {
		seen.borrow_mut().clear();
		history.borrow_mut().clear();
		accept.set(false);
		view.publish(&initial, selection).unwrap();

		// Decline first 'X': zero write, zero selection change, zero history, EM_CANUNDO == 0.
		// SAFETY: Live EDIT control on this thread.
		unsafe {
			PostMessageW(Some(edit), WM_CHAR, WPARAM(usize::from(b'X')), LPARAM(1)).unwrap();
		}
		fixture.window.pump_messages();
		assert_eq!(seen.borrow().len(), 1);
		assert_eq!(seen.borrow()[0].0, selection);
		assert_eq!(view.read_utf16(64).unwrap(), initial);
		assert_eq!(view.selection().unwrap(), selection);
		assert!(history.borrow().is_empty());
		// SAFETY: Query native undo buffer.
		assert_eq!(unsafe { SendMessageW(edit, EM_CANUNDO, None, None) }.0, 0);

		// Accept second 'X': publishes `a\r\nbX`, undo restores `a\r\nbc` with `c` selected.
		accept.set(true);
		// SAFETY: Live EDIT control on this thread.
		unsafe {
			PostMessageW(Some(edit), WM_CHAR, WPARAM(usize::from(b'X')), LPARAM(1)).unwrap();
		}
		fixture.window.pump_messages();
		assert_eq!(view.read_utf16(64).unwrap(), utf16("a\r\nbX"));
		assert_eq!(history.borrow().len(), 1);

		let (prev_text, prev_sel) = history.borrow_mut().pop().unwrap();
		view.publish(&prev_text, prev_sel).unwrap();
		assert_eq!(view.read_utf16(64).unwrap(), initial);
		assert_eq!(view.selection().unwrap(), selection);
	}
}

#[test]
fn pending_edits_are_revoked_on_rebind_focus_and_selection_changes() {
	let root = View()
		.class("p-2")
		.child(TextArea().class("w-40 h-20"))
		.child(TextInput().class("w-40 h-10"));
	let fixture = create_fixture(&root);
	let edits = edit_controls(fixture.window.handle());
	assert_eq!(edits.len(), 2);
	let (area_hwnd, other_hwnd) = (edits[0], edits[1]);

	// Attach directly to the TextArea child node isn't exposed by `fixture.node`,
	// so test single TextArea for rebind & selection revocation.
	let single_root = TextArea().class("w-40 h-20");
	let single = create_fixture(&single_root);
	let single_edit = edit_controls(single.window.handle())[0];
	let count = Rc::new(Cell::new(0_usize));
	let count_cb = Rc::clone(&count);
	let view = single
		.surface
		.backend()
		.attach_text_view(
			single.node,
			TextViewConfig::default(),
			Rc::new(move |_| count_cb.set(count_cb.get() + 1)),
		)
		.unwrap();

	let text = utf16("hello");
	view.publish(&text, TextSelection::new(1, 3)).unwrap();

	// 1. Rebind with identical text & selection revokes queued WM_CHAR('Z').
	// SAFETY: Live EDIT control; SendMessageW enters the subclass immediately
	// so the intent is bound and queued before `rebind`.
	unsafe {
		SendMessageW(
			single_edit,
			WM_CHAR,
			Some(WPARAM(usize::from(b'Z'))),
			Some(LPARAM(1)),
		);
	}
	assert!(view.has_pending_edits());
	let old_binding = view.binding();
	let new_binding = view.rebind(&text, TextSelection::new(1, 3)).unwrap();
	assert_ne!(old_binding, new_binding);
	single.window.pump_messages();
	assert_eq!(count.get(), 0);

	// 2. Selection change via EM_SETSEL revokes queued WM_CHAR('Z').
	// SAFETY: Live EDIT control.
	unsafe {
		SendMessageW(
			single_edit,
			WM_CHAR,
			Some(WPARAM(usize::from(b'Z'))),
			Some(LPARAM(1)),
		);
		assert!(view.has_pending_edits());
		SendMessageW(single_edit, EM_SETSEL, Some(WPARAM(2)), Some(LPARAM(4)));
	}
	single.window.pump_messages();
	assert_eq!(count.get(), 0);

	// 3. Focus change revokes queued WM_CHAR('Z').
	// SAFETY: Move focus from single_edit to other_hwnd.
	unsafe {
		let _ = SetFocus(Some(single_edit));
		SendMessageW(
			single_edit,
			WM_CHAR,
			Some(WPARAM(usize::from(b'Z'))),
			Some(LPARAM(1)),
		);
		assert!(view.has_pending_edits());
		let _ = SetFocus(Some(other_hwnd));
	}
	single.window.pump_messages();
	assert_eq!(count.get(), 0);
	let _ = area_hwnd;
}

#[test]
fn full_width_directed_selection_above_65535() {
	let root = TextArea().class("w-60 h-32");
	let fixture = create_fixture(&root);
	let edit = edit_controls(fixture.window.handle())[0];
	let captured = Rc::new(RefCell::new(None::<TextSelection>));
	let captured_cb = Rc::clone(&captured);
	let view = fixture
		.surface
		.backend()
		.attach_text_view(
			fixture.node,
			TextViewConfig::default(),
			Rc::new(move |intent| {
				*captured_cb.borrow_mut() = Some(intent.selection());
			}),
		)
		.unwrap();

	let doc = vec![u16::from(b'a'); 70_000];
	let sel = TextSelection::new(66_004, 66_000);
	view.publish(&doc, sel).unwrap();
	assert_eq!(em_getsel(edit), (66_000, 66_004));
	assert_eq!(view.selection().unwrap(), sel);

	// SAFETY: Live EDIT control.
	unsafe {
		PostMessageW(Some(edit), WM_CHAR, WPARAM(usize::from(b'Q')), LPARAM(1)).unwrap();
	}
	fixture.window.pump_messages();
	assert_eq!(*captured.borrow(), Some(sel));
}

#[test]
fn clipboard_bulk_paste_bounds_and_sequence_check() {
	let root = TextArea().class("w-60 h-32");
	let fixture = create_fixture(&root);
	let edit = edit_controls(fixture.window.handle())[0];
	let last_bulk = Rc::new(RefCell::new(None));
	let last_cb = Rc::clone(&last_bulk);
	let view = fixture
		.surface
		.backend()
		.attach_text_view(
			fixture.node,
			TextViewConfig::default(),
			Rc::new(move |intent| {
				if let TextEditKind::Paste(bulk) = intent.kind() {
					*last_cb.borrow_mut() = Some(bulk.clone());
				}
			}),
		)
		.unwrap();
	view.publish_str("base", TextSelection::caret(4)).unwrap();

	let ok_payload = vec![u16::from(b'k'); 4096];
	set_clipboard_utf16(fixture.window.handle(), &ok_payload);
	// SAFETY: Trigger WM_PASTE.
	unsafe {
		SendMessageW(edit, WM_PASTE, None, None);
	}
	fixture.window.pump_messages();
	let bulk = last_bulk.borrow_mut().take().unwrap();
	assert_eq!(bulk.utf16_count(), Utf16Count::Exact(4096));
	assert_eq!(bulk.acquire(4096).unwrap().as_ref(), ok_payload.as_slice());

	let big_payload = vec![u16::from(b'b'); 4097];
	set_clipboard_utf16(fixture.window.handle(), &big_payload);
	// SAFETY: Trigger WM_PASTE.
	unsafe {
		SendMessageW(edit, WM_PASTE, None, None);
	}
	fixture.window.pump_messages();
	let bulk = last_bulk.borrow_mut().take().unwrap();
	assert!(bulk.utf16_count().exceeds(4096));
	assert!(matches!(
		bulk.acquire(4096),
		Err(BulkTextError::LimitExceeded { limit: 4096, .. })
	));

	// Re-attach with host max_bulk_utf16_units == 4096 and verify AtLeast(4097).
	view.detach();
	let capped_cb = Rc::clone(&last_bulk);
	let capped_view = fixture
		.surface
		.backend()
		.attach_text_view(
			fixture.node,
			TextViewConfig {
				max_bulk_utf16_units: 4096,
				..Default::default()
			},
			Rc::new(move |intent| {
				if let TextEditKind::Paste(bulk) = intent.kind() {
					*capped_cb.borrow_mut() = Some(bulk.clone());
				}
			}),
		)
		.unwrap();
	capped_view
		.publish_str("base", TextSelection::caret(4))
		.unwrap();
	set_clipboard_utf16(fixture.window.handle(), &big_payload);
	// SAFETY: Trigger WM_PASTE.
	unsafe {
		SendMessageW(edit, WM_PASTE, None, None);
	}
	fixture.window.pump_messages();
	let capped_bulk = last_bulk.borrow_mut().take().unwrap();
	assert_eq!(capped_bulk.utf16_count(), Utf16Count::AtLeast(4097));
	assert!(capped_bulk.utf16_count().exceeds(4096));
	assert!(matches!(
		capped_bulk.acquire(4096),
		Err(BulkTextError::LimitExceeded {
			count: Utf16Count::AtLeast(4097),
			limit: 4096,
		})
	));

	// Change clipboard between WM_PASTE and acquire -> SourceChanged.
	set_clipboard_utf16(fixture.window.handle(), &ok_payload);
	// SAFETY: Trigger WM_PASTE.
	unsafe {
		SendMessageW(edit, WM_PASTE, None, None);
	}
	fixture.window.pump_messages();
	let bulk = last_bulk.borrow_mut().take().unwrap();
	set_clipboard_utf16(fixture.window.handle(), &utf16("changed"));
	assert_eq!(bulk.acquire(4096), Err(BulkTextError::SourceChanged));
}

#[test]
fn surrogates_ime_modes_and_blocked_routes() {
	let root = TextArea().class("w-60 h-32");
	let fixture = create_fixture(&root);
	let edit = edit_controls(fixture.window.handle())[0];
	let events = Rc::new(RefCell::new(Vec::<String>::new()));
	let events_cb = Rc::clone(&events);
	let view = fixture
		.surface
		.backend()
		.attach_text_view(
			fixture.node,
			TextViewConfig {
				ime: TextViewImeMode::CommitOnly,
				..Default::default()
			},
			Rc::new(move |intent| match intent.kind() {
				TextEditKind::InsertText(u) => events_cb.borrow_mut().push(format!("insert:{u:?}")),
				TextEditKind::ImeCommit(b) => events_cb
					.borrow_mut()
					.push(format!("ime:{:?}", b.acquire(64).unwrap())),
				_ => {}
			}),
		)
		.unwrap();
	view.publish_str("abc", TextSelection::caret(1)).unwrap();

	// SAFETY: Surrogate pair, WM_IME_CHAR, and blocked mutating messages.
	unsafe {
		SendMessageW(edit, WM_CHAR, Some(WPARAM(0xD83D)), Some(LPARAM(1)));
		SendMessageW(edit, WM_CHAR, Some(WPARAM(0xDE00)), Some(LPARAM(1)));
		SendMessageW(edit, WM_IME_CHAR, Some(WPARAM(0x0041)), Some(LPARAM(1)));
		SendMessageW(edit, WM_CONTEXTMENU, None, None);
		SendMessageW(edit, WM_DROPFILES, None, None);
		SendMessageW(
			edit,
			WM_SETTEXT,
			None,
			Some(LPARAM(w!("hijack").as_ptr() as isize)),
		);
		SendMessageW(
			edit,
			EM_REPLACESEL,
			None,
			Some(LPARAM(w!("hijack").as_ptr() as isize)),
		);
		SendMessageW(edit, WM_UNDO, None, None);
		SendMessageW(edit, EM_UNDO, None, None);
		SendMessageW(edit, EM_SETREADONLY, Some(WPARAM(0)), None);
	}
	fixture.window.pump_messages();
	assert_eq!(view.read_utf16(64).unwrap(), utf16("abc"));
	assert_eq!(
		*events.borrow(),
		vec![
			format!("insert:{:?}", [0xD83D_u16, 0xDE00_u16].as_slice()),
			format!("ime:{:?}", [0x0041_u16].as_slice()),
		]
	);

	// Detach and reattach with IME disabled.
	view.detach();
	events.borrow_mut().clear();
	let events_cb = Rc::clone(&events);
	let view2 = fixture
		.surface
		.backend()
		.attach_text_view(
			fixture.node,
			TextViewConfig {
				ime: TextViewImeMode::Disabled,
				..Default::default()
			},
			Rc::new(move |intent| {
				if let TextEditKind::ImeCommit(_) = intent.kind() {
					events_cb.borrow_mut().push("ime".into());
				}
			}),
		)
		.unwrap();
	view2.publish_str("abc", TextSelection::caret(1)).unwrap();
	// SAFETY: WM_IME_CHAR must be suppressed when IME is disabled.
	unsafe {
		SendMessageW(edit, WM_IME_CHAR, Some(WPARAM(0x0041)), Some(LPARAM(1)));
	}
	fixture.window.pump_messages();
	assert!(events.borrow().is_empty());
}

#[test]
fn window_close_veto_and_callback_retirement() {
	let root = TextArea().class("w-60 h-32");
	let fixture = create_fixture(&root);

	let view_token = Rc::new(());
	let view_weak = Rc::downgrade(&view_token);
	let view = fixture
		.surface
		.backend()
		.attach_text_view(
			fixture.node,
			TextViewConfig::default(),
			Rc::new(move |_| {
				let _ = &view_token;
			}),
		)
		.unwrap();

	let close_token = Rc::new(());
	let close_weak = Rc::downgrade(&close_token);
	let allow_close = Rc::new(Cell::new(false));
	let allow_cb = Rc::clone(&allow_close);
	fixture.window.set_close_listener(Rc::new(move || {
		let _ = &close_token;
		if allow_cb.get() {
			CloseDecision::Allow
		} else {
			CloseDecision::Veto
		}
	}));

	// Detach retires TextView callbacks while window stays open.
	view.detach();
	assert!(view.callbacks_retired());
	assert!(view_weak.upgrade().is_none());
	assert!(fixture.window.is_open());

	// Attach a second TextView and leave it attached so WM_NCDESTROY retires it.
	let view2_token = Rc::new(());
	let view2_weak = Rc::downgrade(&view2_token);
	let view2 = fixture
		.surface
		.backend()
		.attach_text_view(
			fixture.node,
			TextViewConfig::default(),
			Rc::new(move |_| {
				let _ = &view2_token;
			}),
		)
		.unwrap();

	// Veto keeps window open.
	fixture.window.request_close().unwrap();
	fixture.window.pump_messages();
	assert!(fixture.window.is_open());
	assert!(!fixture.window.callbacks_retired());

	// Allow closes window and retires both window and still-attached TextView callbacks.
	allow_close.set(true);
	fixture.window.request_close().unwrap();
	fixture.window.pump_messages();
	assert!(!fixture.window.is_open());
	assert!(fixture.window.callbacks_retired());
	assert!(close_weak.upgrade().is_none());
	assert!(view2.callbacks_retired());
	assert!(view2_weak.upgrade().is_none());
}
