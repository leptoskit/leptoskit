#![cfg(target_os = "windows")]
#![allow(unsafe_code, clippy::all, clippy::pedantic)]
use leptoskit_native::NativeSurface;
use leptoskit_native::components::*;
use leptoskit_windows::{WindowsBackend, WindowsWindow};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_GETFONT, WM_SETTINGCHANGE};

#[test]
fn text_grows_with_the_setting() {
	let window = WindowsWindow::new("Text", 400, 300).unwrap();
	let mut backend = WindowsBackend::new().unwrap();
	backend.set_dpi(window.dpi());
	let mut surface = NativeSurface::new(backend);
	surface.set_viewport(400.0, 300.0);
	surface.set_text_scale(WindowsWindow::text_scale());
	surface.set_root(
		&View()
			.child(Text("Hello there, everyone").class("text-sm"))
			.child(Button("Send")),
	);
	let root = surface.root().unwrap();
	window.mount(surface.backend(), root).unwrap();
	window.show();
	window.pump_messages();
	window.take_settings_change();
	let kids = surface.children(root).to_vec();
	let sizes = |s: &NativeSurface<WindowsBackend>| {
		kids.iter()
			.map(|k| {
				let f = s.frame(*k).unwrap();
				(f.width, f.height)
			})
			.collect::<Vec<_>>()
	};
	let before = sizes(&surface);
	assert_eq!(WindowsWindow::text_scale().factor(), 1.0);
	std::fs::write("before.png", window.snapshot_png().unwrap()).unwrap();
	let ok = std::process::Command::new("reg")
		.args([
			"add",
			r"HKCU\Software\Microsoft\Accessibility",
			"/v",
			"TextScaleFactor",
			"/t",
			"REG_DWORD",
			"/d",
			"200",
			"/f",
		])
		.status()
		.unwrap();
	assert!(ok.success());
	unsafe {
		SendMessageW(
			window.handle(),
			WM_SETTINGCHANGE,
			Some(WPARAM(0)),
			Some(LPARAM(0)),
		);
	}
	assert!(window.take_settings_change());
	assert_eq!(WindowsWindow::text_scale().factor(), 2.0);
	surface.set_text_scale(WindowsWindow::text_scale());
	window.pump_messages();
	let after = sizes(&surface);
	eprintln!("before {before:?}\nafter {after:?}");
	std::fs::write("after.png", window.snapshot_png().unwrap()).unwrap();
	assert!(after[0].1 > before[0].1 * 1.8, "taller text");
	let _ = WM_GETFONT;
	let _ = std::process::Command::new("reg")
		.args([
			"delete",
			r"HKCU\Software\Microsoft\Accessibility",
			"/v",
			"TextScaleFactor",
			"/f",
		])
		.status();
}
