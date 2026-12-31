//! `leptoskit-cloud-cms`: multi-tenant cluster CMS Hub binary.

#![forbid(unsafe_code)]

use std::net::SocketAddr;
use std::sync::Arc;

use clap::Parser;
use leptoskit_cloud_cms::CmsHub;
use leptoskit_cloud_cms::RecordingCachePurger;

#[derive(Debug, Parser)]
#[command(
	name = "leptoskit-cloud-cms",
	version,
	about = "LeptosKit Cloud multi-tenant CMS Hub"
)]
struct Args {
	/// TCP listen address.
	#[arg(
		long,
		env = "LEPTOSKIT_CLOUD_CMS_BIND",
		default_value = "127.0.0.1:8085"
	)]
	bind: SocketAddr,
	/// Optional deterministic shard index (`0..shard_count`).
	#[arg(long, env = "LEPTOSKIT_CLOUD_CMS_SHARD_INDEX", default_value_t = 0)]
	shard_index: u32,
	/// Total number of CMS Hub shards on this cluster.
	#[arg(long, env = "LEPTOSKIT_CLOUD_CMS_SHARD_COUNT", default_value_t = 1)]
	shard_count: u32,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
	let args = Args::parse();
	let hub = CmsHub::new(Arc::new(RecordingCachePurger::default()));
	let listener = tokio::net::TcpListener::bind(args.bind).await?;
	eprintln!(
		"leptoskit-cloud-cms listening on {} (shard {}/{})",
		args.bind, args.shard_index, args.shard_count
	);
	axum::serve(listener, hub.router())
		.with_graceful_shutdown(async {
			let _ = tokio::signal::ctrl_c().await;
		})
		.await?;
	Ok(())
}
