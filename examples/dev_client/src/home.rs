//! The screen that joins a computer running `leptoskit dev`.

use std::sync::Arc;

use leptoskit::native::Capitalize;
use leptoskit::native::Keyboard;
use leptoskit::native::Paint;
use leptoskit::native::PathData;
use leptoskit::native::Stroke;
use leptoskit::native::VectorPath;
use leptoskit::native::ViewBox;
use leptoskit::prelude::Button;
use leptoskit::prelude::Element;
use leptoskit::prelude::Get;
use leptoskit::prelude::GetUntracked;
use leptoskit::prelude::Heading;
use leptoskit::prelude::RwSignal;
use leptoskit::prelude::ScrollView;
use leptoskit::prelude::Set;
use leptoskit::prelude::Status;
use leptoskit::prelude::Text;
use leptoskit::prelude::TextInput;
use leptoskit::prelude::Vector;
use leptoskit::prelude::View;
use leptoskit_plugin_dev_client::Error;
use leptoskit_plugin_dev_client::guest_url;
use leptoskit_plugin_dev_client::public_host;

/// What the screen does when someone connects or scans.
#[derive(Clone)]
pub struct Session {
	/// `android` or `ios`.
	pub platform: &'static str,
	/// The address in the field. Kept outside the screen so a re-render
	/// does not wipe what the person typed.
	pub address: RwSignal<String>,
	/// The line under the buttons.
	pub status: RwSignal<String>,
	/// Called with the canonical guest URL.
	pub connect: Arc<dyn Fn(String) + Send + Sync>,
	/// Reads one code with the camera.
	pub scan: Arc<dyn Fn() -> Result<String, Error> + Send + Sync>,
}

/// A terminal prompt inside the four corners of a scanner.
fn wordmark() -> Element {
	let mark = PathData::parse(
		"M9 3 H5 Q3 3 3 5 V9 M23 3 H27 Q29 3 29 5 V9 \
		 M3 23 V27 Q3 29 5 29 H9 M29 23 V27 Q29 29 27 29 H23 \
		 M10 11 L15 16 L10 21 M18 21 H23",
	)
	.expect("valid scanner path");
	let stroke = Stroke::new(Paint::CurrentColor, 2.5)
		.expect("positive stroke width")
		.round();
	View()
		.class("flex-row items-center gap-3")
		.child(
			Vector(ViewBox::new(0.0, 0.0, 32.0, 32.0).expect("valid view box"))
				.class("size-9 text-teal-300")
				.path(VectorPath::new(mark).stroke(stroke)),
		)
		.child(Text("LeptosKit").class("text-xl font-semibold tracking-tight text-white"))
}

pub(crate) fn screen(content: Element) -> Element {
	ScrollView().class("h-screen bg-slate-950").child(
		View()
			.class(
				"w-full max-w-lg self-center min-h-screen shrink-0 justify-center gap-7 \
				 px-safe-offset-5 py-safe-offset-6 sm:px-safe-offset-8",
			)
			.child(wordmark())
			.child(content),
	)
}

/// The `LeptosKit` app's join screen.
pub fn home(session: Session) -> Element {
	let address = session.address;
	let status = session.status;
	let platform = session.platform;
	let connect = session.connect;
	let scan = session.scan;
	let typed = address;
	let message = status;
	let connect_scan = Arc::clone(&connect);

	let scan_code = move || {
		#[cfg(all(target_arch = "wasm32", feature = "native"))]
		{
			let _ = scan;
			message.set("Opening the camera…".to_owned());
			let message = message;
			let typed = typed;
			let connect = Arc::clone(&connect_scan);
			leptoskit::guest::spawn(async move {
				let Ok(client) = leptoskit_plugin_dev_client::guest::DevClient::new() else {
					message.set("Paste the address from the terminal.".to_owned());
					return;
				};
				match client.scan().await {
					Ok(text) => {
						typed.set(text.clone());
						scanned(platform, &text, message, &connect);
					}
					Err(error) => message.set(unscanned(error).to_owned()),
				}
			});
		}
		#[cfg(not(all(target_arch = "wasm32", feature = "native")))]
		{
			match scan() {
				Ok(text) => {
					typed.set(text.clone());
					scanned(platform, &text, message, &connect_scan);
				}
				Err(error) => message.set(unscanned(error).to_owned()),
			}
		}
	};
	let introduction = View()
		.class("gap-2")
		.child(
			Heading(1, "Open your app")
				.class("text-3xl sm:text-4xl font-bold tracking-tight text-white"),
		)
		.child(
			Text(
				"Paste the address from leptoskit dev or leptoskit review, or scan its QR code. Only \
				 connect to a computer you trust.",
			)
			.class("text-base leading-6 text-slate-300"),
		);
	let field = View()
		.class("gap-2")
		.child(Text("Development address").class("text-sm font-semibold text-slate-100"))
		.child(
			TextInput()
				.class(
					"w-full min-h-13 rounded-xl border border-slate-500 bg-slate-900 \
					 px-4 py-3 text-base text-white focus-visible:border-teal-300",
				)
				.aria_label("Development address")
				.keyboard(Keyboard::Url)
				.capitalize(Capitalize::None)
				.autocorrect(false)
				.autocomplete("off")
				.value(typed.get_untracked())
				.placeholder("Paste the full address")
				.on_change(move |text| typed.set(text.to_owned())),
		);
	let controls = View()
		.class("gap-3")
		.child(field)
		.child(
			Button("Connect")
				.class(
					"min-h-13 rounded-xl bg-teal-300 px-5 py-3 text-base font-bold text-slate-950 \
					 hover:bg-teal-200 active:bg-teal-400",
				)
				.on_press(move || submit(platform, &typed.get(), message, &connect)),
		)
		.child(
			Button("Scan")
				.class(
					"min-h-13 rounded-xl border border-slate-500 px-5 py-3 text-base font-semibold \
					 text-white hover:bg-slate-900 active:bg-slate-800",
				)
				.aria_description("Scan the QR code in your terminal with the camera")
				.on_press(scan_code),
		)
		.child(Status(move || message.get()).class("min-h-12 text-base leading-6 text-teal-100"));
	screen(View().class("gap-6").child(introduction).child(controls))
}

/// What to do when there is no code.
fn unscanned(error: Error) -> &'static str {
	match error {
		// They went back, so there is nothing to tell them.
		Error::Cancelled => "",
		Error::PermissionDenied => {
			"LeptosKit can't use the camera. Allow it in the Settings app, or paste the address."
		}
		_ => "Paste the address from the terminal.",
	}
}

/// Opens the address of a code. One from the internet waits for the person,
/// who can't read a code before they scan it.
fn scanned(
	platform: &'static str,
	text: &str,
	message: RwSignal<String>,
	connect: &Arc<dyn Fn(String) + Send + Sync>,
) {
	let guest = guest_url(text, platform);

	if let Some(host) = guest.as_deref().ok().and_then(public_host) {
		message.set(format!(
			"This app comes from {host}, over the internet. Press Connect if you trust whoever \
			 sent it."
		));
	} else {
		submit(platform, text, message, connect);
	}
}

fn submit(
	platform: &'static str,
	text: &str,
	message: RwSignal<String>,
	connect: &Arc<dyn Fn(String) + Send + Sync>,
) {
	match guest_url(text, platform) {
		Ok(url) => {
			message.set("Waiting for the app…".to_owned());
			connect(url);
		}
		Err(error) => message.set(error.to_string()),
	}
}
