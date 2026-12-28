#![cfg(not(target_arch = "wasm32"))]

//! Screens that rebuild from their own data: every rebuild mounts its
//! queries again, and a mount right after a fetch must not fetch again.
mod common;

use std::time::Duration;

use common::Boom;
use common::Counter;
use common::Gates;
use common::owned;
use common::quiet_client;
use common::settle;
use common::wait_for;
use leptoskit_query::*;
use leptoskit_reactive::prelude::*;

/// The key that every screen here reads.
const KEY: u32 = 21;

/// A scope whose fetcher doubles the key and counts calls, stale at once.
fn doubler(calls: Counter) -> QueryScope<u32, u32, Boom> {
	QueryScope::new(move |key: u32| {
		let calls = calls.clone();
		async move {
			calls.hit();
			tokio::time::sleep(Duration::from_millis(2)).await;
			Ok(key * 2)
		}
	})
	.with_name("rebuild-doubler")
}

/// A scope whose fetcher always fails, without retrying.
fn failing(calls: Counter) -> QueryScope<u32, u32, Boom> {
	QueryScope::new(move |_key: u32| {
		let calls = calls.clone();
		async move {
			calls.hit();
			Err(Boom("down"))
		}
	})
	.with_name("rebuild-failing")
	.with_retry(Retry::never())
}

/// A screen the way leptoskit runs one: an effect that builds the whole view
/// again whenever a signal it read changes, cleaning up the last build's
/// observers first. It reads the query's data and error, as a screen that
/// shows either would.
fn screen(
	client: QueryClient,
	scope: QueryScope<u32, u32, Boom>,
	options: impl Fn() -> QueryObserverOptions<u32, Boom> + Send + Sync + 'static,
	builds: Counter,
) -> Owner {
	let (owner, ()) = owned(move || {
		Effect::new_isomorphic(move |_| {
			builds.hit();
			let query = use_query_in(client.clone(), scope.clone(), || KEY, options());
			let _ = (query.data(), query.error());
		});
	});
	owner
}

#[tokio::test]
async fn a_screen_rebuilt_by_its_own_data_fetches_once() {
	let client = quiet_client();
	let calls = Counter::new();
	let builds = Counter::new();
	let owner = screen(
		client.clone(),
		doubler(calls.clone()),
		QueryObserverOptions::new,
		builds.clone(),
	);

	wait_for("the data", || {
		client.get_query_data(&doubler(Counter::new()), &KEY) == Some(42)
	})
	.await;

	for _ in 0..5 {
		settle().await;
	}

	assert_eq!(
		calls.get(),
		1,
		"the rebuild reuses the fetch that caused it"
	);
	assert_eq!(builds.get(), 2, "one build to load, one to show the data");
	owner.cleanup();
}

#[tokio::test]
async fn without_the_dedupe_window_the_same_screen_refetches_in_a_loop() {
	let client = quiet_client();
	let calls = Counter::new();
	let owner = screen(
		client,
		doubler(calls.clone()),
		|| QueryObserverOptions::new().with_mount_dedupe(Duration::ZERO),
		Counter::new(),
	);

	wait_for("a refetch loop", || calls.get() >= 4).await;
	owner.cleanup();
}

#[tokio::test]
async fn a_failed_query_is_not_retried_by_the_rebuild_its_error_caused() {
	let client = quiet_client();
	let calls = Counter::new();
	let builds = Counter::new();
	let owner = screen(
		client,
		failing(calls.clone()),
		QueryObserverOptions::new,
		builds.clone(),
	);

	wait_for("the error", || builds.get() >= 2).await;

	for _ in 0..5 {
		settle().await;
	}

	assert_eq!(calls.get(), 1, "retry on mount waits for the window too");
	assert_eq!(builds.get(), 2);
	owner.cleanup();
}

/// Only new data ends an invalidation, so after a failed refetch the data
/// stays invalidated. The rebuild that shows the error must not ask again.
#[tokio::test]
async fn a_failed_refetch_of_invalidated_data_is_not_repeated_by_the_rebuild_it_caused() {
	let client = quiet_client();
	let calls = Counter::new();
	let scope = failing(calls.clone());
	client.set_query_data(&scope, KEY, 42);
	let owner = screen(
		client.clone(),
		scope.clone(),
		QueryObserverOptions::new,
		Counter::new(),
	);

	for round in 1..=2 {
		drop(client.invalidate_queries(QueryFilter::all()));
		wait_for("the refetch", || calls.get() >= round).await;

		for _ in 0..5 {
			settle().await;
		}

		assert_eq!(calls.get(), round, "one refetch for each invalidation");
	}

	let state = client.get_query_state(&scope, &KEY).unwrap();
	assert_eq!((state.data, state.error), (Some(42), Some(Boom("down"))));
	assert!(state.meta.is_invalidated);
	owner.cleanup();
}

/// A fetch from before the invalidation read nothing that it marked, so its
/// failure is no answer for the screen that opens next.
#[tokio::test]
async fn a_fetch_that_was_invalidated_on_its_way_does_not_count_when_it_fails() {
	let client = quiet_client();
	let gates = Gates::new();
	let scope = gates.scope("rebuild-outdated");
	client.set_query_data(&scope, KEY, 42);

	drop(client.refetch_queries(QueryFilter::all()));
	wait_for("the first fetch", || gates.calls() == 1).await;
	drop(client.invalidate_queries_with(QueryFilter::all(), InvalidateOptions::MARK_ONLY));
	gates.answer(0, Err(Boom("down")));
	let error = || client.get_query_state(&scope, &KEY).unwrap().error;
	wait_for("its error", || error().is_some()).await;

	let owner = screen(
		client.clone(),
		scope.clone(),
		QueryObserverOptions::new,
		Counter::new(),
	);
	wait_for("a fetch of its own", || gates.calls() == 2).await;
	gates.answer(1, Err(Boom("still down")));
	wait_for("its error", || error() == Some(Boom("still down"))).await;

	for _ in 0..5 {
		settle().await;
	}

	assert_eq!(gates.calls(), 2, "the screen asks once");
	owner.cleanup();
}

#[tokio::test]
async fn a_mount_after_the_window_refetches_stale_data() {
	common::init();
	let client = QueryClient::new().with_defaults(
		QueryDefaults::new()
			.with_refetch_on_window_focus(RefetchOn::Never)
			.with_refetch_on_reconnect(RefetchOn::Never)
			.with_network_mode(NetworkMode::Always)
			.with_mount_dedupe(Duration::from_millis(40)),
	);
	let calls = Counter::new();
	let scope = doubler(calls.clone());
	assert_eq!(client.fetch_query(&scope, KEY).await, Ok(42));

	let (inside, _) = owned(|| {
		use_query_in(
			client.clone(),
			scope.clone(),
			|| KEY,
			QueryObserverOptions::new(),
		)
	});
	settle().await;
	assert_eq!(calls.get(), 1, "a mount inside the window reuses the fetch");

	tokio::time::sleep(Duration::from_millis(60)).await;
	let (after, _) = owned(|| {
		use_query_in(
			client.clone(),
			scope.clone(),
			|| KEY,
			QueryObserverOptions::new(),
		)
	});
	wait_for("the refetch", || calls.get() == 2).await;

	inside.cleanup();
	after.cleanup();
}

#[tokio::test]
async fn always_refetching_on_mount_still_waits_for_the_window() {
	let client = quiet_client();
	let calls = Counter::new();
	let scope = doubler(calls.clone());
	assert_eq!(client.fetch_query(&scope, KEY).await, Ok(42));

	let options = || QueryObserverOptions::new().with_refetch_on_mount(RefetchOn::Always);
	let (inside, _) = owned(|| use_query_in(client.clone(), scope.clone(), || KEY, options()));
	settle().await;
	assert_eq!(calls.get(), 1);

	let (outside, _) = owned(|| {
		use_query_in(
			client.clone(),
			scope.clone(),
			|| KEY,
			options().with_mount_dedupe(Duration::ZERO),
		)
	});
	wait_for("the refetch", || calls.get() == 2).await;

	inside.cleanup();
	outside.cleanup();
}

#[tokio::test]
async fn an_invalidated_query_refetches_on_mount_inside_the_window() {
	let client = quiet_client();
	let calls = Counter::new();
	let scope = doubler(calls.clone());
	assert_eq!(client.fetch_query(&scope, KEY).await, Ok(42));
	drop(client.invalidate_queries(QueryFilter::all()));

	let (owner, _) = owned(|| {
		use_query_in(
			client.clone(),
			scope.clone(),
			|| KEY,
			QueryObserverOptions::new(),
		)
	});
	wait_for("the refetch", || calls.get() == 2).await;
	owner.cleanup();
}

#[tokio::test]
async fn data_written_by_hand_is_not_a_fetch_that_just_settled() {
	let client = quiet_client();
	let calls = Counter::new();
	let scope = doubler(calls.clone());
	client.set_query_data(&scope, KEY, 7);

	let (owner, query) = owned(|| {
		use_query_in(
			client.clone(),
			scope.clone(),
			|| KEY,
			QueryObserverOptions::new(),
		)
	});
	assert_eq!(query.data(), Some(7));
	wait_for("the fetch", || calls.get() == 1).await;
	owner.cleanup();
}

#[tokio::test]
async fn a_reset_query_forgets_its_last_fetch() {
	let client = quiet_client();
	let calls = Counter::new();
	let scope = doubler(calls.clone());
	assert_eq!(client.fetch_query(&scope, KEY).await, Ok(42));
	drop(client.reset_queries(QueryFilter::all()));

	let (owner, _) = owned(|| {
		use_query_in(
			client.clone(),
			scope.clone(),
			|| KEY,
			QueryObserverOptions::new(),
		)
	});
	wait_for("the fetch", || calls.get() == 2).await;
	owner.cleanup();
}
