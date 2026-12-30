//! The native app on a phone, before and after.
//!
//! A phone runs a native app's interface as a guest, which the LeptosKit app
//! (`examples/dev_client`) follows at one address and replaces while it runs.
//! `leptoskit dev` serves such an address for one version. A review serves
//! three: one for each version, and one whose guest is the version the room
//! shows. Switching on the computer, or the agent switching with `review
//! show`, then switches the app in your hand.
//!
//! The protocol is [`leptoskit_codepush::dev`]'s, and the guests stay where
//! they are built: a request is answered by the version it is about.
//!
//! With each guest, the app hears where to report what it shows: to that
//! version's sessions. So the review follows the phone as it does a browser,
//! and outlines and picks elements there.

use std::net::Ipv4Addr;
use std::str::FromStr as _;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::Path;
use axum::extract::Request;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::http::HeaderValue;
use axum::http::StatusCode;
use axum::http::header;
use axum::response::IntoResponse;
use axum::response::Redirect;
use axum::response::Response;
use axum::routing::any;
use axum::routing::get;
use leptoskit_codepush::dev::APP_LINK;
use leptoskit_codepush::dev::HUB_HEADER;
use leptoskit_codepush::dev::WAIT;
use leptoskit_codepush::dev::guest_path;
use leptoskit_codepush::dev::token_matches;
use leptoskit_config::Platform;
use leptoskit_review::Side;
use tower::ServiceExt as _;

use super::server::Shared;
use super::server::refuse;
use crate::devtools::sessions::Agents;
use crate::services::proxy::Upstream;
use crate::services::proxy::pass;
use crate::services::proxy::upstream;

/// Where a version serves its guests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Guests {
	/// The port on this machine.
	pub(super) port: u16,
	/// The token its addresses carry.
	pub(super) token: String,
}

/// Whether the LeptosKit app runs an app's guest on a platform.
pub(super) fn runs(platform: Platform) -> bool {
	matches!(platform, Platform::Ios | Platform::Android)
}

/// The path of the address the LeptosKit app is given. It adds the platform.
pub(super) fn address(token: &str) -> String {
	format!("/_leptoskit/dev/{token}")
}

/// A link that opens an address in the LeptosKit app.
pub(super) fn link(address: &str) -> String {
	let address: String = url::form_urlencoded::byte_serialize(address.as_bytes()).collect();
	format!("{APP_LINK}{address}")
}

/// Where a phone that runs a version reports what it shows.
fn hub(token: &str, side: Side) -> String {
	format!("{}/hub/{side}", address(token))
}

struct Phones {
	shared: Arc<Shared>,
	/// The version these addresses are about, or the one the room shows.
	side: Option<Side>,
	client: Upstream,
}

/// The addresses phones follow: `side`'s guests, or without one those of the
/// version the room shows.
pub(super) fn router(shared: Arc<Shared>, side: Option<Side>) -> Router {
	Router::new()
		.route("/_leptoskit/dev/{token}", get(open))
		.route("/_leptoskit/dev/{token}/{platform}/guest", get(guest))
		.route("/_leptoskit/dev/{token}/hub/{side}/{*path}", any(report))
		.with_state(Arc::new(Phones {
			shared,
			side,
			client: upstream(),
		}))
}

/// The same code opens the review in a browser, for a phone's camera.
async fn open(
	State(phones): State<Arc<Phones>>,
	Path(token): Path<String>,
	headers: HeaderMap,
) -> Response {
	if !token_matches(&token, &phones.shared.token) {
		return refuse();
	}

	match phones.side {
		Some(_) => (
			[(header::SET_COOKIE, phones.shared.let_in(&headers))],
			Redirect::to("/"),
		)
			.into_response(),
		None => Redirect::to(&format!("/r/{token}")).into_response(),
	}
}

/// Answers with the guest of the version to show, once it isn't the one the
/// phone runs.
async fn guest(
	State(phones): State<Arc<Phones>>,
	Path((token, platform)): Path<(String, String)>,
	request: Request,
) -> Response {
	let is_phone = Platform::from_str(&platform).is_ok_and(runs);

	if !is_phone || !token_matches(&token, &phones.shared.token) {
		return StatusCode::NOT_FOUND.into_response();
	}

	let query = request.uri().query().unwrap_or_default().to_owned();
	let mut shown = phones.shared.shown();
	let deadline = tokio::time::Instant::now() + WAIT;

	loop {
		let side = phones.side.unwrap_or(*shown.borrow_and_update());
		let answer = async {
			let guests = phones.shared.served(side).guests().await;
			let path = guest_path(&guests.token, &platform);
			let request = Request::get(format!("{path}?{query}"))
				.body(Body::empty())
				.expect("a guest's address is one");
			pass(
				&phones.client,
				(Ipv4Addr::LOCALHOST, guests.port).into(),
				request,
			)
			.await
		};

		tokio::select! {
			answer = answer => return match answer {
				Ok(mut response) => {
					if response.status() == StatusCode::OK
						&& let Ok(hub) = HeaderValue::from_str(&hub(&token, side))
					{
						response.headers_mut().insert(HUB_HEADER, hub);
					}

					response
				}
				// Its server is starting again.
				Err(_) => StatusCode::NO_CONTENT.into_response(),
			},
			// The room shows the other version now.
			Ok(()) = shown.changed(), if phones.side.is_none() => {}
			() = tokio::time::sleep_until(deadline) => {
				return StatusCode::NO_CONTENT.into_response();
			}
		}
	}
}

/// Takes in what a phone reports about the version it runs.
async fn report(
	State(phones): State<Arc<Phones>>,
	Path((token, side, path)): Path<(String, String, String)>,
	request: Request,
) -> Response {
	let side = Side::ALL.into_iter().find(|known| known.name() == side);
	let Some(side) = side.filter(|_| token_matches(&token, &phones.shared.token)) else {
		return StatusCode::NOT_FOUND.into_response();
	};
	let query = request
		.uri()
		.query()
		.map_or_else(String::new, |query| format!("?{query}"));
	let (parts, body) = request.into_parts();
	// The sessions' routes know only their own part of the address.
	let passed_on = Request::builder()
		.method(parts.method)
		.uri(format!("/{path}{query}"))
		.body(body);
	let Ok(mut passed_on) = passed_on else {
		return StatusCode::BAD_REQUEST.into_response();
	};
	*passed_on.headers_mut() = parts.headers;
	let Ok(response) = phones
		.shared
		.served(side)
		.sessions
		.agent_routes(Agents::Host)
		.oneshot(passed_on)
		.await;
	response
}

#[cfg(test)]
mod tests {
	use std::time::Duration;

	use leptoskit_devtools_protocol::Command;
	use leptoskit_devtools_protocol::MatchKey;
	use leptoskit_devtools_protocol::Panel;
	use leptoskit_review::Action;
	use leptoskit_review::BuildState;
	use leptoskit_review::By;
	use leptoskit_review::Live;
	use leptoskit_review::Verdict;

	use super::super::tests::TOKEN;
	use super::super::tests::heard_review;
	use super::super::tests::review;
	use super::*;

	/// Serves one version's guests, as its `leptoskit dev` does.
	async fn version(shared: &Shared, side: Side, wasm: &str) -> crate::dev::guests::Guests {
		let guests = crate::dev::guests::Guests::new(["ios".to_owned()]);
		guests.publish("ios", wasm.into());
		let token = format!("{side}-token");
		let router = guests.router(&token);
		let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
		let port = listener.local_addr().unwrap().port();
		tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
		shared.served(side).has_guests(Guests { port, token });
		guests
	}

	/// What a phone that runs `running` gets, and what it runs then.
	async fn next(router: &Router, running: Option<&str>) -> (String, String) {
		let after = running.map_or_else(String::new, |hash| format!("?after={hash}"));
		let path = guest_path(TOKEN, "ios");
		let request = Request::get(format!("{path}{after}"))
			.body(Body::empty())
			.unwrap();
		let response =
			tokio::time::timeout(Duration::from_secs(10), router.clone().oneshot(request))
				.await
				.unwrap()
				.unwrap();
		assert_eq!(response.status(), StatusCode::OK);
		let hash = response.headers()[header::ETAG].to_str().unwrap();
		let hash = hash.trim_matches('"').to_owned();
		let wasm = axum::body::to_bytes(response.into_body(), usize::MAX)
			.await
			.unwrap();
		(String::from_utf8(wasm.to_vec()).unwrap(), hash)
	}

	#[test]
	fn a_link_to_the_app_carries_the_whole_address() {
		assert_eq!(
			link("http://[::1]:7350/_leptoskit/dev/a"),
			"leptoskit://open?url=http%3A%2F%2F%5B%3A%3A1%5D%3A7350%2F_leptoskit%2Fdev%2Fa"
		);
	}

	#[tokio::test]
	async fn a_phone_switches_with_the_room() {
		let (shared, _dir) = review();
		let room = router(Arc::clone(&shared), None);
		let only_before = router(Arc::clone(&shared), Some(Side::Before));

		// A phone that comes first waits for the build.
		let first = tokio::spawn({
			let room = room.clone();
			async move { next(&room, None).await }
		});
		tokio::task::yield_now().await;
		let after = version(&shared, Side::After, "new").await;
		version(&shared, Side::Before, "old").await;
		let (wasm, running) = first.await.unwrap();
		assert_eq!(wasm, "new");

		// Somebody switches the version while the phone waits for a build.
		let waiting = tokio::spawn({
			let room = room.clone();
			let running = running.clone();
			async move { next(&room, Some(&running)).await }
		});
		tokio::time::sleep(Duration::from_millis(50)).await;
		assert!(!waiting.is_finished());
		shared
			.act(By::Agent, Action::Show { side: Side::Before })
			.unwrap();
		let (wasm, running) = waiting.await.unwrap();
		assert_eq!(wasm, "old");

		// The agent's fix reaches a phone that shows the version after.
		let waiting = tokio::spawn({
			let room = room.clone();
			async move { next(&room, Some(&running)).await }
		});
		after.publish("ios", b"fixed".to_vec());
		tokio::time::sleep(Duration::from_millis(50)).await;
		assert!(!waiting.is_finished(), "it shows the other version");
		shared
			.act(By::Reviewer, Action::Show { side: Side::After })
			.unwrap();
		assert_eq!(waiting.await.unwrap().0, "fixed");

		// One version's own address stays with it.
		assert_eq!(next(&only_before, None).await.0, "old");
	}

	/// What an app that was built before there was a panel understands.
	const OLDER: &[&str] = &["tree", "navigation", "picking"];

	/// A phone that runs one version and reports what it shows.
	struct Reporting {
		router: Router,
		session: String,
		heard: usize,
	}

	impl Reporting {
		async fn open(router: &Router, side: Side, capabilities: &[&str]) -> Self {
			let hub = hub(TOKEN, side);
			let hello = serde_json::json!({
				"protocol": leptoskit_devtools_protocol::PROTOCOL_VERSION,
				"app": "app",
				"platform": "ios",
				"capabilities": capabilities,
			});
			let answer = post(router, &format!("{hub}/agent/sessions"), &hello).await;
			let id: String = serde_json::from_str(&answer).unwrap();
			Self {
				router: router.clone(),
				session: format!("{hub}/agent/sessions/{id}"),
				heard: 0,
			}
		}

		async fn shows(&self, route: &str, text: &str) {
			let snapshot = serde_json::json!([{
				"type": "snapshot",
				"snapshot": {
					"route": route,
					"tree": { "root": 1, "nodes": [
						{ "id": 1, "key": "title", "kind": "Text", "text": text },
					] },
				},
			}]);
			post(&self.router, &format!("{}/events", self.session), &snapshot).await;
		}

		/// The next command the review sends.
		async fn command(&mut self) -> Command {
			let uri = format!("{}/commands?after={}", self.session, self.heard);
			let request = Request::get(uri).body(Body::empty()).unwrap();
			let commands: Vec<Command> =
				serde_json::from_str(&answer(&self.router, request).await).unwrap();
			self.heard += 1;
			commands[0].clone()
		}

		/// What the panel says next.
		async fn panel(&mut self) -> Panel {
			loop {
				if let Command::Panel { panel } = self.command().await {
					return panel.unwrap();
				}
			}
		}

		async fn says(&self, event: serde_json::Value) {
			let events = serde_json::Value::Array(vec![event]);
			post(&self.router, &format!("{}/events", self.session), &events).await;
		}

		/// Presses a button of the panel, and returns what it says then.
		async fn press(&mut self, button: &str, text: &str) -> Panel {
			self.says(serde_json::json!({ "type": "pressed", "button": button, "text": text }))
				.await;
			self.panel().await
		}

		async fn end(self) {
			let end = format!("{}/end", self.session);
			post(&self.router, &end, &serde_json::json!({})).await;
		}
	}

	async fn post(router: &Router, uri: &str, body: &serde_json::Value) -> String {
		let request = Request::post(uri)
			.header(header::CONTENT_TYPE, "application/json")
			.body(Body::from(body.to_string()))
			.unwrap();
		answer(router, request).await
	}

	async fn answer(router: &Router, request: Request) -> String {
		let response =
			tokio::time::timeout(Duration::from_secs(10), router.clone().oneshot(request))
				.await
				.expect("an answer in time")
				.unwrap();
		assert!(response.status().is_success(), "{}", response.status());
		let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
			.await
			.unwrap();
		String::from_utf8(bytes.to_vec()).unwrap()
	}

	/// What is going on, once `found` finds something in it.
	async fn once<T>(shared: &Shared, found: impl Fn(&Live) -> Option<T>) -> T {
		tokio::time::timeout(Duration::from_secs(10), async {
			loop {
				if let Some(value) = found(&shared.live()) {
					return value;
				}

				tokio::time::sleep(Duration::from_millis(10)).await;
			}
		})
		.await
		.unwrap()
	}

	#[tokio::test]
	async fn the_review_follows_a_phone_from_one_version_to_the_other() {
		let (shared, asks, _dir) = heard_review();
		tokio::spawn(super::super::follow::follow(Arc::clone(&shared), asks));
		let router = router(Arc::clone(&shared), None);

		// It opens where the tour is.
		let mut phone = Reporting::open(&router, Side::After, OLDER).await;
		assert_eq!(
			phone.command().await,
			Command::Navigate {
				href: "/reading".into()
			}
		);
		phone.shows("/reading", "New title").await;
		let device = once(&shared, |live| {
			live.devices
				.iter()
				.find(|device| device.route.is_some())
				.cloned()
		})
		.await;
		assert_eq!(device.side, Side::After);
		assert_eq!(device.platform, leptoskit_devtools_protocol::Platform::Ios);

		// The person goes somewhere, and switches there. The other version
		// opens on that screen, and what it showed a moment ago is compared.
		tokio::time::sleep(Duration::from_millis(1600)).await;
		phone.shows("/settings", "New settings").await;
		once(&shared, |live| {
			(live.devices[0].route.as_deref() == Some("/settings")).then_some(())
		})
		.await;
		phone.end().await;
		let mut phone = Reporting::open(&router, Side::Before, OLDER).await;
		assert_eq!(
			phone.command().await,
			Command::Navigate {
				href: "/settings".into()
			}
		);
		phone.shows("/settings", "Old settings").await;
		let screen = once(&shared, |live| live.screen.clone()).await;
		assert_eq!(screen.route.as_deref(), Some("/settings"));
		assert_eq!(
			screen.differences[0].details,
			["text: “Old settings” → “New settings”"]
		);
		assert_eq!(
			phone.command().await,
			Command::Highlight {
				key: MatchKey::new("title")
			}
		);

		// Another build of the other version may look different.
		shared
			.act(
				By::System,
				Action::Build {
					side: Side::After,
					state: BuildState::Ready,
				},
			)
			.unwrap();
		phone.shows("/settings", "Old settings").await;
		once(&shared, |live| live.screen.is_none().then_some(())).await;
	}

	#[tokio::test]
	async fn the_phone_alone_is_enough_for_a_review() {
		let (shared, asks, _dir) = heard_review();
		tokio::spawn(super::super::follow::follow(Arc::clone(&shared), asks));
		let router = router(Arc::clone(&shared), None);
		let mut phone = Reporting::open(&router, Side::After, &["tree", "picking", "panel"]).await;
		let first = phone.panel().await;
		assert_eq!(first.title, "The list");
		assert!(first.caption.starts_with("Step 1 of "), "{first:?}");
		phone.shows("/reading", "New title").await;

		let before = phone.press("before", "").await;
		assert!(before.choices[0].strong, "{before:?}");
		assert_eq!(shared.room().side(), Side::Before);

		let pointing = phone.press("comment", "").await;
		assert_eq!(pointing.title, "Tap what it's about");
		phone
			.says(serde_json::json!({ "type": "picked", "node": 1, "key": "title" }))
			.await;
		let writing = phone.panel().await;
		assert!(writing.title.contains("New title"), "{writing:?}");
		let again = phone.press("send", "").await;
		assert_eq!(again.text, "Say what should be different first.");
		assert!(again.field.is_some(), "what they wrote is still there");
		let sent = phone.press("send", "Larger").await;
		assert!(sent.text.starts_with("The agent has your comment."));
		let note = shared.room().notes()[0].clone();
		assert_eq!(note.text, "Larger");
		assert_eq!(note.pin.unwrap().key, MatchKey::new("title"));

		phone.press("finish", "").await;
		let ended = phone.press("approve", "").await;
		assert!(ended.text.starts_with("You approved this."), "{ended:?}");
		let decision = shared.room().decision().cloned();
		assert_eq!(decision.unwrap().verdict, Verdict::Good);
	}

	#[tokio::test]
	async fn a_phone_needs_the_link_and_a_camera_opens_the_review() {
		let (shared, _dir) = review();
		let room = router(Arc::clone(&shared), None);
		let after = router(shared, Some(Side::After));
		let get = async |router: &Router, path: &str| {
			let request = Request::get(path).body(Body::empty()).unwrap();
			router.clone().oneshot(request).await.unwrap()
		};

		for path in [
			guest_path("wrong", "ios"),
			guest_path(TOKEN, "macos"),
			guest_path(TOKEN, "%20"),
			format!("{}/agent/sessions/one/commands", hub("wrong", Side::After)),
			format!("{}/hub/neither/agent/sessions/one/commands", address(TOKEN)),
		] {
			assert_eq!(get(&room, &path).await.status(), StatusCode::NOT_FOUND);
		}

		assert_eq!(
			get(&room, &address("wrong")).await.status(),
			StatusCode::FORBIDDEN
		);
		let opened = get(&room, &address(TOKEN)).await;
		assert_eq!(
			opened.headers()[header::LOCATION],
			format!("/r/{TOKEN}").as_str()
		);
		let opened = get(&after, &address(TOKEN)).await;
		assert_eq!(opened.headers()[header::LOCATION], "/");
		assert!(opened.headers().contains_key(header::SET_COOKIE));
	}
}
