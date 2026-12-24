//! End-to-end tests for `Server::dispatch_json` and `Via::Mcp`: queries,
//! mutations with idempotency receipts, custom guards seeing `Via::Mcp`,
//! per-operation rate limits, and error handling.

#![cfg(feature = "sqlite")]

use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

use axum::body::Body;
use axum::http::Request;
use leptoskit_db::Context;
use leptoskit_query::BoxFuture;
use leptoskit_rpc::Error;
use leptoskit_rpc::MutationCx;
use leptoskit_rpc::QueryCx;
use leptoskit_rpc::Result;
use leptoskit_rpc::server::Call;
use leptoskit_rpc::server::Guard;
use leptoskit_rpc::server::Identity;
use leptoskit_rpc::server::RateLimit;
use leptoskit_rpc::server::Server;
use leptoskit_rpc::server::Via;
use serde_json::json;

#[leptoskit_rpc::query(name = "mcp_test.greet")]
pub async fn greet(_cx: &QueryCx, who: String) -> Result<String> {
	Ok(format!("hello, {who}"))
}

#[leptoskit_rpc::query(name = "mcp_test.ping", rate_limit = 2 / 1m)]
pub async fn ping(_cx: &QueryCx) -> Result<String> {
	Ok("pong".to_owned())
}

static MUTATION_RUNS: AtomicUsize = AtomicUsize::new(0);

#[leptoskit_rpc::mutation(name = "mcp_test.bump")]
pub async fn bump(_cx: &MutationCx, delta: u32) -> Result<u32> {
	let prev = MUTATION_RUNS.fetch_add(1, Ordering::SeqCst);
	Ok(u32::try_from(prev).unwrap_or_default() + delta)
}

struct McpCounterGuard {
	seen: Arc<AtomicUsize>,
}

impl Guard for McpCounterGuard {
	fn check<'a>(&'a self, call: &'a Call<'a>) -> BoxFuture<'a, Result<()>> {
		let seen = Arc::clone(&self.seen);
		let via = call.via;
		Box::pin(async move {
			if via == Via::Mcp {
				seen.fetch_add(1, Ordering::SeqCst);
			}

			Ok(())
		})
	}
}

struct HeaderIdentify;

impl leptoskit_rpc::Identify for HeaderIdentify {
	fn identify<'a>(
		&'a self,
		request: &'a http::request::Parts,
	) -> BoxFuture<'a, Result<Identity>> {
		let caller = request
			.headers
			.get("x-test-caller")
			.and_then(|value| value.to_str().ok())
			.map(str::to_owned);
		Box::pin(async move {
			let identity = Identity::new(Context::new());
			Ok(match caller {
				Some(caller) => identity.with_caller(caller),
				None => identity,
			})
		})
	}
}

async fn server_with_guard() -> (Server, Arc<AtomicUsize>) {
	let db = leptoskit_db::testing::sqlite().await;
	let seen = Arc::new(AtomicUsize::new(0));
	let server = Server::new(db)
		.identify(HeaderIdentify)
		.rate_limit(RateLimit::new())
		.guard(McpCounterGuard {
			seen: Arc::clone(&seen),
		});
	(server, seen)
}

#[tokio::test]
async fn dispatch_json_runs_queries_guards_rate_limits_and_receipts() {
	let (server, seen) = server_with_guard().await;

	let (parts, _) = Request::post("/mcp")
		.header("x-test-caller", "delegation:fam-1")
		.body(Body::empty())
		.unwrap()
		.into_parts();

	// Query runs and guard observes Via::Mcp.
	let out = server
		.dispatch_json(
			&parts,
			"mcp_test.greet",
			json!({ "who": "Ada" }),
			None,
			Via::Mcp,
		)
		.await
		.unwrap();
	assert_eq!(out, json!("hello, Ada"));
	assert_eq!(seen.load(Ordering::SeqCst), 1);

	// Null arguments work for zero-arg queries and operation rate limits apply per caller.
	let first = server
		.dispatch_json(
			&parts,
			"mcp_test.ping",
			serde_json::Value::Null,
			None,
			Via::Mcp,
		)
		.await
		.unwrap();
	let second = server
		.dispatch_json(&parts, "mcp_test.ping", json!({}), None, Via::Mcp)
		.await
		.unwrap();
	assert_eq!(first, json!("pong"));
	assert_eq!(second, json!("pong"));

	let third = server
		.dispatch_json(&parts, "mcp_test.ping", json!({}), None, Via::Mcp)
		.await
		.unwrap_err();
	assert!(
		matches!(third, Error::RateLimited { .. }),
		"expected RateLimited, got {third:?}"
	);

	// A second caller has an independent rate-limit bucket.
	let other = Identity::new(Context::new()).with_caller("delegation:fam-2");
	let other_ping = server
		.dispatch_json_with_identity(other, None, "mcp_test.ping", json!({}), None, Via::Mcp)
		.await
		.unwrap();
	assert_eq!(other_ping, json!("pong"));

	// Mutations replay cached receipts when called twice with the same request_id + caller.
	MUTATION_RUNS.store(0, Ordering::SeqCst);
	let first_mut = server
		.dispatch_json(
			&parts,
			"mcp_test.bump",
			json!({ "delta": 5 }),
			Some("req-1".to_owned()),
			Via::Mcp,
		)
		.await
		.unwrap();
	let replay_mut = server
		.dispatch_json(
			&parts,
			"mcp_test.bump",
			json!({ "delta": 5 }),
			Some("req-1".to_owned()),
			Via::Mcp,
		)
		.await
		.unwrap();
	assert_eq!(first_mut, replay_mut);
	assert_eq!(MUTATION_RUNS.load(Ordering::SeqCst), 1);

	// Unknown operation and non-object arguments fail cleanly.
	let missing = server
		.dispatch_json(&parts, "mcp_test.missing", json!({}), None, Via::Mcp)
		.await
		.unwrap_err();
	assert!(
		matches!(missing, Error::NotFound(_)),
		"expected NotFound, got {missing:?}"
	);

	let bad_args = server
		.dispatch_json(&parts, "mcp_test.greet", json!(["array"]), None, Via::Mcp)
		.await
		.unwrap_err();
	assert!(
		matches!(bad_args, Error::Invalid(_)),
		"expected Invalid, got {bad_args:?}"
	);
}
