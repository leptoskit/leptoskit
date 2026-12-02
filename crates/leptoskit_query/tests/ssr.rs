//! Server rendering and hydration: what the server's render streams for a
//! query, and that the browser's first render from it matches the server's.
//!
//! The server side runs under leptos's own `SsrSharedContext`. The browser
//! side runs under a stand-in context that serves the server's payloads the
//! way `__RESOLVED_RESOURCES` does, so hydration is tested without a
//! browser.

#![cfg(not(target_arch = "wasm32"))]

mod common;

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::task::Waker;
use std::time::Duration;

use common::*;
use futures::StreamExt;
use hydration_context::PinnedFuture;
use hydration_context::PinnedStream;
use hydration_context::SerializedDataId;
use hydration_context::SharedContext;
use hydration_context::SsrSharedContext;
use leptos::error::Error;
use leptos::error::ErrorId;
use leptos::prelude::*;
use leptos::reactive::computed::suspense::SuspenseContext;
use leptoskit_query::*;
use serde::Deserialize;
use serde::Serialize;

/// A serializable error, as a server function's would be.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Failure(String);

/// The browser's side of hydration: hands out ids in render order and
/// serves what the server streamed for each.
#[derive(Debug, Default)]
struct Browser {
	id: AtomicUsize,
	resolved: HashMap<String, String>,
	hydrated: AtomicBool,
}

impl Browser {
	fn new(resolved: Vec<(SerializedDataId, String)>) -> Arc<Self> {
		Arc::new(Self {
			resolved: resolved
				.into_iter()
				.map(|(id, data)| (id.into_inner(), data))
				.collect(),
			..Self::default()
		})
	}
}

impl SharedContext for Browser {
	fn is_browser(&self) -> bool {
		true
	}

	fn next_id(&self) -> SerializedDataId {
		SerializedDataId::new(self.id.fetch_add(1, Ordering::Relaxed))
	}

	fn write_async(&self, _id: SerializedDataId, _fut: PinnedFuture<String>) {}

	fn read_data(&self, id: &SerializedDataId) -> Option<String> {
		if !self.during_hydration() {
			return None;
		}

		self.resolved.get(id.as_str()).cloned()
	}

	fn await_data(&self, _id: &SerializedDataId) -> Option<String> {
		None
	}

	fn pending_data(&self) -> Option<PinnedStream<String>> {
		None
	}

	fn during_hydration(&self) -> bool {
		!self.hydrated.load(Ordering::SeqCst)
	}

	fn hydration_complete(&self) {
		self.hydrated.store(true, Ordering::SeqCst);
	}

	fn get_is_hydrating(&self) -> bool {
		true
	}

	fn set_is_hydrating(&self, _is_hydrating: bool) {}

	fn take_errors(&self) -> Vec<(SerializedDataId, ErrorId, Error)> {
		Vec::new()
	}

	fn errors(&self, _boundary_id: &SerializedDataId) -> Vec<(ErrorId, Error)> {
		Vec::new()
	}

	fn seal_errors(&self, _boundary_id: &SerializedDataId) {}

	fn register_error(&self, _boundary: SerializedDataId, _error_id: ErrorId, _error: Error) {}

	fn defer_stream(&self, _wait_for: PinnedFuture<()>) {}

	fn await_deferred(&self) -> Option<PinnedFuture<()>> {
		None
	}

	fn set_incomplete_chunk(&self, _id: SerializedDataId) {}

	fn get_incomplete_chunk(&self, _id: &SerializedDataId) -> bool {
		false
	}
}

/// The context a `<Suspense>` boundary gives its children.
// The task set's type comes from a crate this one does not depend on.
#[allow(clippy::default_trait_access)]
fn suspense_boundary() -> SuspenseContext {
	SuspenseContext::new(ArcRwSignal::new(Default::default()))
}

/// Whether something is holding the boundary.
fn is_held(suspense: &SuspenseContext) -> bool {
	!suspense.poll_empty(Waker::noop())
}

/// What a screen renders from a query's state, as the HTML it would emit.
/// Every field a view might branch on is in it, so any difference between
/// the server's render and the browser's first render shows.
fn render(query: &QueryHandle<u32, Failure>) -> String {
	format!(
		"status={:?} fetch={:?} loading={} data={:?} error={:?} failures={}",
		query.status(),
		query.fetch_status(),
		query.is_loading(),
		query.data(),
		query.error(),
		query.failure_count(),
	)
}

/// A scope whose fetcher answers `answer` after a short wait, counting calls.
fn scope(calls: Counter, answer: Result<u32, Failure>) -> QueryScope<u32, u32, Failure> {
	QueryScope::new(move |_key: u32| {
		calls.hit();
		let answer = answer.clone();
		async move {
			tokio::time::sleep(Duration::from_millis(5)).await;
			answer
		}
	})
	.with_name("ssr")
	.with_retry(Retry::never())
	.with_ssr()
}

/// Renders the query on the server once it has settled, as a page inside
/// `<Suspense>` does, returning the HTML and what the server streamed.
async fn render_on_server(
	scope: QueryScope<u32, u32, Failure>,
) -> (String, Vec<(SerializedDataId, String)>) {
	init();
	let context = Arc::new(SsrSharedContext::new());
	let owner = Owner::new_root(Some(context.clone()));
	let query =
		owner.with(|| use_query_in(QueryClient::new(), scope, || 1, QueryObserverOptions::new()));
	wait_for("the server's fetch settles", || {
		owner.with(|| query.fetch_status()) == FetchStatus::Idle
	})
	.await;
	let html = owner.with(|| render(&query));
	let streamed = context.consume_buffers().await;
	owner.cleanup();
	(html, streamed)
}

/// Hydrates the query in the browser from what the server streamed,
/// returning the browser's context, its owner, and the handle.
fn hydrate_in_browser(
	scope: QueryScope<u32, u32, Failure>,
	streamed: Vec<(SerializedDataId, String)>,
) -> (Arc<Browser>, Owner, QueryHandle<u32, Failure>) {
	// Made outside the owner: `quiet_client` resets the current owner.
	let client = quiet_client();
	hydrate_in_client(client, scope, streamed, QueryObserverOptions::new())
}

fn hydrate_in_client(
	client: QueryClient,
	scope: QueryScope<u32, u32, Failure>,
	streamed: Vec<(SerializedDataId, String)>,
	options: QueryObserverOptions<u32, Failure>,
) -> (Arc<Browser>, Owner, QueryHandle<u32, Failure>) {
	let browser = Browser::new(streamed);
	let owner = Owner::new_root(Some(browser.clone()));
	let query = owner.with(|| use_query_in(client, scope, || 1, options));
	(browser, owner, query)
}

#[tokio::test]
async fn a_server_error_hydrates_as_the_same_error() {
	let server_calls = Counter::new();
	let failure = Err(Failure("not found".to_owned()));
	let (server_html, streamed) =
		render_on_server(scope(server_calls.clone(), failure.clone()).with_ssr_errors()).await;
	assert!(server_html.contains("status=Error"), "{server_html}");
	assert_eq!(streamed.len(), 1);
	assert!(streamed[0].1.contains("not found"), "{:?}", streamed[0].1);

	let calls = Counter::new();
	let (browser, owner, query) =
		hydrate_in_browser(scope(calls.clone(), failure).with_ssr_errors(), streamed);
	let browser_html = owner.with(|| render(&query));
	assert_eq!(
		browser_html, server_html,
		"the browser's first render matches the server's"
	);

	browser.hydration_complete();
	wait_for("the error is retried once hydrated", || calls.get() == 1).await;
	wait_for("the retry settles", || {
		owner.with(|| query.fetch_status()) == FetchStatus::Idle
	})
	.await;
	assert_eq!(
		owner.with(|| query.error()),
		Some(Failure("not found".to_owned()))
	);

	owner.cleanup();
}

#[tokio::test]
async fn an_error_is_streamed_only_when_the_scope_opts_in() {
	let failure = Err(Failure("not found".to_owned()));
	let (server_html, streamed) = render_on_server(scope(Counter::new(), failure.clone())).await;
	assert!(server_html.contains("status=Error"), "{server_html}");
	assert_eq!(streamed.len(), 1);
	assert_eq!(streamed[0].1, "null", "the error stays on the server");

	let calls = Counter::new();
	let (_browser, owner, query) = hydrate_in_browser(scope(calls.clone(), failure), streamed);
	assert!(
		owner.with(|| query.is_loading()),
		"with nothing to hydrate, the browser loads at once"
	);
	wait_for("the browser fetches", || calls.get() == 1).await;

	owner.cleanup();
}

#[tokio::test]
async fn fresh_server_data_hydrates_without_a_refetch() {
	let fresh = |calls| scope(calls, Ok(7)).with_stale_time(Duration::from_secs(60));
	let (server_html, streamed) = render_on_server(fresh(Counter::new())).await;
	assert!(server_html.contains("data=Some(7)"), "{server_html}");

	let calls = Counter::new();
	let (browser, owner, query) = hydrate_in_browser(fresh(calls.clone()), streamed);
	assert_eq!(owner.with(|| render(&query)), server_html);

	browser.hydration_complete();
	settle().await;
	assert_eq!(calls.get(), 0, "fresh hydrated data is not fetched again");
	assert_eq!(owner.with(|| query.data()), Some(7));

	owner.cleanup();
}

#[tokio::test]
async fn stale_server_data_refetches_only_after_hydration() {
	let (server_html, streamed) = render_on_server(scope(Counter::new(), Ok(7))).await;

	let calls = Counter::new();
	let (browser, owner, query) = hydrate_in_browser(scope(calls.clone(), Ok(8)), streamed);
	assert_eq!(
		owner.with(|| render(&query)),
		server_html,
		"a background refetch does not start during hydration"
	);

	browser.hydration_complete();
	wait_for("the stale data is refetched", || {
		owner.with(|| query.data()) == Some(8)
	})
	.await;
	assert_eq!(calls.get(), 1);

	owner.cleanup();
}

#[tokio::test]
async fn an_unmounted_query_skips_its_deferred_fetch() {
	let (_, streamed) = render_on_server(scope(Counter::new(), Ok(7))).await;
	let calls = Counter::new();
	let (browser, owner, _query) = hydrate_in_browser(scope(calls.clone(), Ok(8)), streamed);
	owner.cleanup();
	browser.hydration_complete();
	settle().await;
	assert_eq!(calls.get(), 0, "nobody is left to show the refetch");
}

#[tokio::test]
async fn an_error_the_codec_cannot_encode_stays_on_the_server() {
	let codec = DataCodec::new(
		|_: &Failure| serde_json::from_str("{"),
		serde_json::from_value,
	);
	let (html, streamed) = render_on_server(
		scope(Counter::new(), Err(Failure("private error".into()))).with_error_codec(codec),
	)
	.await;
	assert!(html.contains("status=Error"));
	assert_eq!(streamed[0].1, "null");
}

#[tokio::test]
async fn a_streamed_error_needs_a_matching_client_codec() {
	for has_codec in [false, true] {
		let (_, mut streamed) = render_on_server(
			scope(Counter::new(), Err(Failure("server error".into()))).with_ssr_errors(),
		)
		.await;
		let mut client_scope = scope(Counter::new(), Ok(8));
		if has_codec {
			client_scope = client_scope.with_ssr_errors();
			let mut payload: serde_json::Value = serde_json::from_str(&streamed[0].1).unwrap();
			payload["error"]["error"] = serde_json::json!({"unexpected": "shape"});
			streamed[0].1 = serde_json::to_string(&payload).unwrap();
		}
		let (_, owner, query) = hydrate_in_client(
			quiet_client(),
			client_scope,
			streamed,
			QueryObserverOptions::new().with_enabled(|| false),
		);
		assert_eq!(owner.with(|| query.error()), None);
		assert_eq!(owner.with(|| query.failure_count()), 0);
		owner.cleanup();
	}
}

#[tokio::test]
async fn cached_data_and_newer_errors_win_over_a_streamed_error() {
	for has_data in [false, true] {
		let (_, streamed) = render_on_server(
			scope(Counter::new(), Err(Failure("older server error".into()))).with_ssr_errors(),
		)
		.await;
		let client = quiet_client();
		let client_scope =
			scope(Counter::new(), Err(Failure("newer browser error".into()))).with_ssr_errors();
		if has_data {
			client.set_query_data(&client_scope, 1, 99);
		} else {
			assert!(client.fetch_query(&client_scope, 1).await.is_err());
		}
		let (_, owner, query) = hydrate_in_client(
			client,
			client_scope,
			streamed,
			QueryObserverOptions::new().with_enabled(|| false),
		);
		if has_data {
			assert_eq!(owner.with(|| query.data()), Some(99));
			assert_eq!(owner.with(|| query.error()), None);
		} else {
			assert_eq!(
				owner.with(|| query.error()),
				Some(Failure("newer browser error".into()))
			);
			assert_eq!(owner.with(|| query.failure_count()), 1);
		}
		owner.cleanup();
	}
}

#[tokio::test]
async fn a_real_suspense_view_renders_the_settled_query() {
	for answer in [Ok(7), Err(Failure("not found".into()))] {
		init();
		let calls = Counter::new();
		let context = Arc::new(SsrSharedContext::new());
		let owner = Owner::new_root(Some(context.clone()));
		let stream = owner.with(|| {
			let query = use_query_in(
				QueryClient::new(),
				scope(calls.clone(), answer.clone()).with_ssr_errors(),
				|| 1,
				QueryObserverOptions::new(),
			);
			Suspense(
				SuspenseProps::builder()
					.fallback(|| "Waiting")
					.children(TypedChildren::to_children(move || move || render(&query)))
					.build(),
			)
			.to_html_stream_in_order()
		});
		let html = tokio::time::timeout(Duration::from_secs(3), stream.collect::<String>())
			.await
			.expect("the actual Suspense renderer must finish");
		assert!(!html.contains("loading=true"), "{html}");
		assert!(
			html.contains(if answer.is_ok() {
				"status=Success"
			} else {
				"status=Error"
			}),
			"{html}"
		);
		assert_eq!(calls.get(), 1);
		assert_eq!(context.consume_buffers().await.len(), 1);
		owner.cleanup();
	}
}

#[tokio::test]
async fn streamed_errors_cannot_close_the_script_they_are_embedded_in() {
	let message = "</script><script>alert(1)</script> & \u{2028}\u{2029}".to_owned();
	let failure = Err(Failure(message.clone()));
	let (_, streamed) =
		render_on_server(scope(Counter::new(), failure.clone()).with_ssr_errors()).await;
	let payload = &streamed[0].1;

	for unsafe_character in ['<', '>', '&', '\u{2028}', '\u{2029}'] {
		assert!(
			!payload.contains(unsafe_character),
			"{unsafe_character:?} is escaped in {payload}"
		);
	}

	let (_browser, owner, query) =
		hydrate_in_browser(scope(Counter::new(), failure).with_ssr_errors(), streamed);
	assert_eq!(
		owner.with(|| query.error()),
		Some(Failure(message)),
		"the escapes decode to the original message"
	);

	owner.cleanup();
}

#[tokio::test]
async fn the_streamed_document_never_contains_the_payload_raw() {
	init();
	let context = Arc::new(SsrSharedContext::new());
	let owner = Owner::new_root(Some(context.clone()));
	let failure = Failure("</script><img src=x onerror=alert(1)>".to_owned());
	let query = owner.with(|| {
		use_query_in(
			QueryClient::new(),
			scope(Counter::new(), Err(failure)).with_ssr_errors(),
			|| 1,
			QueryObserverOptions::new(),
		)
	});
	let mut chunks = context.pending_data().expect("the server streams data");
	let mut document = String::new();

	while let Some(chunk) = chunks.next().await {
		document.push_str(&chunk);
	}

	assert!(document.contains("__RESOLVED_RESOURCES"), "{document}");
	assert!(document.contains("onerror"), "the error is in {document}");
	assert!(
		!document.contains('<'),
		"nothing can open a tag: {document}"
	);
	assert_eq!(owner.with(|| query.status()), QueryStatus::Error);

	owner.cleanup();
}

#[tokio::test]
async fn reads_on_the_server_hold_suspense_until_the_fetch_settles() {
	init();
	let context = Arc::new(SsrSharedContext::new());
	let owner = Owner::new_root(Some(context.clone()));
	let gates = Gates::new();
	let suspense = suspense_boundary();
	let query = owner.with(|| {
		provide_context(suspense.clone());
		use_query_in(
			QueryClient::new(),
			gates.scope("gated").with_ssr(),
			|| 1,
			QueryObserverOptions::new(),
		)
	});
	assert!(owner.with(|| query.is_loading()));
	assert!(
		is_held(&suspense),
		"reading a loading query holds the boundary"
	);

	wait_for("the server fetches", || gates.calls() == 1).await;
	gates.answer(0, Ok(3));
	wait_for("the boundary is released", || !is_held(&suspense)).await;
	assert_eq!(owner.with(|| query.data()), Some(3));
	owner.with(|| query.data());
	assert!(!is_held(&suspense), "a settled query holds nothing");

	owner.cleanup();
}

#[tokio::test]
async fn reads_in_the_browser_never_hold_suspense() {
	let gates = Gates::new();
	let client = quiet_client();
	let browser = Browser::new(Vec::new());
	let owner = Owner::new_root(Some(browser));
	let suspense = suspense_boundary();
	let query = owner.with(|| {
		provide_context(suspense.clone());
		use_query_in(
			client,
			gates.scope("gated").with_ssr(),
			|| 1,
			QueryObserverOptions::new(),
		)
	});
	assert!(owner.with(|| query.is_loading()));
	assert!(
		!is_held(&suspense),
		"the browser shows the query's own loading state"
	);

	owner.cleanup();
}

/// Reading a query on one worker thread while another thread publishes new
/// data must wait for the write instead of failing a non-blocking lock and
/// panicking with a misleading "already been disposed" error.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn reading_a_query_while_another_thread_writes_data_never_panics() {
	use std::sync::Barrier;

	/// Releases `barrier` even if the reader panics before reaching it, so the
	/// writer thread cannot deadlock when a regression fails.
	struct Release(Option<Arc<Barrier>>);
	impl Drop for Release {
		fn drop(&mut self) {
			if let Some(barrier) = self.0.take() {
				barrier.wait();
			}
		}
	}

	/// A payload whose drop synchronizes with a concurrent reader, making the
	/// write-in-progress overlap deterministic. Clones omit the barriers so
	/// only the cached entry replaced by `set_query_data` blocks in `Drop`.
	#[derive(Debug)]
	struct Synchronized {
		version: u32,
		entered_drop: Option<Arc<Barrier>>,
		finish_drop: Option<Arc<Barrier>>,
	}

	impl Clone for Synchronized {
		fn clone(&self) -> Self {
			Self {
				version: self.version,
				entered_drop: None,
				finish_drop: None,
			}
		}
	}

	impl Drop for Synchronized {
		fn drop(&mut self) {
			if let Some(entered) = self.entered_drop.take() {
				entered.wait();
			}
			if let Some(finish) = self.finish_drop.take() {
				finish.wait();
			}
		}
	}

	init();
	let client = quiet_client();
	let scope = QueryScope::new(|_key: u32| {
		async {
			Ok::<Synchronized, Failure>(Synchronized {
				version: 0,
				entered_drop: None,
				finish_drop: None,
			})
		}
	})
	.with_name("concurrent-write")
	.with_retry(Retry::never());

	let entered_drop = Arc::new(Barrier::new(2));
	let finish_drop = Arc::new(Barrier::new(2));
	client.set_query_data(
		&scope,
		1,
		Synchronized {
			version: 1,
			entered_drop: Some(Arc::clone(&entered_drop)),
			finish_drop: Some(Arc::clone(&finish_drop)),
		},
	);

	let owner = Owner::new_root(Some(Arc::new(SsrSharedContext::new())));
	let query = owner.with(|| {
		use_query_in(
			client.clone(),
			scope.clone(),
			|| 1,
			QueryObserverOptions::new().with_enabled(|| false),
		)
	});

	let writer = std::thread::spawn({
		let client = client.clone();
		let scope = scope.clone();
		move || {
			client.set_query_data(
				&scope,
				1,
				Synchronized {
					version: 2,
					entered_drop: None,
					finish_drop: None,
				},
			);
		}
	});

	entered_drop.wait();
	let release = Release(Some(Arc::clone(&finish_drop)));
	let observed = owner.with(|| query.data()).expect("query still has data");
	assert_eq!(observed.version, 2);
	drop(release);
	writer.join().expect("writer thread completes cleanly");
	owner.cleanup();
}

/// Multi-threaded SSR renders reading a query while its spawned fetch settles
/// concurrently on another worker thread must never fail with a disposed read.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_ssr_reads_and_writes_never_panic() {
	init();
	let client = quiet_client();
	let scope =
		QueryScope::new(|_key: u32| async { Ok::<Vec<String>, Failure>(vec!["note".into()]) })
			.with_name("concurrent-ssr")
			.with_retry(Retry::never())
			.with_ssr();
	let owner = Owner::new_root(Some(Arc::new(SsrSharedContext::new())));
	let query = owner.with(|| {
		use_query_in(
			client.clone(),
			scope.clone(),
			|| 1,
			QueryObserverOptions::new().with_enabled(|| false),
		)
	});

	let done = Arc::new(AtomicBool::new(false));
	let writers: Vec<_> = (0..2)
		.map(|worker| {
			let client = client.clone();
			let scope = scope.clone();
			let done = Arc::clone(&done);
			std::thread::spawn(move || {
				let mut iteration = 0usize;
				while !done.load(Ordering::Relaxed) {
					client.set_query_data(
						&scope,
						1,
						vec![format!("worker-{worker}-{iteration}"); 32],
					);
					iteration += 1;
				}
			})
		})
		.collect();

	for _ in 0..20_000 {
		let _ = owner.with(|| query.data());
		let _ = owner.with(|| query.with_data(Vec::len));
		let _ = owner.with(|| query.status());
		let _ = owner.with(|| query.fetch_status());
		let _ = owner.with(|| query.meta());
		let _ = owner.with(|| query.get());
	}

	done.store(true, Ordering::Relaxed);
	for writer in writers {
		writer.join().expect("writer finishes cleanly");
	}
	owner.cleanup();
}
