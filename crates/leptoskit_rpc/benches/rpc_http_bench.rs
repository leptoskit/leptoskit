//! Live Axum HTTP/1.1 end-to-end throughput & bandwidth benchmark for `leptoskit_rpc`.
//!
//! Run with:
//! `cargo bench -p leptoskit_rpc --features "sqlite,server,client,services" --bench rpc_http_bench`

use std::time::Instant;

use leptoskit_config::RpcConfig;
use leptoskit_rpc as rpc;
use leptoskit_rpc::JSON_CONTENT_TYPE;
use leptoskit_rpc::Transport;
use leptoskit_rpc::server::Server;
use leptoskit_wire::Limits;
use leptoskit_wire::Options;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct BenchRow {
	id: u64,
	ts_ms: i64,
	device: String,
	region: String,
	temp_c: f64,
	humidity: f64,
	pressure_hpa: f64,
	battery_pct: u8,
	online: bool,
	alert: Option<String>,
}

fn build_rows(count: usize) -> Vec<BenchRow> {
	let devices = ["sensor-01", "sensor-02", "sensor-03", "sensor-04"];
	let regions = ["us-east", "us-west", "eu-central"];
	(0..count as u64)
		.map(|i| BenchRow {
			id: 100_000 + i,
			ts_ms: 1_733_470_000_000 + (i as i64) * 1_000,
			device: devices[(i as usize) % devices.len()].to_owned(),
			region: regions[(i as usize) % regions.len()].to_owned(),
			temp_c: (2150 + (i % 35) as i64) as f64 / 100.0,
			humidity: (520 + (i % 20) as i64) as f64 / 10.0,
			pressure_hpa: (10132 + (i % 15) as i64) as f64 / 10.0,
			battery_pct: 75 + (i % 25) as u8,
			online: i % 100 != 0,
			alert: (i % 500 == 0).then(|| "threshold".to_owned()),
		})
		.collect()
}

#[rpc::query]
async fn bench_fetch_rows(_cx: &rpc::QueryCx, count: u32) -> rpc::Result<Vec<BenchRow>> {
	Ok(build_rows(count as usize))
}

#[rpc::mutation]
async fn bench_upload_rows(_cx: &rpc::MutationCx, rows: Vec<BenchRow>) -> rpc::Result<u32> {
	Ok(rows.len() as u32)
}

async fn run_fetch(
	client: &reqwest::Client,
	origin: &str,
	count: u32,
	transport: Transport,
	iters: usize,
) -> (usize, f64) {
	let url = format!("{origin}/rpc/bench_fetch_rows");
	let args = BenchFetchRows { count };

	let req_body = match transport {
		Transport::Json => serde_json::to_vec(&args).unwrap(),
		Transport::Wire(comp) => {
			let mut opts = Options::fast().human_readable(true);
			opts.compression = comp;
			leptoskit_wire::to_bytes_with(&args, opts).unwrap()
		}
	};

	// Warmup + measure response size
	let mut resp_bytes_len = 0usize;

	for _ in 0..5 {
		let resp = client
			.post(&url)
			.header("content-type", transport.content_type())
			.header("accept", transport.accept_header())
			.body(req_body.clone())
			.send()
			.await
			.unwrap();
		assert_eq!(resp.status(), 200);
		let bytes = resp.bytes().await.unwrap();
		resp_bytes_len = bytes.len();

		let rows: Vec<BenchRow> = match transport {
			Transport::Json => serde_json::from_slice(&bytes).unwrap(),
			Transport::Wire(_) => {
				leptoskit_wire::from_bytes_with(&bytes, None, &Limits::rpc(), true).unwrap()
			}
		};

		assert_eq!(rows.len(), count as usize);
	}

	let start = Instant::now();

	for _ in 0..iters {
		let resp = client
			.post(&url)
			.header("content-type", transport.content_type())
			.header("accept", transport.accept_header())
			.body(req_body.clone())
			.send()
			.await
			.unwrap();
		let bytes = resp.bytes().await.unwrap();

		let rows: Vec<BenchRow> = match transport {
			Transport::Json => serde_json::from_slice(&bytes).unwrap(),
			Transport::Wire(_) => {
				leptoskit_wire::from_bytes_with(&bytes, None, &Limits::rpc(), true).unwrap()
			}
		};

		std::hint::black_box(rows);
	}

	let secs = start.elapsed().as_secs_f64();
	(resp_bytes_len, (iters as f64) / secs)
}

async fn run_upload(
	client: &reqwest::Client,
	origin: &str,
	count: usize,
	transport: Transport,
	iters: usize,
) -> (usize, f64) {
	let url = format!("{origin}/rpc/bench_upload_rows");
	let rows = build_rows(count);
	let args = BenchUploadRows { rows };

	let sample_body = match transport {
		Transport::Json => serde_json::to_vec(&args).unwrap(),
		Transport::Wire(comp) => {
			let mut opts = Options::fast().human_readable(true);
			opts.compression = comp;
			leptoskit_wire::to_bytes_with(&args, opts).unwrap()
		}
	};

	let req_len = sample_body.len();

	for _ in 0..3 {
		let body = match transport {
			Transport::Json => serde_json::to_vec(&args).unwrap(),
			Transport::Wire(comp) => {
				let mut opts = Options::fast().human_readable(true);
				opts.compression = comp;
				leptoskit_wire::to_bytes_with(&args, opts).unwrap()
			}
		};

		let resp = client
			.post(&url)
			.header("content-type", transport.content_type())
			.header("accept", transport.accept_header())
			.body(body)
			.send()
			.await
			.unwrap();
		assert_eq!(resp.status(), 200);
		let _ = resp.bytes().await.unwrap();
	}

	let start = Instant::now();

	for _ in 0..iters {
		let body = match transport {
			Transport::Json => serde_json::to_vec(&args).unwrap(),
			Transport::Wire(comp) => {
				let mut opts = Options::fast().human_readable(true);
				opts.compression = comp;
				leptoskit_wire::to_bytes_with(&args, opts).unwrap()
			}
		};

		let resp = client
			.post(&url)
			.header("content-type", transport.content_type())
			.header("accept", transport.accept_header())
			.body(body)
			.send()
			.await
			.unwrap();
		let bytes = resp.bytes().await.unwrap();

		let accepted: u32 = match transport {
			Transport::Json => serde_json::from_slice(&bytes).unwrap(),
			Transport::Wire(_) => {
				leptoskit_wire::from_bytes_with(&bytes, None, &Limits::rpc(), true).unwrap()
			}
		};

		std::hint::black_box(accepted);
	}

	let secs = start.elapsed().as_secs_f64();

	(req_len, (iters as f64) / secs)
}

#[tokio::main]
async fn main() {
	let db = leptoskit_db::testing::sqlite().await;
	let config = RpcConfig {
		transports: vec!["json".to_owned(), "wire".to_owned()],
		default_transport: "wire".to_owned(),
		..RpcConfig::default()
	};
	let app = Server::new(db).rpc_config(&config).router::<()>();
	let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
	let addr = listener.local_addr().unwrap();
	let origin = format!("http://{addr}");
	let handle = tokio::spawn(async move {
		axum::serve(listener, app).await.unwrap();
	});

	let client = reqwest::Client::builder()
		.tcp_nodelay(true)
		.build()
		.unwrap();
	let _ = JSON_CONTENT_TYPE;

	println!("=== leptoskit_rpc live Axum HTTP/1.1 throughput benchmark ===");
	for (label, count, iters) in [
		("tiny_1row", 1u32, 400usize),
		("medium_250", 250, 200),
		("large_2000", 2_000, 80),
	] {
		let (j_bytes, j_rps) = run_fetch(&client, &origin, count, Transport::Json, iters).await;
		let (w_bytes, w_rps) = run_fetch(&client, &origin, count, Transport::WIRE, iters).await;
		let (r_bytes, r_rps) = run_fetch(&client, &origin, count, Transport::WIRE_RAW, iters).await;
		println!(
			"{label:<16} | json {j_bytes:>8}B ({j_rps:>7.1} r/s) | wire {w_bytes:>7}B ({w_rps:>7.1} r/s, {:>5.1}x size, {:>4.2}x rps) | raw {r_bytes:>7}B ({r_rps:>7.1} r/s, {:>4.2}x rps)",
			j_bytes as f64 / w_bytes as f64,
			w_rps / j_rps,
			r_rps / j_rps,
		);
	}

	let (j_bytes, j_rps) = run_upload(&client, &origin, 500, Transport::Json, 120).await;
	let (w_bytes, w_rps) = run_upload(&client, &origin, 500, Transport::WIRE, 120).await;
	let (r_bytes, r_rps) = run_upload(&client, &origin, 500, Transport::WIRE_RAW, 120).await;
	println!(
		"{:<16} | json {j_bytes:>8}B ({j_rps:>7.1} r/s) | wire {w_bytes:>7}B ({w_rps:>7.1} r/s, {:>5.1}x size, {:>4.2}x rps) | raw {r_bytes:>7}B ({r_rps:>7.1} r/s, {:>4.2}x rps)",
		"upload_500",
		j_bytes as f64 / w_bytes as f64,
		w_rps / j_rps,
		r_rps / j_rps,
	);

	handle.abort();
}
