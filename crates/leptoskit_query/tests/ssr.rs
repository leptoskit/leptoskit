//! Server rendering and hydration: what the server's render streams for a
//! query, and that the browser's first render from it matches the server's.
//!
//! Both server rendering and browser hydration run under `leptoskit_reactive`'s
//! [`MemorySharedContext`] and `leptoskit_web`'s Async SSR pipeline, so full
//! roundtrip hydration is tested without a browser.

#![cfg(not(target_arch = "wasm32"))]

mod common;

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::time::Duration;

use common::*;
use leptoskit_query::*;
use leptoskit_reactive::MemorySharedContext;
use leptoskit_reactive::SharedContext as _;
use leptoskit_reactive::prelude::*;
use leptoskit_web::html::HtmlNode;
use leptoskit_web::ssr::HYDRATION_SCRIPT_ID;
use leptoskit_web::ssr::SsrOptions;
use leptoskit_web::ssr::render_document_async;
use serde::Deserialize;
use serde::Serialize;

/// A serializable error, as a server function's would be.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Failure(String);

/// Waits for every async hydration payload on `context` and drains them in
/// deterministic id order.
async fn consume_buffers(context: &MemorySharedContext) -> Vec<(u64, String)> {
	context.wait_idle().await;
	let mut entries: Vec<(u64, String)> = context.take_all_data().into_iter().collect();
	entries.sort_by_key(|(id, _)| *id);
	entries
}

/// The context a suspense boundary gives its children.
fn suspense_boundary() -> SuspenseContext {
	SuspenseContext::new()
}

/// Whether something is holding the boundary.
fn is_held(suspense: &SuspenseContext) -> bool {
	suspense.has_pending()
}

/// What a screen renders from a query's state, as the HTML it would emit.
/// Every field a view might branch on is in it, so any difference between
/// the server's render and the browser's first render shows.
#[allow(clippy::trivially_copy_pass_by_ref)]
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
/// suspense does, returning the HTML and what the server streamed.
async fn render_on_server(scope: QueryScope<u32, u32, Failure>) -> (String, Vec<(u64, String)>) {
	init();
	let context = MemorySharedContext::new_ssr();
	let owner = Owner::new_root(Some(context.clone()));
	let query =
		owner.with(|| use_query_in(QueryClient::new(), scope, || 1, QueryObserverOptions::new()));
	wait_for("the server's fetch settles", || {
		owner.with(|| query.fetch_status()) == FetchStatus::Idle
	})
	.await;
	let html = owner.with(|| render(&query));
	let streamed = consume_buffers(&context).await;

	owner.cleanup();
	(html, streamed)
}

/// Hydrates the query in the browser from what the server streamed,
/// returning the browser's context, its owner, and the handle.
fn hydrate_in_browser(
	scope: QueryScope<u32, u32, Failure>,
	streamed: Vec<(u64, String)>,
) -> (Arc<MemorySharedContext>, Owner, QueryHandle<u32, Failure>) {
	// Made outside the owner: `quiet_client` resets the current owner.
	let client = quiet_client();
	hydrate_in_client(client, scope, streamed, QueryObserverOptions::new())
}

fn hydrate_in_client(
	client: QueryClient,
	scope: QueryScope<u32, u32, Failure>,
	streamed: Vec<(u64, String)>,
	options: QueryObserverOptions<u32, Failure>,
) -> (Arc<MemorySharedContext>, Owner, QueryHandle<u32, Failure>) {
	let browser = MemorySharedContext::new_hydrate(streamed.into_iter().collect());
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

	browser.set_is_hydrating(false);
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

	browser.set_is_hydrating(false);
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

	browser.set_is_hydrating(false);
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
	browser.set_is_hydrating(false);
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
		let client = QueryClient::new();
		let scope = scope(calls.clone(), answer.clone()).with_ssr_errors();
		let output = render_document_async(&SsrOptions::default(), move || {
			let query = use_query_in(
				client.clone(),
				scope.clone(),
				|| 1,
				QueryObserverOptions::new(),
			);
			HtmlNode::text(render(&query))
		})
		.await;
		assert!(output.settled, "the actual Async SSR renderer must settle");
		assert!(!output.html.contains("loading=true"), "{}", output.html);

		assert!(
			output.html.contains(if answer.is_ok() {
				"status=Success"
			} else {
				"status=Error"
			}),
			"{}",
			output.html
		);
		assert_eq!(calls.get(), 1);
		assert_eq!(output.hydration_entries, 1);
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
	let failure = Failure("</script><img src=x onerror=alert(1)>".to_owned());
	let client = QueryClient::new();
	let scope = scope(Counter::new(), Err(failure)).with_ssr_errors();
	let output = render_document_async(&SsrOptions::default(), move || {
		let query = use_query_in(
			client.clone(),
			scope.clone(),
			|| 1,
			QueryObserverOptions::new(),
		);
		HtmlNode::text(render(&query))
	})
	.await;

	let marker = format!("id=\"{HYDRATION_SCRIPT_ID}\" type=\"application/json\">");
	let start = output
		.html
		.find(&marker)
		.expect("hydration script tag present")
		+ marker.len();
	let end = output.html[start..]
		.find("</script>")
		.expect("closing script tag")
		+ start;
	let script_body = &output.html[start..end];

	assert!(
		script_body.contains("onerror"),
		"the error is in {script_body}"
	);
	assert!(
		!script_body.contains('<'),
		"nothing can open a tag inside the hydration script: {script_body}"
	);
	assert!(output.html.contains("status=Error"), "{}", output.html);
}

#[tokio::test]
async fn reads_on_the_server_hold_suspense_until_the_fetch_settles() {
	init();
	let context = MemorySharedContext::new_ssr();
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
	let browser = MemorySharedContext::new_hydrate(std::collections::HashMap::new());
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
	let scope = QueryScope::new(|_key: u32| async {
		Ok::<Synchronized, Failure>(Synchronized {
			version: 0,
			entered_drop: None,
			finish_drop: None,
		})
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

	let owner = Owner::new_root(Some(MemorySharedContext::new_ssr()));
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
	let owner = Owner::new_root(Some(MemorySharedContext::new_ssr()));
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
