//! <!-- {=appSummary|trim|linePrefix:"//! ":true} -->
//!
//! Legacy operator-enrolled deployment console and public website crate. One
//! `LeptosKit` component tree manages hosted `lk console` installations from
//! web and native clients. New `LeptosKit` Cloud deployments use
//! `leptoskit_cloud` and `leptoskit_cloud_app`.
//!
//! <!-- {/appSummary} -->
pub mod client;
pub mod landing;
pub mod motion;
pub mod playground;
pub mod screen;
#[cfg(feature = "server")]
pub mod site;
use leptoskit_deploy_console::hosted_protocol::AccountView;
use leptoskit_reactive::prelude::*;

pub const SERVER: &str = match option_env!("LEPTOSKIT_APP_ORIGIN") {
	Some(origin) => origin,
	None => "http://127.0.0.1:4701",
};

#[derive(Clone, Copy)]
pub struct Shell {
	pub key: RwSignal<String>,
	pub account: RwSignal<Option<AccountView>>,
	pub overview: RwSignal<serde_json::Value>,
	pub notice: RwSignal<String>,
	pub output: RwSignal<String>,
	pub measurement: RwSignal<serde_json::Value>,
	pub measured_project: RwSignal<String>,
	pub project: RwSignal<String>,
	pub version: RwSignal<String>,
	pub busy: RwSignal<bool>,
	pub setup: RwSignal<bool>,
	pub maintenance: RwSignal<bool>,
}
impl Default for Shell {
	fn default() -> Self {
		Self::new()
	}
}
impl Shell {
	pub fn new() -> Self {
		Self {
			key: RwSignal::new(String::new()),
			account: RwSignal::new(None),
			overview: RwSignal::new(serde_json::Value::Null),
			notice: RwSignal::new(String::new()),
			output: RwSignal::new(String::new()),
			measurement: RwSignal::new(serde_json::Value::Null),
			measured_project: RwSignal::new(String::new()),
			project: RwSignal::new(String::new()),
			version: RwSignal::new(String::new()),
			busy: RwSignal::new(false),
			setup: RwSignal::new(false),
			maintenance: RwSignal::new(false),
		}
	}

	pub fn request(self, path: String, body: Option<serde_json::Value>) {
		if self.busy.get_untracked() {
			return;
		}

		self.busy.set(true);
		self.output.set(String::new());
		self.notice.set("Working…".into());
		leptoskit_reactive::Executor::spawn_local(async move {
			let result = client::request(&self.key.get_untracked(), &path, body).await;
			match result {
				Ok(value) => {
					self.output.set(
						["code", "key", "url"]
							.into_iter()
							.find_map(|field| value[field].as_str())
							.unwrap_or_default()
							.to_owned(),
					);
					self.notice.set(if let Some(code) = value["code"].as_str() {
						format!("One-use pairing code (10 minutes): {code}")
					} else if let Some(key) = value["key"].as_str() {
						format!("Copy this key to your secret store now: {key}")
					} else if let Some(url) = value["url"].as_str() {
						format!("Open this secure billing link: {url}")
					} else if let Some(id) = value["id"].as_str() {
						format!("Operation {id} queued. Refresh to follow its status.")
					} else {
						"Saved.".into()
					});
					if path.ends_with("/analytics") {
						self.measurement.set(value.clone());
						self.measured_project.set(
							path.strip_prefix("/api/v1/projects/")
								.and_then(|s| s.strip_suffix("/analytics"))
								.unwrap_or_default()
								.to_owned(),
						);
					}
					if path == "/api/v1/account" {
						self.account.set(serde_json::from_value(value).ok());
					} else if path == "/api/v1/overview" {
						self.overview.set(value);
					}
					if self.account.get_untracked().is_some() {
						if let Ok(value) =
							client::request(&self.key.get_untracked(), "/api/v1/account", None)
								.await
						{
							self.account.set(serde_json::from_value(value).ok());
						}
						if let Ok(value) =
							client::request(&self.key.get_untracked(), "/api/v1/overview", None)
								.await
						{
							self.overview.set(value);
						}
					}

					#[cfg(all(target_arch = "wasm32", feature = "native"))]
					{
						let _ = client::save_key(&self.key.get_untracked()).await;
					}
				}
				Err(message) => self.notice.set(message),
			}

			self.busy.set(false);
		});
	}

	pub fn operation(self, project: &str, action: &serde_json::Value) {
		let revision = self.overview.get_untracked()["projects"]
			.as_array()
			.and_then(|projects| projects.iter().find(|p| p["id"] == project))
			.and_then(|p| p["revision"].as_u64());
		let Some(revision) = revision else {
			self.notice
				.set("Refresh application status before deploying.".into());

			return;
		};
		// The account revision prevents replay after another mutation; the
		// nonce identifies this intent.
		let nonce = std::sync::atomic::AtomicU64::fetch_add(
			&NONCE,
			1,
			std::sync::atomic::Ordering::Relaxed,
		);
		self.request(format!("/api/v1/projects/{project}/operations"),Some(serde_json::json!({"expected_revision":revision,"idempotency_key":format!("app-{revision}-{nonce}"),"action":action})));
	}

	pub fn logout(self) {
		self.key.set(String::new());
		self.output.set(String::new());
		self.notice.set(String::new());
		self.account.set(None);
		self.overview.set(serde_json::Value::Null);
		self.measurement.set(serde_json::Value::Null);
		self.measured_project.set(String::new());
		#[cfg(all(target_arch = "wasm32", feature = "native"))]
		leptoskit_reactive::Executor::spawn_local(async {
			let _ = client::save_key("").await;
		});
	}
}
static NONCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[cfg(all(target_arch = "wasm32", feature = "web"))]
fn mount_demo(target: web_sys::Element) {
	let owner = Owner::new_root(None);
	let count = owner.with(|| {
		motion::provide_runtime();
		RwSignal::new(0)
	});
	leptoskit::web::mount_element_to(target, move || owner.with(|| landing::demo(count))).forget();
}

/// Mounts the landing page's live example where the page has one, and the
/// management console everywhere else.
#[cfg(all(target_arch = "wasm32", feature = "web"))]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() {
	leptoskit_reactive::Executor::init_wasm_bindgen();
	let document = web_sys::window().and_then(|window| window.document());
	let target = document
		.as_ref()
		.and_then(|document| document.get_element_by_id("live-demo"));

	if let Some(target) = target {
		target.set_text_content(None);
		mount_demo(target);
	} else {
		leptoskit_reactive::Executor::spawn_local(async move {
			if mount_console().await.is_err()
				&& let Some(body) = document.and_then(|document| document.body())
			{
				body.set_text_content(Some(
					"LeptosKit could not load. Refresh or contact your service operator.",
				));
			}
		});
	}
}

/// The management console loads as a chunk of its own, the first time a page
/// without the live example starts the client. The public landing page
/// downloads only the example and the renderer they share, never the
/// console's screens, HTTP client and account protocol.
#[cfg(all(target_arch = "wasm32", feature = "web"))]
#[leptoskit::lazy]
#[allow(
	clippy::unnecessary_wraps,
	reason = "`#[leptoskit::lazy]` returns the chunk's load failure through this `Result`"
)]
fn mount_console() -> Result<(), leptoskit::split::SplitLoaderError> {
	let owner = Owner::new_root(None);
	let shell = owner.with(|| {
		motion::provide_runtime();
		Shell::new()
	});
	leptoskit::web::mount_element_to_body(move || owner.with(|| screen::screen(shell))).forget();
	Ok(())
}
#[cfg(all(target_arch = "wasm32", feature = "native"))]
mod guest;
