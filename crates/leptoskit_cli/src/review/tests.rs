//! The review's servers, asked the way a browser, an app, and an agent ask.

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::http::header;
use axum::response::Response;
use leptoskit_review::Action;
use leptoskit_review::Ask;
use leptoskit_review::BuildState;
use leptoskit_review::By;
use leptoskit_review::Entry;
use leptoskit_review::Frames;
use leptoskit_review::Links;
use leptoskit_review::Opening;
use leptoskit_review::Room;
use leptoskit_review::Side;
use leptoskit_review::Verdict;
use tokio::sync::mpsc::UnboundedReceiver;
use tower::ServiceExt;

use super::address::Addresses;
use super::address::Public;
use super::server;
use super::server::Shared;
use super::side;
use super::tour;
use crate::cloud::Door;

pub(super) const TOKEN: &str = "linktoken";
const KEY: &str = "agentkey";
const HOST: &str = "192.168.1.20:7350";

const TOUR: &str = r#"
title = "Pin an article"

[[stops]]
title = "The list"
route = "/reading"
media = [{ file = "list.png" }, { file = "link.png" }, { file = "notes.txt" }]
"#;

/// A review with a tour, and the directory its files are in.
pub(super) fn review() -> (Arc<Shared>, tempfile::TempDir) {
	let (shared, _asks, dir) = heard_review();
	(shared, dir)
}

/// [`review`], with what the task that follows the apps listens to.
pub(super) fn heard_review() -> (Arc<Shared>, UnboundedReceiver<Ask>, tempfile::TempDir) {
	let dir = tempfile::tempdir().unwrap();
	let tour_dir = dir.path().join("tour");
	std::fs::create_dir(&tour_dir).unwrap();
	std::fs::write(tour_dir.join("list.png"), b"picture").unwrap();
	std::fs::write(tour_dir.join("notes.txt"), b"not a picture").unwrap();
	std::fs::write(dir.path().join("secret.png"), b"secret").unwrap();
	#[cfg(unix)]
	std::os::unix::fs::symlink(dir.path().join("secret.png"), tour_dir.join("link.png")).unwrap();
	let guide = format!("http://{HOST}/r/{TOKEN}");
	let (shared, asks) = Shared::new(server::Start {
		token: TOKEN.into(),
		agent_key: KEY.into(),
		addresses: Addresses {
			page: ([0, 0, 0, 0], 7350).into(),
			before: ([0, 0, 0, 0], 7351).into(),
			after: ([0, 0, 0, 0], 7352).into(),
			public: Some(Public {
				page: "https://r-a.example.com".into(),
				before: "https://r-a-before.example.com".into(),
				after: "https://r-a-after.example.com".into(),
				door: Some(Door::new(
					"https://cloud.example.com".into(),
					Some(("acme".into(), "reader".into())),
				)),
			}),
		},
		links: Links {
			before: format!("{guide}/before"),
			after: format!("{guide}/after"),
			guide,
			phone: None,
			app: None,
			shared: true,
			frames: Frames::default(),
		},
		room: Room::default(),
		log: dir.path().join("room.jsonl"),
		media: tour_dir,
		interface: crate::devtools::ui::Sources::from_env(),
	});
	shared
		.act(
			By::System,
			Action::Plan {
				review: Box::new(tour::parse(TOUR).unwrap()),
			},
		)
		.unwrap();
	(shared, asks, dir)
}

/// Who a request comes from.
#[derive(Clone, Copy)]
enum As {
	Nobody,
	/// A browser that opened the link.
	Reviewer,
	Agent,
}

fn request(who: As, method: &str, uri: &str, body: Option<&Ask>) -> Request {
	let request = Request::builder()
		.method(method)
		.uri(uri)
		.header(header::HOST, HOST);
	let request = match who {
		As::Nobody => request,
		As::Reviewer => request.header(
			header::COOKIE,
			format!("theme=dark; leptoskit_review_7350={TOKEN}"),
		),
		As::Agent => request.header(header::AUTHORIZATION, format!("Bearer {KEY}")),
	};

	match body {
		Some(body) => request
			.header(header::CONTENT_TYPE, "application/json")
			.body(Body::from(serde_json::to_vec(body).unwrap())),
		None => request.body(Body::empty()),
	}
	.unwrap()
}

async fn send(router: &Router, request: Request) -> Response {
	router.clone().oneshot(request).await.unwrap()
}

async fn text(response: Response) -> String {
	let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
		.await
		.unwrap();
	String::from_utf8(bytes.to_vec()).unwrap()
}

fn act(action: Action) -> Ask {
	Ask::Act { action }
}

#[tokio::test]
async fn only_the_link_lets_a_browser_in() {
	let (shared, _dir) = review();
	let guide = server::router(Arc::clone(&shared));

	for uri in [
		"/api/review",
		"/api/review/stream",
		"/api/review/wait",
		"/api/review/status",
		"/api/review/media/the-list/0",
		"/api/review/qr/guide",
		"/r/wrong",
		"/r/wrong/after",
	] {
		let refused = send(&guide, request(As::Nobody, "GET", uri, None)).await;
		assert_eq!(refused.status(), StatusCode::FORBIDDEN, "{uri}");
	}

	let joined = send(
		&guide,
		request(As::Nobody, "GET", &format!("/r/{TOKEN}"), None),
	)
	.await;
	assert_eq!(joined.headers()[header::LOCATION], "/review");
	let cookie = joined.headers()[header::SET_COOKIE].to_str().unwrap();
	assert!(cookie.starts_with(&format!("leptoskit_review_7350={TOKEN};")));
	assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Lax"));

	let opened = send(&guide, request(As::Reviewer, "GET", "/api/review", None)).await;
	let opening: Opening = serde_json::from_str(&text(opened).await).unwrap();
	assert_eq!(opening.room.review().unwrap().title, "Pin an article");
}

/// A browser that opens an address by hand, or from a link.
fn visit(who: As, host: &'static str, uri: &str) -> Request {
	let mut request = request(who, "GET", uri, None);
	let headers = request.headers_mut();
	headers.insert(header::HOST, header::HeaderValue::from_static(host));
	headers.insert(
		header::ACCEPT,
		header::HeaderValue::from_static("text/html,application/xhtml+xml,*/*;q=0.8"),
	);
	request
}

#[tokio::test]
async fn the_public_address_sends_strangers_to_sign_in() {
	const PAGE: &str = "r-a.example.com";
	const DOOR: &str = "https://cloud.example.com/review?at=r-a&organization=acme&project=reader";
	let (shared, _dir) = review();
	let guide = server::router(Arc::clone(&shared));
	let before = side::router(shared, Side::Before);

	for (router, host, uri, version) in [
		(&guide, PAGE, "/", None),
		(&guide, PAGE, "/review", None),
		(&guide, PAGE, "/before", Some("before")),
		(&guide, PAGE, "/after", Some("after")),
		(
			&before,
			"r-a-before.example.com",
			"/reading",
			Some("before"),
		),
	] {
		let sent = send(router, visit(As::Nobody, host, uri)).await;
		let door = version.map_or_else(
			|| DOOR.to_owned(),
			|version| format!("{DOOR}&version={version}"),
		);
		assert_eq!(sent.status(), StatusCode::SEE_OTHER, "{host}{uri}");
		assert_eq!(sent.headers()[header::LOCATION], door, "{host}{uri}");
	}

	// Only pages go there, and only from the address that is shared.
	for (router, host, uri) in [
		(&guide, PAGE, "/api/review"),
		(&guide, PAGE, "/r/wrong"),
		(&guide, HOST, "/"),
		(&guide, HOST, "/before"),
	] {
		let refused = send(router, visit(As::Nobody, host, uri)).await;
		assert_eq!(refused.status(), StatusCode::FORBIDDEN, "{host}{uri}");
	}

	let mut asset = visit(As::Nobody, "r-a-before.example.com", "/app.js");
	asset.headers_mut().remove(header::ACCEPT);
	assert_eq!(send(&before, asset).await.status(), StatusCode::FORBIDDEN);

	// What isn't an entry is refused before the cloud hears of it.
	for (host, entry) in [(PAGE, "made-up"), (HOST, "a.b.c")] {
		let uri = format!("/r/enter/{entry}");
		let refused = send(&guide, visit(As::Nobody, host, &uri)).await;
		assert_eq!(refused.status(), StatusCode::FORBIDDEN, "{host}{uri}");
	}

	// Whoever is in goes on to the version, on its own address.
	let opened = send(&guide, visit(As::Reviewer, PAGE, "/after")).await;
	assert_eq!(
		opened.headers()[header::LOCATION],
		format!("https://r-a-after.example.com/_leptoskit/review/open/{TOKEN}/")
	);

	// The code has the address in it, and not the token.
	let code = send(&guide, visit(As::Nobody, PAGE, "/code.svg")).await;
	assert_eq!(code.headers()[header::CONTENT_TYPE], "image/svg+xml");
	assert_eq!(
		Some(text(code).await),
		super::page::code("https://r-a.example.com")
	);
}

#[tokio::test]
async fn a_link_to_one_version_opens_it_by_itself() {
	let (shared, _dir) = review();
	let guide = server::router(shared);
	let uri = format!("/r/{TOKEN}/before");
	let joined = send(&guide, request(As::Nobody, "GET", &uri, None)).await;
	// The host is the one the phone reached the review at.
	assert_eq!(
		joined.headers()[header::LOCATION],
		format!("http://192.168.1.20:7351/_leptoskit/review/open/{TOKEN}/")
	);
}

#[tokio::test]
async fn a_version_lets_a_browser_in_and_opens_the_screen() {
	let (shared, _dir) = review();
	let before = side::router(shared, Side::Before);
	let open = async |host: &str, token: &str, screen: &str| {
		let uri = format!("/_leptoskit/review/open/{token}{screen}");
		let mut request = request(As::Nobody, "GET", &uri, None);
		request
			.headers_mut()
			.insert(header::HOST, host.parse().unwrap());
		send(&before, request).await
	};

	let here = open("192.168.1.20:7351", TOKEN, "/settings?tab=1").await;
	assert_eq!(here.headers()[header::LOCATION], "/settings?tab=1");
	let cookie = here.headers()[header::SET_COOKIE].to_str().unwrap();
	assert!(cookie.contains("SameSite=Lax") && !cookie.contains("Secure"));

	// On its own public host, in a frame of the page's.
	let shared = open("r-a-before.example.com", TOKEN, "/").await;
	assert_eq!(shared.headers()[header::LOCATION], "/");
	let cookie = shared.headers()[header::SET_COOKIE].to_str().unwrap();
	assert!(
		cookie.contains("SameSite=None; Secure; Partitioned"),
		"{cookie}"
	);

	for elsewhere in ["//elsewhere.example", "/%5Celsewhere.example/", "///a//b"] {
		let opened = open("192.168.1.20:7351", TOKEN, elsewhere).await;
		let to = opened.headers()[header::LOCATION].to_str().unwrap();
		assert!(to.starts_with('/') && !to.starts_with("//"), "{to}");
	}

	let refused = open("192.168.1.20:7351", "wrong", "/").await;
	assert_eq!(refused.status(), StatusCode::FORBIDDEN);
	assert!(!refused.headers().contains_key(header::SET_COOKIE));
}

#[tokio::test]
async fn an_agent_can_t_approve_its_own_change() {
	let (shared, _dir) = review();
	let guide = server::router(Arc::clone(&shared));
	let approve = act(Action::Decide {
		verdict: Verdict::Good,
		text: String::new(),
	});

	let refused = send(
		&guide,
		request(As::Agent, "POST", "/api/review/ask", Some(&approve)),
	)
	.await;
	assert_eq!(refused.status(), StatusCode::FORBIDDEN);

	let approved = send(
		&guide,
		request(As::Reviewer, "POST", "/api/review/ask", Some(&approve)),
	)
	.await;
	assert_eq!(approved.status(), StatusCode::OK);
	assert_eq!(shared.room().entries().last().unwrap().by, By::Reviewer);
}

/// The app under review is on another port of the same host, so its pages
/// have the reviewer's cookie too.
#[tokio::test]
async fn the_app_under_review_can_t_speak_for_the_reviewer() {
	let (shared, _dir) = review();
	let guide = server::router(Arc::clone(&shared));
	let show = act(Action::Show { side: Side::Before });
	let from = |origin: &str| {
		let mut request = request(As::Reviewer, "POST", "/api/review/ask", Some(&show));
		request
			.headers_mut()
			.insert(header::ORIGIN, origin.parse().unwrap());
		request
	};

	for origin in [
		"http://192.168.1.20:7352",
		"https://elsewhere.example",
		"null",
	] {
		let refused = send(&guide, from(origin)).await;
		assert_eq!(refused.status(), StatusCode::FORBIDDEN, "{origin}");
	}

	assert_eq!(shared.room().side(), Side::After);
	let shown = send(&guide, from("http://192.168.1.20:7350")).await;
	assert_eq!(shown.status(), StatusCode::OK);
	assert_eq!(shared.room().side(), Side::Before);

	// The same at the review's public address.
	for (origin, status) in [
		("https://r-a.example.com", StatusCode::OK),
		("https://r-a-after.example.com", StatusCode::FORBIDDEN),
		("http://r-a.example.com", StatusCode::FORBIDDEN),
	] {
		let mut request = from(origin);
		request
			.headers_mut()
			.insert(header::HOST, "r-a.example.com".parse().unwrap());
		let answer = send(&guide, request).await;
		assert_eq!(answer.status(), status, "{origin}");
	}
}

/// It reports what it shows as the native host of an app on a phone does, but
/// only that host has buttons that a person pressed.
#[tokio::test]
async fn the_app_under_review_can_t_press_for_the_reviewer() {
	let (shared, asks, _dir) = heard_review();
	tokio::spawn(super::follow::follow(Arc::clone(&shared), asks));
	let after = side::router(Arc::clone(&shared), Side::After);
	let post = async |path: &str, body: serde_json::Value| {
		let mut request = request(As::Reviewer, "POST", &format!("{}{path}", side::HUB), None);
		request
			.headers_mut()
			.insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
		*request.body_mut() = Body::from(body.to_string());
		let answer = send(&after, request).await;
		assert!(answer.status().is_success(), "{}", answer.status());
		text(answer).await
	};
	let hello = serde_json::json!({
		"protocol": leptoskit_devtools_protocol::PROTOCOL_VERSION,
		"app": "app",
		"platform": "ios",
		"capabilities": ["tree", "panel"],
	});
	let id: String = serde_json::from_str(&post("/agent/sessions", hello).await).unwrap();
	let events = serde_json::json!([
		{ "type": "pressed", "button": "before" },
		{ "type": "pressed", "button": "finish" },
		{ "type": "pressed", "button": "approve" },
		{ "type": "route_changed", "route": "/heard" },
	]);
	post(&format!("/agent/sessions/{id}/events"), events).await;
	let is_heard = |shared: &Shared| {
		let live = shared.live();
		live.devices
			.iter()
			.any(|device| device.route.as_deref() == Some("/heard"))
	};

	while !is_heard(&shared) {
		tokio::time::sleep(std::time::Duration::from_millis(10)).await;
	}

	assert_eq!(shared.room().side(), Side::After);
	assert_eq!(shared.room().decision(), None);
}

#[tokio::test]
async fn a_version_answers_only_the_reviewer() {
	let (shared, _dir) = review();
	let app = Router::new().fallback(async |request: Request| {
		let cookies = request.headers().get(header::COOKIE);
		format!(
			"{} {}",
			request.uri(),
			cookies.map_or("", |cookies| cookies.to_str().unwrap())
		)
	});
	let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
	let address = listener.local_addr().unwrap();
	tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
	let after = side::router(Arc::clone(&shared), Side::After);

	let waiting = send(&after, request(As::Reviewer, "GET", "/", None)).await;
	assert_eq!(waiting.status(), StatusCode::SERVICE_UNAVAILABLE);
	assert!(text(waiting).await.contains("Still building"));

	shared.served(Side::After).answers_at(address);

	for uri in ["/", "/_leptoskit/review/hub/agent/sessions"] {
		let refused = send(&after, request(As::Nobody, "GET", uri, None)).await;
		assert_eq!(refused.status(), StatusCode::FORBIDDEN, "{uri}");
	}

	let mut asked = request(As::Reviewer, "GET", "/reading?sort=new", None);
	asked.headers_mut().append(
		header::COOKIE,
		"lk-after.session=mine; lk-before.session=other"
			.parse()
			.unwrap(),
	);
	let answered = send(&after, asked).await;
	// The review's cookie and the other version's stay behind.
	assert_eq!(text(answered).await, "/reading?sort=new session=mine");
}

#[tokio::test]
async fn an_agent_hears_a_comment_as_it_is_made() {
	let (shared, _dir) = review();
	let guide = server::router(Arc::clone(&shared));
	let after = shared.room().entries().last().unwrap().seq;
	let waiting = {
		let guide = guide.clone();
		tokio::spawn(async move {
			let uri = format!("/api/review/wait?after={after}&seconds=20");
			let news = send(&guide, request(As::Agent, "GET", &uri, None)).await;
			serde_json::from_str::<Vec<Entry>>(&text(news).await).unwrap()
		})
	};
	tokio::task::yield_now().await;

	// Neither is worth interrupting an agent for.
	shared
		.act(
			By::System,
			Action::Build {
				side: Side::After,
				state: BuildState::Ready,
			},
		)
		.unwrap();
	shared
		.act(By::Reviewer, Action::Show { side: Side::Before })
		.unwrap();
	tokio::time::sleep(std::time::Duration::from_millis(50)).await;
	assert!(!waiting.is_finished());

	shared
		.act(
			By::Reviewer,
			Action::Say {
				text: "Why is it green?".into(),
			},
		)
		.unwrap();
	let news = waiting.await.unwrap();
	assert_eq!(news.len(), 3, "with everything since the entry it knew");
	assert!(matches!(&news[2].action, Action::Say { text } if text == "Why is it green?"));
}

#[tokio::test]
async fn a_tour_shows_only_the_pictures_beside_it() {
	let (shared, _dir) = review();
	let guide = server::router(shared);
	let file = async |index: usize| {
		let uri = format!("/api/review/media/the-list/{index}");
		send(&guide, request(As::Reviewer, "GET", &uri, None)).await
	};

	let picture = file(0).await;
	assert_eq!(picture.headers()[header::CONTENT_TYPE], "image/png");
	assert_eq!(text(picture).await, "picture");

	// A link out of the tour's directory, not a picture, and not there.
	for index in 1..4 {
		assert_eq!(file(index).await.status(), StatusCode::NOT_FOUND, "{index}");
	}
}

#[tokio::test]
async fn what_was_said_is_there_after_a_restart() {
	let (shared, dir) = review();
	shared
		.act(
			By::Reviewer,
			Action::Say {
				text: "Looks calm".into(),
			},
		)
		.unwrap();
	let entries = shared.room().entries().to_vec();
	let resumed = super::resume(&dir.path().join("room.jsonl"));
	assert_eq!(resumed.entries(), entries);

	// A file from another version starts over, and is kept.
	let log = dir.path().join("other.jsonl");
	std::fs::write(&log, "{\"seq\": \"one\"}\n").unwrap();
	assert!(super::resume(&log).entries().is_empty());
	assert!(log.with_extension("jsonl.old").is_file());
}

#[test]
fn a_host_is_only_a_name_or_an_address() {
	for host in [
		"mac.tail1234.ts.net",
		"100.101.102.103",
		"[fd7a::1]",
		"mac.local",
	] {
		assert_eq!(super::host(host).as_deref(), Ok(host));
	}

	for other in [
		"",
		"http://mac.local",
		"mac.local:7350",
		"mac.local/review",
		"me@mac.local",
		"two words",
	] {
		assert!(super::host(other).is_err(), "{other}");
	}
}
