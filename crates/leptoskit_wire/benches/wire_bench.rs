//! Self-contained regression benchmark suite for `leptoskit_wire` (LKW v1).
//!
//! Run with:
//! `cargo bench -p leptoskit_wire`
//!
//! Measures wire byte sizes, encode/decode latency (µs), and throughput across
//! single-row RPCs, compiled `SchemaCache` streams, large columnar tables,
//! rich Rust ADTs, sparse wide structs, prefix-coded URLs, and binary media.

use std::hint::black_box;
use std::time::Instant;

use leptoskit_wire::Limits;
use leptoskit_wire::Options;
use leptoskit_wire::SchemaCache;
use leptoskit_wire::from_bytes;
use leptoskit_wire::to_bytes_with;
use serde::Deserialize;
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct UserProfile {
	id: u64,
	username: String,
	email: String,
	display_name: String,
	avatar_url: Option<String>,
	role: String,
	verified: bool,
	created_at_ms: i64,
	last_seen_ms: i64,
	reputation: i32,
	tags: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct NoteItem {
	id: u64,
	workspace_id: u64,
	author: String,
	title: String,
	body: String,
	pinned: bool,
	archived: bool,
	updated_at_ms: i64,
	category: Option<String>,
	tags: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct SensorReading {
	id: u64,
	ts_ms: i64,
	device: String,
	region: String,
	temp_c: f64,
	humidity: f64,
	pressure_hpa: f64,
	lat: f64,
	lon: f64,
	battery_pct: u8,
	online: bool,
	alert: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
enum ChatKind {
	Text {
		body: String,
		edited: bool,
	},
	Reaction {
		target_id: u64,
		emoji: String,
	},
	Attachment {
		url: String,
		mime: String,
		bytes: u64,
	},
	SystemJoin {
		inviter: Option<String>,
	},
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct ChatMessage {
	id: u64,
	room_id: u64,
	sender: String,
	ts_ms: i64,
	kind: ChatKind,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
enum UiEvent {
	Click { x: f32, y: f32, button: u8 },
	Scroll { dx: f32, dy: f32 },
	KeyPress { code: u32, shift: bool, ctrl: bool },
	Focus { target: String },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct MediaBundle {
	id: u64,
	filename: String,
	mime: String,
	width: u32,
	height: u32,
	sha256: Vec<u8>,
	payload: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct SparseRecord {
	id: u64,
	kind: String,
	f1: Option<String>,
	f2: Option<String>,
	f3: Option<i64>,
	f4: Option<f64>,
	f5: Option<bool>,
	f6: Option<String>,
	f7: Option<u32>,
	f8: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct UrlEntry {
	id: u64,
	url: String,
	status: u16,
	latency_ms: u32,
}

fn make_user() -> UserProfile {
	UserProfile {
		id: 42_001_987,
		username: "ada_lovelace".into(),
		email: "ada@analytical.engine.example".into(),
		display_name: "Ada Lovelace".into(),
		avatar_url: Some("https://cdn.leptoskit.dev/avatars/42001987.webp".into()),
		role: "maintainer".into(),
		verified: true,
		created_at_ms: 1_700_000_000_000,
		last_seen_ms: 1_765_000_123_456,
		reputation: 98_420,
		tags: vec!["rust".into(), "wasm".into(), "rpc".into()],
	}
}

fn make_notes(n: usize) -> Vec<NoteItem> {
	let authors = ["alice", "bob", "carol", "dave", "eve"];
	let cats = ["work", "design", "eng", "ops"];
	let tags = ["urgent", "q4", "draft", "review", "ship"];
	(0..n as u64)
		.map(|i| NoteItem {
			id: 10_000 + i,
			workspace_id: 7,
			author: authors[(i as usize) % authors.len()].into(),
			title: format!("Architecture note #{i}: wire codec design"),
			body: format!("Summary for note #{i} covering columnar framing and adaptive codecs."),
			pinned: i % 25 == 0,
			archived: i % 10 == 0,
			updated_at_ms: 1_733_000_000_000 + (i as i64) * 60_000,
			category: if i % 4 == 0 {
				None
			} else {
				Some(cats[(i as usize) % cats.len()].into())
			},

			tags: vec![
				tags[(i as usize) % tags.len()].into(),
				tags[((i as usize) + 2) % tags.len()].into(),
			],
		})
		.collect()
}

fn make_sensors(n: usize) -> Vec<SensorReading> {
	let devices = [
		"sensor-north-01",
		"sensor-north-02",
		"sensor-south-01",
		"sensor-west-01",
	];
	let regions = ["us-east", "us-west", "eu-central"];
	(0..n as u64)
		.map(|i| SensorReading {
			id: 1_000_000 + i,
			ts_ms: 1_733_470_000_000 + (i as i64) * 1_000,
			device: devices[(i as usize) % devices.len()].into(),
			region: regions[(i as usize) % regions.len()].into(),
			temp_c: ((2150 + ((i % 35) as i64) - 17) as f64) / 100.0,
			humidity: ((520 + ((i % 20) as i64)) as f64) / 10.0,
			pressure_hpa: ((10132 + ((i % 15) as i64)) as f64) / 10.0,
			lat: ((37_7749 + ((i % 7) as i64)) as f64) / 10_000.0,
			lon: ((-122_4194 - ((i % 7) as i64)) as f64) / 10_000.0,
			battery_pct: 75 + (i % 25) as u8,
			online: i % 100 != 0,
			alert: if i % 500 == 0 {
				Some("threshold".into())
			} else {
				None
			},
		})
		.collect()
}

fn make_chat(n: usize) -> Vec<ChatMessage> {
	let users = ["ada", "grace", "linus", "barbara", "ken", "margaret"];
	let emojis = ["🚀", "🔥", "👍", "🎉"];
	(0..n as u64)
		.map(|i| ChatMessage {
			id: 500_000 + i,
			room_id: 12 + (i % 4),
			sender: users[(i as usize) % users.len()].into(),
			ts_ms: 1_733_470_000_000 + (i as i64) * 2_500,
			kind: match i % 4 {
				0 => ChatKind::Text {
					body: format!("Shipping update #{i}: benchmarks are looking fast."),
					edited: i % 12 == 0,
				},
				1 => ChatKind::Reaction {
					target_id: 500_000 + i.saturating_sub(1),
					emoji: emojis[(i as usize) % emojis.len()].into(),
				},
				2 => ChatKind::Attachment {
					url: format!("https://files.leptoskit.dev/rooms/12/asset_{i:05}.png"),
					mime: "image/png".into(),
					bytes: 40_960 + (i % 64) * 512,
				},
				_ => ChatKind::SystemJoin {
					inviter: if i % 8 == 3 { Some("ada".into()) } else { None },
				},
			},
		})
		.collect()
}

fn make_events(n: usize) -> Vec<UiEvent> {
	let targets = ["#submit", "#search", "#nav-home", "#editor", "#settings"];
	(0..n as u64)
		.map(|i| match i % 4 {
			0 => UiEvent::Click {
				x: ((i % 1920) as f32) * 0.5,
				y: ((i % 1080) as f32) * 0.5,
				button: (i % 3) as u8,
			},
			1 => UiEvent::Scroll {
				dx: 0.0,
				dy: ((i % 20) as f32) * 4.0,
			},
			2 => UiEvent::KeyPress {
				code: 65 + (i % 26) as u32,
				shift: i % 6 == 0,
				ctrl: false,
			},
			_ => UiEvent::Focus {
				target: targets[(i as usize) % targets.len()].into(),
			},
		})
		.collect()
}

fn make_media() -> MediaBundle {
	let mut payload = Vec::with_capacity(16_384);
	let mut x = 0x1234_5678_9abc_def0_u64;

	for _ in 0..16_384 {
		x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
		payload.push((x >> 56) as u8);
	}

	MediaBundle {
		id: 88_123,
		filename: "hero-banner.webp".into(),
		mime: "image/webp".into(),
		width: 1920,
		height: 1080,
		sha256: (0u8..32).collect(),
		payload,
	}
}

fn make_sparse(n: usize) -> Vec<SparseRecord> {
	let kinds = ["event", "metric", "audit"];
	(0..n as u64)
		.map(|i| SparseRecord {
			id: i,
			kind: kinds[(i as usize) % kinds.len()].into(),
			f1: if i % 20 == 0 {
				Some("alpha".into())
			} else {
				None
			},

			f2: None,
			f3: if i % 15 == 0 {
				Some(i as i64 * 10)
			} else {
				None
			},

			f4: None,
			f5: if i % 50 == 0 { Some(true) } else { None },
			f6: None,
			f7: None,
			f8: if i % 40 == 0 {
				Some(format!("note-{i}"))
			} else {
				None
			},
		})
		.collect()
}

fn make_urls(n: usize) -> Vec<UrlEntry> {
	(0..n as u64)
		.map(|i| UrlEntry {
			id: i,
			url: format!("https://api.leptoskit.dev/v2/workspaces/acme/projects/web/items/{i:06}"),
			status: if i % 50 == 0 { 404 } else { 200 },
			latency_ms: 8 + (i % 25) as u32,
		})
		.collect()
}

fn time_us<F: FnMut()>(iters: usize, mut f: F) -> f64 {
	// Warmup
	for _ in 0..(iters / 10).max(2) {
		f();
	}

	let mut samples = [0.0f64; 5];
	let per = (iters / samples.len()).max(1);

	for slot in &mut samples {
		let start = Instant::now();

		for _ in 0..per {
			f();
		}
		*slot = start.elapsed().as_secs_f64() * 1_000_000.0 / (per as f64);
	}

	samples.sort_by(f64::total_cmp);
	samples[samples.len() / 2]
}

fn bench_workload<T>(name: &str, value: &T, iters: usize)
where
	T: Serialize + for<'de> Deserialize<'de> + PartialEq + std::fmt::Debug,
{
	let fast_bytes = to_bytes_with(value, Options::fast()).expect("encode fast");
	let lz4_bytes = to_bytes_with(value, Options::lz4()).expect("encode lz4");
	assert_eq!(&from_bytes::<T>(&fast_bytes).expect("decode fast"), value);
	assert_eq!(&from_bytes::<T>(&lz4_bytes).expect("decode lz4"), value);

	let fast_enc = time_us(iters, || {
		let out = to_bytes_with(black_box(value), Options::fast()).unwrap();
		black_box(out);
	});
	let fast_dec = time_us(iters, || {
		let out: T = from_bytes(black_box(&fast_bytes)).unwrap();
		black_box(out);
	});
	let lz4_enc = time_us(iters, || {
		let out = to_bytes_with(black_box(value), Options::lz4()).unwrap();
		black_box(out);
	});
	let lz4_dec = time_us(iters, || {
		let out: T = from_bytes(black_box(&lz4_bytes)).unwrap();
		black_box(out);
	});

	#[cfg(feature = "json")]
	let (json_len, json_enc, json_dec) = {
		let jb = serde_json::to_vec(value).expect("encode json");
		let je = time_us(iters, || {
			let out = serde_json::to_vec(black_box(value)).unwrap();
			black_box(out);
		});
		let jd = time_us(iters, || {
			let out: T = serde_json::from_slice(black_box(&jb)).unwrap();
			black_box(out);
		});
		(jb.len(), je, jd)
	};

	#[cfg(not(feature = "json"))]
	let (json_len, json_enc, json_dec) = (0usize, 0.0f64, 0.0f64);

	let ratio_fast = if json_len > 0 {
		json_len as f64 / fast_bytes.len() as f64
	} else {
		0.0
	};
	let ratio_lz4 = if json_len > 0 {
		json_len as f64 / lz4_bytes.len() as f64
	} else {
		0.0
	};

	println!(
		"{name:<14} | json {json_len:>8}B ({json_enc:>7.1}/{json_dec:>7.1}µs) | fast {fast_len:>7}B ({ratio_fast:>5.1}x, {fast_enc:>7.1}/{fast_dec:>7.1}µs) | lz4 {lz4_len:>7}B ({ratio_lz4:>5.1}x, {lz4_enc:>7.1}/{lz4_dec:>7.1}µs)",
		fast_len = fast_bytes.len(),
		lz4_len = lz4_bytes.len(),
	);
}

fn bench_schema_cache(user: &UserProfile, iters: usize) {
	let mut tx = SchemaCache::new();
	let mut rx = SchemaCache::new();
	let first = tx.encode(user, Options::fast()).unwrap();
	let _: UserProfile = rx.decode(&first, &Limits::default(), false).unwrap();
	let warm = tx.encode(user, Options::fast()).unwrap();
	let decoded: UserProfile = rx.decode(&warm, &Limits::default(), false).unwrap();
	assert_eq!(&decoded, user);

	let enc = time_us(iters, || {
		let out = tx.encode(black_box(user), Options::fast()).unwrap();
		black_box(out);
	});
	let dec = time_us(iters, || {
		let out: UserProfile = rx
			.decode(black_box(&warm), &Limits::default(), false)
			.unwrap();
		black_box(out);
	});
	println!(
		"{:<14} | first {:>7}B, warm {:>7}B | enc {:>7.2}µs / dec {:>7.2}µs (total {:>7.2}µs)",
		"cache_user",
		first.len(),
		warm.len(),
		enc,
		dec,
		enc + dec,
	);
}

fn main() {
	println!("=== leptoskit_wire (LKW v1) regression benchmark ===");
	let user = make_user();
	bench_workload("single_user", &user, 20_000);
	bench_schema_cache(&user, 40_000);
	bench_workload("notes_1k", &make_notes(1_000), 100);
	bench_workload("sensors_10k", &make_sensors(10_000), 30);
	bench_workload("chat_500", &make_chat(500), 200);
	bench_workload("events_2k", &make_events(2_000), 150);

	bench_workload("media_16k", &make_media(), 1_500);
	bench_workload("sparse_500", &make_sparse(500), 300);
	bench_workload("urls_1k", &make_urls(1_000), 200);
}
