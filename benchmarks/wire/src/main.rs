//! Head-to-head wire size and encode/decode speed benchmark:
//! LKW (`leptoskit_wire`) vs JSON, rkyv, Protobuf (`prost`), Postcard, Bincode,
//! MessagePack (`rmp-serde`), CBOR (`ciborium`), and the retired LK Pod layout.

use std::hint::black_box;
use std::io::Write;
use std::time::Instant;

use flate2::Compression as GzCompression;
use flate2::write::GzEncoder;
use leptoskit_wire::Limits;
use leptoskit_wire::Options;
use leptoskit_wire::from_bytes;
use leptoskit_wire::from_bytes_with;
use leptoskit_wire::to_bytes_compiled;
use leptoskit_wire::to_bytes_with;
use prost::Message as ProstMessage;
use rkyv::Archive;
use rkyv::Deserialize as RkyvDeserialize;
use rkyv::Serialize as RkyvSerialize;
use serde::Deserialize;
use serde::Serialize;

// ---------------------------------------------------------------------------
// Compression helpers (simulate HTTPS gzip / brotli transport compression)
// ---------------------------------------------------------------------------

fn gzip_size(data: &[u8]) -> usize {
	let mut enc = GzEncoder::new(Vec::new(), GzCompression::default());
	enc.write_all(data).unwrap();
	enc.finish().unwrap().len()
}

fn brotli_size(data: &[u8]) -> usize {
	let mut out = Vec::new();
	let mut writer = brotli::CompressorWriter::new(&mut out, 4096, 4, 22);
	writer.write_all(data).unwrap();
	drop(writer);
	out.len()
}

// ---------------------------------------------------------------------------
// Timing helper (median of samples after warmup)
// ---------------------------------------------------------------------------

fn bench_us<F: FnMut() -> usize>(iters: usize, mut f: F) -> f64 {
	// Warmup
	for _ in 0..(iters / 10).max(2) {
		black_box(f());
	}

	let mut samples = [0.0f64; 5];
	let batch = (iters / 5).max(1);

	for slot in &mut samples {
		let start = Instant::now();

		for _ in 0..batch {
			black_box(f());
		}
		*slot = start.elapsed().as_secs_f64() * 1_000_000.0 / (batch as f64);
	}

	samples.sort_by(|a, b| a.total_cmp(b));
	samples[2]
}

struct Row {
	name: &'static str,
	raw: usize,
	gzip: usize,
	br: usize,
	enc_us: f64,
	dec_us: f64,
}

fn print_table(title: &str, rows: &[Row]) {
	let json_raw = rows[0].raw as f64;
	let json_gz = rows[0].gzip as f64;
	println!("\n=== {title} ===");
	println!(
		"{:<26} {:>9} {:>8} {:>9} {:>8} {:>9} {:>10} {:>10}",
		"Format", "Raw (B)", "vs JSON", "Gzip (B)", "vs gz", "Br-4 (B)", "Enc (µs)", "Dec (µs)"
	);
	println!("{}", "-".repeat(98));

	for r in rows {
		println!(
			"{:<26} {:>9} {:>7.2}x {:>9} {:>7.2}x {:>9} {:>10.1} {:>10.1}",
			r.name,
			r.raw,
			json_raw / (r.raw as f64),
			r.gzip,
			json_gz / (r.gzip as f64),
			r.br,
			r.enc_us,
			r.dec_us
		);
	}
}

// ---------------------------------------------------------------------------
// Workload 1: Tiny RPC Request (`GetNote { id: 42 }`)
// ---------------------------------------------------------------------------

#[derive(
	Clone, Debug, PartialEq, Serialize, Deserialize, Archive, RkyvSerialize, RkyvDeserialize,
)]
struct GetNote {
	id: u64,
}

#[derive(Clone, PartialEq, ProstMessage)]
struct PbGetNote {
	#[prost(uint64, tag = "1")]
	id: u64,
}

// ---------------------------------------------------------------------------
// Workload 2: Single User Profile
// ---------------------------------------------------------------------------

#[derive(
	Clone, Debug, PartialEq, Serialize, Deserialize, Archive, RkyvSerialize, RkyvDeserialize,
)]
enum Role {
	Member,
	Admin,
	Owner,
}

#[derive(
	Clone, Debug, PartialEq, Serialize, Deserialize, Archive, RkyvSerialize, RkyvDeserialize,
)]
struct UserProfile {
	id: u64,
	username: String,
	email: String,
	display_name: String,
	bio: Option<String>,
	avatar_url: Option<String>,
	verified: bool,
	active: bool,
	mfa_enabled: bool,
	role: Role,
	created_at_ms: i64,
	followers: u32,
	following: u32,
}

#[derive(Clone, PartialEq, ProstMessage)]
struct PbUserProfile {
	#[prost(uint64, tag = "1")]
	id: u64,
	#[prost(string, tag = "2")]
	username: String,
	#[prost(string, tag = "3")]
	email: String,
	#[prost(string, tag = "4")]
	display_name: String,
	#[prost(string, optional, tag = "5")]
	bio: Option<String>,
	#[prost(string, optional, tag = "6")]
	avatar_url: Option<String>,
	#[prost(bool, tag = "7")]
	verified: bool,
	#[prost(bool, tag = "8")]
	active: bool,
	#[prost(bool, tag = "9")]
	mfa_enabled: bool,
	#[prost(int32, tag = "10")]
	role: i32,
	#[prost(int64, tag = "11")]
	created_at_ms: i64,
	#[prost(uint32, tag = "12")]
	followers: u32,
	#[prost(uint32, tag = "13")]
	following: u32,
}

// ---------------------------------------------------------------------------
// Workload 3: 1,000-Row DB Query Table (Notes / Tasks)
// ---------------------------------------------------------------------------

#[derive(
	Clone, Debug, PartialEq, Serialize, Deserialize, Archive, RkyvSerialize, RkyvDeserialize,
)]
enum NoteStatus {
	Draft,
	Published,
	Archived,
}

#[derive(
	Clone, Debug, PartialEq, Serialize, Deserialize, Archive, RkyvSerialize, RkyvDeserialize,
)]
struct NoteRow {
	id: u64,
	workspace_id: u64,
	author_name: String,
	title: String,
	url: String,
	created_at_ms: i64,
	edited_at_ms: Option<i64>,
	pinned: bool,
	starred: bool,
	status: NoteStatus,
	word_count: u32,
	tags: Vec<String>,
}

#[derive(Clone, PartialEq, ProstMessage)]
struct PbNoteRow {
	#[prost(uint64, tag = "1")]
	id: u64,
	#[prost(uint64, tag = "2")]
	workspace_id: u64,
	#[prost(string, tag = "3")]
	author_name: String,
	#[prost(string, tag = "4")]
	title: String,
	#[prost(string, tag = "5")]
	url: String,
	#[prost(int64, tag = "6")]
	created_at_ms: i64,
	#[prost(int64, optional, tag = "7")]
	edited_at_ms: Option<i64>,
	#[prost(bool, tag = "8")]
	pinned: bool,
	#[prost(bool, tag = "9")]
	starred: bool,
	#[prost(int32, tag = "10")]
	status: i32,
	#[prost(uint32, tag = "11")]
	word_count: u32,
	#[prost(string, repeated, tag = "12")]
	tags: Vec<String>,
}

#[derive(Clone, PartialEq, ProstMessage)]
struct PbNoteList {
	#[prost(message, repeated, tag = "1")]
	items: Vec<PbNoteRow>,
}

// ---------------------------------------------------------------------------
// Workload 4: 10,000-Row Quant Sensor / Biometric Time Series
// ---------------------------------------------------------------------------

#[derive(
	Clone, Debug, PartialEq, Serialize, Deserialize, Archive, RkyvSerialize, RkyvDeserialize,
)]
enum Activity {
	Still,
	Walking,
	Running,
	Sleeping,
}

#[derive(
	Clone, Debug, PartialEq, Serialize, Deserialize, Archive, RkyvSerialize, RkyvDeserialize,
)]
struct SensorSample {
	ts_ms: i64,
	device_id: u32,
	heart_rate: f32,
	accel_x: f32,
	accel_y: f32,
	accel_z: f32,
	skin_temp_c: f64,
	battery_pct: u8,
	worn: bool,
	activity: Activity,
}

#[derive(Clone, PartialEq, ProstMessage)]
struct PbSensorSample {
	#[prost(int64, tag = "1")]
	ts_ms: i64,
	#[prost(uint32, tag = "2")]
	device_id: u32,
	#[prost(float, tag = "3")]
	heart_rate: f32,
	#[prost(float, tag = "4")]
	accel_x: f32,
	#[prost(float, tag = "5")]
	accel_y: f32,
	#[prost(float, tag = "6")]
	accel_z: f32,
	#[prost(double, tag = "7")]
	skin_temp_c: f64,
	#[prost(uint32, tag = "8")]
	battery_pct: u32,
	#[prost(bool, tag = "9")]
	worn: bool,
	#[prost(int32, tag = "10")]
	activity: i32,
}

#[derive(Clone, PartialEq, ProstMessage)]
struct PbSensorBatch {
	#[prost(message, repeated, tag = "1")]
	samples: Vec<PbSensorSample>,
}

// ---------------------------------------------------------------------------
// Workload 5: 500-Message Chat Feed with Rich Rust ADTs & Nested Vecs
// ---------------------------------------------------------------------------

#[derive(
	Clone, Debug, PartialEq, Serialize, Deserialize, Archive, RkyvSerialize, RkyvDeserialize,
)]
enum Attachment {
	None,
	Image {
		width: u16,
		height: u16,
		url: String,
	},
	Link {
		url: String,
		title: String,
	},
	VoiceNote {
		duration_ms: u32,
		waveform: Vec<u8>,
	},
}

#[derive(
	Clone, Debug, PartialEq, Serialize, Deserialize, Archive, RkyvSerialize, RkyvDeserialize,
)]
struct Reaction {
	emoji: String,
	count: u16,
	reacted: bool,
}

#[derive(
	Clone, Debug, PartialEq, Serialize, Deserialize, Archive, RkyvSerialize, RkyvDeserialize,
)]
struct ChatMessage {
	id: u64,
	channel_id: u64,
	sender_id: u64,
	sender_name: String,
	sent_at_ms: i64,
	reply_to: Option<u64>,
	edited: bool,
	body: String,
	attachment: Attachment,
	reactions: Vec<Reaction>,
}

// ---------------------------------------------------------------------------
// Workload 6: 2,000 Rich Rust ADT UI/Telemetry Events (Hard for Protobuf!)
// ---------------------------------------------------------------------------

#[derive(
	Clone, Debug, PartialEq, Serialize, Deserialize, Archive, RkyvSerialize, RkyvDeserialize,
)]
enum UiEvent {
	Heartbeat,
	PointerMove {
		x: f32,
		y: f32,
		pressure: f32,
	},
	KeyPress(u32, bool, bool),
	Navigate(String),
	BatchMetrics {
		frame_ms: f32,
		draw_calls: u16,
		memory_kb: u32,
	},
}

// ---------------------------------------------------------------------------
// Workload 7: Binary Media Bundle (16 KiB Thumbnail + Metadata)
// ---------------------------------------------------------------------------

#[derive(
	Clone, Debug, PartialEq, Serialize, Deserialize, Archive, RkyvSerialize, RkyvDeserialize,
)]
struct MediaBundle {
	id: u64,
	mime: String,
	width: u32,
	height: u32,
	sha256: [u8; 32],
	tags: Vec<String>,
	thumbnail: Vec<u8>,
}

#[derive(Clone, PartialEq, ProstMessage)]
struct PbMediaBundle {
	#[prost(uint64, tag = "1")]
	id: u64,
	#[prost(string, tag = "2")]
	mime: String,
	#[prost(uint32, tag = "3")]
	width: u32,
	#[prost(uint32, tag = "4")]
	height: u32,
	#[prost(bytes = "vec", tag = "5")]
	sha256: Vec<u8>,
	#[prost(string, repeated, tag = "6")]
	tags: Vec<String>,
	#[prost(bytes = "vec", tag = "7")]
	thumbnail: Vec<u8>,
}

// ---------------------------------------------------------------------------
// Workload 8: 500-Row Sparse Wide Analytics Table (20 fields, ~80% None/false)
// ---------------------------------------------------------------------------

#[derive(
	Clone, Debug, PartialEq, Serialize, Deserialize, Archive, RkyvSerialize, RkyvDeserialize,
)]
struct SparseEvent {
	id: u64,
	ts_ms: i64,
	app_id: u32,
	event_name: String,
	country: String,
	os: String,
	is_bot: bool,
	is_paid: bool,
	is_trial: bool,
	is_mobile: bool,
	user_id: Option<u64>,
	session_id: Option<String>,
	referrer: Option<String>,
	utm_source: Option<String>,
	utm_medium: Option<String>,
	utm_campaign: Option<String>,
	revenue_cents: Option<i64>,
	latency_ms: Option<u32>,
	error_code: Option<String>,
	experiment: Option<String>,
}

// ---------------------------------------------------------------------------
// LK Pod baseline helper (exact PR #790 wire overhead: 14B LK01 header +
// u16 struct version per struct + u32 lengths + fixed LE ints + u16 enum tags)
// ---------------------------------------------------------------------------

fn lk_pod_encode_notes(notes: &[NoteRow]) -> Vec<u8> {
	let mut out = Vec::with_capacity(notes.len() * 120);
	out.extend_from_slice(b"LK01");
	out.extend_from_slice(&1u16.to_le_bytes()); // codec ver
	out.extend_from_slice(&1u16.to_le_bytes()); // msg type
	out.extend_from_slice(&0u16.to_le_bytes()); // flags
	out.extend_from_slice(&0u32.to_le_bytes()); // placeholder len
	out.extend_from_slice(&(notes.len() as u32).to_le_bytes());

	for n in notes {
		out.extend_from_slice(&1u16.to_le_bytes()); // struct version
		out.extend_from_slice(&n.id.to_le_bytes());
		out.extend_from_slice(&n.workspace_id.to_le_bytes());
		out.extend_from_slice(&(n.author_name.len() as u32).to_le_bytes());
		out.extend_from_slice(n.author_name.as_bytes());
		out.extend_from_slice(&(n.title.len() as u32).to_le_bytes());
		out.extend_from_slice(n.title.as_bytes());
		out.extend_from_slice(&(n.url.len() as u32).to_le_bytes());
		out.extend_from_slice(n.url.as_bytes());
		out.extend_from_slice(&n.created_at_ms.to_le_bytes());

		match n.edited_at_ms {
			None => out.push(0),
			Some(v) => {
				out.push(1);
				out.extend_from_slice(&v.to_le_bytes());
			}
		}

		out.push(u8::from(n.pinned));
		out.push(u8::from(n.starred));

		let status_tag: u16 = match n.status {
			NoteStatus::Draft => 0,
			NoteStatus::Published => 1,
			NoteStatus::Archived => 2,
		};

		out.extend_from_slice(&status_tag.to_le_bytes());
		out.extend_from_slice(&n.word_count.to_le_bytes());
		out.extend_from_slice(&(n.tags.len() as u32).to_le_bytes());

		for t in &n.tags {
			out.extend_from_slice(&(t.len() as u32).to_le_bytes());
			out.extend_from_slice(t.as_bytes());
		}
	}

	let body_len = (out.len() - 14) as u32;
	out[10..14].copy_from_slice(&body_len.to_le_bytes());
	out
}

fn lk_pod_encode_sensors(samples: &[SensorSample]) -> Vec<u8> {
	let mut out = Vec::with_capacity(18 + samples.len() * 44);
	out.extend_from_slice(b"LK01");
	out.extend_from_slice(&1u16.to_le_bytes());
	out.extend_from_slice(&1u16.to_le_bytes());
	out.extend_from_slice(&0u16.to_le_bytes());
	out.extend_from_slice(&0u32.to_le_bytes());
	out.extend_from_slice(&(samples.len() as u32).to_le_bytes());

	for s in samples {
		out.extend_from_slice(&1u16.to_le_bytes()); // struct version
		out.extend_from_slice(&s.ts_ms.to_le_bytes());
		out.extend_from_slice(&s.device_id.to_le_bytes());
		out.extend_from_slice(&s.heart_rate.to_le_bytes());
		out.extend_from_slice(&s.accel_x.to_le_bytes());
		out.extend_from_slice(&s.accel_y.to_le_bytes());
		out.extend_from_slice(&s.accel_z.to_le_bytes());
		out.extend_from_slice(&s.skin_temp_c.to_le_bytes());
		out.push(s.battery_pct);
		out.push(u8::from(s.worn));

		let act: u16 = match s.activity {
			Activity::Still => 0,
			Activity::Walking => 1,
			Activity::Running => 2,
			Activity::Sleeping => 3,
		};

		out.extend_from_slice(&act.to_le_bytes());
	}

	let body_len = (out.len() - 14) as u32;
	out[10..14].copy_from_slice(&body_len.to_le_bytes());
	out
}

// ---------------------------------------------------------------------------
// Generic runner for all Serde + rkyv formats (+ optional Prost + LK Pod)
// ---------------------------------------------------------------------------

fn run_suite<T, P>(
	title: &str,
	value: &T,
	pb_value: Option<&P>,
	pod_bytes: Option<Vec<u8>>,
	iters: usize,
) where
	T: Serialize + for<'de> Deserialize<'de> + PartialEq + std::fmt::Debug,
	T: for<'a> rkyv::Serialize<
			rkyv::api::high::HighSerializer<
				rkyv::util::AlignedVec,
				rkyv::ser::allocator::ArenaHandle<'a>,
				rkyv::rancor::Error,
			>,
		>,
	T::Archived: for<'a> rkyv::bytecheck::CheckBytes<rkyv::api::high::HighValidator<'a, rkyv::rancor::Error>>
		+ rkyv::Deserialize<T, rkyv::api::high::HighDeserializer<rkyv::rancor::Error>>,
	P: ProstMessage + Default,
{
	let mut rows = Vec::new();

	// 1. JSON (serde_json)
	let json = serde_json::to_vec(value).unwrap();
	assert_eq!(&serde_json::from_slice::<T>(&json).unwrap(), value);
	rows.push(Row {
		name: "JSON (serde_json)",
		raw: json.len(),
		gzip: gzip_size(&json),
		br: brotli_size(&json),
		enc_us: bench_us(iters, || serde_json::to_vec(value).unwrap().len()),
		dec_us: bench_us(iters, || {
			let _v: T = serde_json::from_slice(&json).unwrap();
			json.len()
		}),
	});

	// 2. LKW Self-Describing (fast, uncompressed)
	let lkw_fast = to_bytes_with(value, Options::fast()).unwrap();
	assert_eq!(&from_bytes::<T>(&lkw_fast).unwrap(), value);
	rows.push(Row {
		name: "LKW Self-Desc (fast)",
		raw: lkw_fast.len(),
		gzip: gzip_size(&lkw_fast),
		br: brotli_size(&lkw_fast),
		enc_us: bench_us(iters, || {
			to_bytes_with(value, Options::fast()).unwrap().len()
		}),
		dec_us: bench_us(iters, || {
			let _v: T = from_bytes(&lkw_fast).unwrap();
			lkw_fast.len()
		}),
	});

	// 3. LKW Self-Describing (LZ4)
	let lkw_lz4 = to_bytes_with(value, Options::lz4()).unwrap();
	assert_eq!(&from_bytes::<T>(&lkw_lz4).unwrap(), value);
	rows.push(Row {
		name: "LKW Self-Desc (+LZ4)",
		raw: lkw_lz4.len(),
		gzip: gzip_size(&lkw_lz4),
		br: brotli_size(&lkw_lz4),
		enc_us: bench_us(iters, || {
			to_bytes_with(value, Options::lz4()).unwrap().len()
		}),
		dec_us: bench_us(iters, || {
			let _v: T = from_bytes(&lkw_lz4).unwrap();
			lkw_lz4.len()
		}),
	});

	// 4. LKW Self-Describing (compact/deflate)
	let lkw_compact = to_bytes_with(value, Options::compact()).unwrap();
	assert_eq!(&from_bytes::<T>(&lkw_compact).unwrap(), value);
	rows.push(Row {
		name: "LKW Self-Desc (+Deflate)",
		raw: lkw_compact.len(),
		gzip: gzip_size(&lkw_compact),
		br: brotli_size(&lkw_compact),
		enc_us: bench_us(iters, || {
			to_bytes_with(value, Options::compact()).unwrap().len()
		}),
		dec_us: bench_us(iters, || {
			let _v: T = from_bytes(&lkw_compact).unwrap();
			lkw_compact.len()
		}),
	});

	// 5. LKW Compiled / SchemaCache (fast, zero schema header)
	let (lkw_comp, schema) = to_bytes_compiled(value, Options::fast()).unwrap();
	let limits = Limits::default();
	assert_eq!(
		&from_bytes_with::<T>(&lkw_comp, Some(&schema), &limits, false).unwrap(),
		value
	);
	rows.push(Row {
		name: "LKW Compiled (no schema)",
		raw: lkw_comp.len(),
		gzip: gzip_size(&lkw_comp),
		br: brotli_size(&lkw_comp),
		enc_us: bench_us(iters, || {
			to_bytes_compiled(value, Options::fast()).unwrap().0.len()
		}),
		dec_us: bench_us(iters, || {
			let _v: T = from_bytes_with(&lkw_comp, Some(&schema), &limits, false).unwrap();
			lkw_comp.len()
		}),
	});

	// 6. Protobuf (prost) if representable
	if let Some(pb) = pb_value {
		let pb_bytes = pb.encode_to_vec();
		let _ = P::decode(pb_bytes.as_slice()).unwrap();
		rows.push(Row {
			name: "Protobuf (prost)",
			raw: pb_bytes.len(),
			gzip: gzip_size(&pb_bytes),
			br: brotli_size(&pb_bytes),
			enc_us: bench_us(iters, || pb.encode_to_vec().len()),
			dec_us: bench_us(iters, || {
				let _v = P::decode(pb_bytes.as_slice()).unwrap();
				pb_bytes.len()
			}),
		});
	}

	// 7. rkyv (checked access + deserialize, and also checked zero-copy access)
	let rk = rkyv::to_bytes::<rkyv::rancor::Error>(value).unwrap();
	let rk_back: T = rkyv::from_bytes::<T, rkyv::rancor::Error>(&rk).unwrap();
	assert_eq!(&rk_back, value);
	rows.push(Row {
		name: "rkyv (full deser)",
		raw: rk.len(),
		gzip: gzip_size(&rk),
		br: brotli_size(&rk),
		enc_us: bench_us(iters, || {
			rkyv::to_bytes::<rkyv::rancor::Error>(value).unwrap().len()
		}),
		dec_us: bench_us(iters, || {
			let _v: T = rkyv::from_bytes::<T, rkyv::rancor::Error>(&rk).unwrap();
			rk.len()
		}),
	});
	rows.push(Row {
		name: "rkyv (zero-copy check)",
		raw: rk.len(),
		gzip: gzip_size(&rk),
		br: brotli_size(&rk),
		enc_us: bench_us(iters, || {
			rkyv::to_bytes::<rkyv::rancor::Error>(value).unwrap().len()
		}),
		dec_us: bench_us(iters, || {
			let _v = rkyv::access::<T::Archived, rkyv::rancor::Error>(&rk).unwrap();
			rk.len()
		}),
	});

	// 8. Postcard
	let pc = postcard::to_allocvec(value).unwrap();
	assert_eq!(&postcard::from_bytes::<T>(&pc).unwrap(), value);
	rows.push(Row {
		name: "Postcard (no schema)",
		raw: pc.len(),
		gzip: gzip_size(&pc),
		br: brotli_size(&pc),
		enc_us: bench_us(iters, || postcard::to_allocvec(value).unwrap().len()),
		dec_us: bench_us(iters, || {
			let _v: T = postcard::from_bytes(&pc).unwrap();
			pc.len()
		}),
	});

	// 9. Bincode
	let bc = bincode::serialize(value).unwrap();
	assert_eq!(&bincode::deserialize::<T>(&bc).unwrap(), value);
	rows.push(Row {
		name: "Bincode (no schema)",
		raw: bc.len(),
		gzip: gzip_size(&bc),
		br: brotli_size(&bc),
		enc_us: bench_us(iters, || bincode::serialize(value).unwrap().len()),
		dec_us: bench_us(iters, || {
			let _v: T = bincode::deserialize(&bc).unwrap();
			bc.len()
		}),
	});

	// 10. MessagePack (named fields, self-describing)
	let mp = rmp_serde::to_vec_named(value).unwrap();
	assert_eq!(&rmp_serde::from_slice::<T>(&mp).unwrap(), value);
	rows.push(Row {
		name: "MessagePack (named)",
		raw: mp.len(),
		gzip: gzip_size(&mp),
		br: brotli_size(&mp),
		enc_us: bench_us(iters, || rmp_serde::to_vec_named(value).unwrap().len()),
		dec_us: bench_us(iters, || {
			let _v: T = rmp_serde::from_slice(&mp).unwrap();
			mp.len()
		}),
	});

	// 11. CBOR (ciborium)
	let mut cbor = Vec::new();
	ciborium::into_writer(value, &mut cbor).unwrap();
	let cbor_back: T = ciborium::from_reader(cbor.as_slice()).unwrap();
	assert_eq!(&cbor_back, value);
	rows.push(Row {
		name: "CBOR (ciborium)",
		raw: cbor.len(),
		gzip: gzip_size(&cbor),
		br: brotli_size(&cbor),
		enc_us: bench_us(iters, || {
			let mut v = Vec::new();
			ciborium::into_writer(value, &mut v).unwrap();
			v.len()
		}),
		dec_us: bench_us(iters, || {
			let _v: T = ciborium::from_reader(cbor.as_slice()).unwrap();
			cbor.len()
		}),
	});

	// 12. LK Pod baseline (if provided)
	if let Some(pod) = pod_bytes {
		rows.push(Row {
			name: "LK Pod (PR #790 layout)",
			raw: pod.len(),
			gzip: gzip_size(&pod),
			br: brotli_size(&pod),
			enc_us: 0.0,
			dec_us: 0.0,
		});
	}

	print_table(title, &rows);
}

fn main() {
	// 1. Tiny RPC
	let tiny = GetNote { id: 42 };
	let pb_tiny = PbGetNote { id: 42 };
	run_suite(
		"1. Tiny RPC: GetNote { id: 42 }",
		&tiny,
		Some(&pb_tiny),
		None,
		20_000,
	);

	// 2. Single User Profile
	let user = UserProfile {
		id: 1_042_881,
		username: "ada_lovelace".into(),
		email: "ada@analytical-engine.org".into(),
		display_name: "Ada Lovelace".into(),
		bio: Some("Mathematician and writer, first computer programmer.".into()),
		avatar_url: None,
		verified: true,
		active: true,
		mfa_enabled: false,
		role: Role::Admin,
		created_at_ms: 1_733_470_000_000,
		followers: 48_210,
		following: 129,
	};
	let pb_user = PbUserProfile {
		id: user.id,
		username: user.username.clone(),
		email: user.email.clone(),
		display_name: user.display_name.clone(),
		bio: user.bio.clone(),
		avatar_url: user.avatar_url.clone(),
		verified: user.verified,
		active: user.active,
		mfa_enabled: user.mfa_enabled,
		role: 1,
		created_at_ms: user.created_at_ms,
		followers: user.followers,
		following: user.following,
	};
	run_suite(
		"2. Single User Profile (13 fields)",
		&user,
		Some(&pb_user),
		None,
		10_000,
	);

	// 3. 1,000-Row DB Query Table
	let authors = [
		"Ada Lovelace",
		"Grace Hopper",
		"Alan Turing",
		"Edsger Dijkstra",
		"Barbara Liskov",
		"Donald Knuth",
	];
	let tag_pool = [
		"rust", "rpc", "wire", "perf", "wasm", "mobile", "design", "security",
	];
	let notes: Vec<NoteRow> = (0..1_000u64)
		.map(|i| NoteRow {
			id: 50_000 + i,
			workspace_id: 7,
			author_name: authors[(i as usize) % authors.len()].to_owned(),
			title: format!("Architecture review note #{i:04}: wire encoding tradeoffs"),
			url: format!("https://app.leptoskit.dev/w/7/notes/2026-12-06/note-{i:04}"),
			created_at_ms: 1_733_470_000_000 + (i as i64) * 15_000 + ((i % 7) as i64) * 100,
			edited_at_ms: if i % 20 == 0 {
				Some(1_733_470_000_000 + (i as i64) * 15_000 + 60_000)
			} else {
				None
			},

			pinned: i < 3,
			starred: i % 12 == 0,
			status: match i % 10 {
				0 => NoteStatus::Draft,
				9 => NoteStatus::Archived,
				_ => NoteStatus::Published,
			},

			word_count: 180 + ((i * 37) % 900) as u32,
			tags: vec![
				tag_pool[(i as usize) % tag_pool.len()].to_owned(),
				tag_pool[((i as usize) + 3) % tag_pool.len()].to_owned(),
			],
		})
		.collect();
	let pb_notes = PbNoteList {
		items: notes
			.iter()
			.map(|n| PbNoteRow {
				id: n.id,
				workspace_id: n.workspace_id,
				author_name: n.author_name.clone(),
				title: n.title.clone(),
				url: n.url.clone(),
				created_at_ms: n.created_at_ms,
				edited_at_ms: n.edited_at_ms,
				pinned: n.pinned,
				starred: n.starred,
				status: match n.status {
					NoteStatus::Draft => 0,
					NoteStatus::Published => 1,
					NoteStatus::Archived => 2,
				},

				word_count: n.word_count,
				tags: n.tags.clone(),
			})
			.collect(),
	};
	let pod_notes = lk_pod_encode_notes(&notes);
	run_suite(
		"3. 1,000-Row DB Query Table (Notes)",
		&notes,
		Some(&pb_notes),
		Some(pod_notes),
		100,
	);

	// 4. 10,000-Row Quant Biometric/Sensor Time Series
	let sensors: Vec<SensorSample> = (0..10_000u64)
		.map(|i| {
			let t = i as f32 * 0.05;
			SensorSample {
				ts_ms: 1_733_470_000_000 + (i as i64) * 100 + ((i % 3) as i64 - 1),
				device_id: 9001,
				heart_rate: ((72.0 + (t * 0.1).sin() * 4.0) * 10.0).round() / 10.0,
				accel_x: ((t.sin() * 0.15) * 100.0).round() / 100.0,
				accel_y: ((t.cos() * 0.12) * 100.0).round() / 100.0,
				accel_z: ((9.81 + (t * 0.5).sin() * 0.04) * 100.0).round() / 100.0,
				skin_temp_c: ((36.5 + (i as f64 / 5000.0) * 0.2) * 100.0).round() / 100.0,
				battery_pct: (98 - (i / 1000)) as u8,
				worn: true,
				activity: if i < 4000 {
					Activity::Still
				} else if i < 7500 {
					Activity::Walking
				} else {
					Activity::Still
				},
			}
		})
		.collect();
	let pb_sensors = PbSensorBatch {
		samples: sensors
			.iter()
			.map(|s| PbSensorSample {
				ts_ms: s.ts_ms,
				device_id: s.device_id,
				heart_rate: s.heart_rate,
				accel_x: s.accel_x,
				accel_y: s.accel_y,
				accel_z: s.accel_z,
				skin_temp_c: s.skin_temp_c,
				battery_pct: u32::from(s.battery_pct),
				worn: s.worn,
				activity: match s.activity {
					Activity::Still => 0,
					Activity::Walking => 1,
					Activity::Running => 2,
					Activity::Sleeping => 3,
				},
			})
			.collect(),
	};
	let pod_sensors = lk_pod_encode_sensors(&sensors);
	run_suite(
		"4. 10,000-Row Quant Sensor Time Series",
		&sensors,
		Some(&pb_sensors),
		Some(pod_sensors),
		40,
	);

	// 5. 500-Message Chat Feed with Nested ADTs & Reactions
	let emojis = ["👍", "🔥", "🚀", "👀", "❤️", "🎉"];
	let chat: Vec<ChatMessage> = (0..500u64)
		.map(|i| ChatMessage {
			id: 900_000 + i,
			channel_id: 12,
			sender_id: 100 + (i % 8),
			sender_name: authors[(i as usize) % authors.len()].to_owned(),
			sent_at_ms: 1_733_470_000_000 + (i as i64) * 3_500,
			reply_to: if i % 6 == 0 && i > 0 {
				Some(900_000 + i - 1)
			} else {
				None
			},

			edited: i % 15 == 0,
			body: format!(
				"Hey team, update #{i}: binary wire format reduced payload dramatically!"
			),
			attachment: match i % 12 {
				0 => Attachment::Image {
					width: 1920,
					height: 1080,
					url: format!("https://cdn.leptoskit.dev/uploads/2026/12/img_{i:04}.webp"),
				},
				4 => Attachment::Link {
					url: format!("https://docs.leptoskit.dev/rpc/wire#section-{i}"),
					title: "LeptosKit Wire Format Docs".into(),
				},
				8 => Attachment::VoiceNote {
					duration_ms: 4200,
					waveform: vec![12, 24, 48, 60, 52, 40, 28, 16, 10, 18, 30, 44],
				},
				_ => Attachment::None,
			},
			reactions: if i % 3 == 0 {
				vec![
					Reaction {
						emoji: emojis[(i as usize) % emojis.len()].to_owned(),
						count: 1 + (i % 9) as u16,
						reacted: i % 9 == 0,
					},
					Reaction {
						emoji: emojis[((i as usize) + 1) % emojis.len()].to_owned(),
						count: 2,
						reacted: false,
					},
				]
			} else {
				Vec::new()
			},
		})
		.collect();
	run_suite::<_, PbGetNote>(
		"5. 500-Message Chat Feed (Rust ADTs + Nested Vecs)",
		&chat,
		None,
		None,
		100,
	);

	// 6. 2,000 Rich Rust ADT UI Events
	let events: Vec<UiEvent> = (0..2_000u32)
		.map(|i| match i % 5 {
			0 => UiEvent::Heartbeat,
			1 => UiEvent::PointerMove {
				x: 400.0 + (i % 100) as f32 * 0.5,
				y: 300.0 + (i % 50) as f32 * 0.25,
				pressure: 0.5,
			},
			2 => UiEvent::KeyPress(65 + (i % 26), false, i % 10 == 0),
			3 => UiEvent::Navigate(format!("/workspace/7/notes/{}", i % 20)),
			_ => UiEvent::BatchMetrics {
				frame_ms: 16.5,
				draw_calls: 42 + (i % 4) as u16,
				memory_kb: 32_768 + (i % 16) * 64,
			},
		})
		.collect();
	run_suite::<_, PbGetNote>(
		"6. 2,000 Rust ADT UI/Telemetry Events",
		&events,
		None,
		None,
		150,
	);

	// 7. Binary Media Bundle (16 KiB thumbnail + metadata)
	let media = MediaBundle {
		id: 77_889_900,
		mime: "image/webp".into(),
		width: 1920,
		height: 1080,
		sha256: [0xAB; 32],
		tags: vec!["photo".into(), "hdr".into(), "mobile".into()],
		thumbnail: (0..16_384u32)
			.map(|i| ((i.wrapping_mul(31) ^ (i >> 3)) & 0xFF) as u8)
			.collect(),
	};

	let pb_media = PbMediaBundle {
		id: media.id,
		mime: media.mime.clone(),
		width: media.width,
		height: media.height,
		sha256: media.sha256.to_vec(),
		tags: media.tags.clone(),
		thumbnail: media.thumbnail.clone(),
	};
	run_suite(
		"7. Binary Media Bundle (16 KiB raw Vec<u8> + Metadata)",
		&media,
		Some(&pb_media),
		None,
		400,
	);

	// 8. 500-Row Sparse Wide Analytics Table
	let countries = ["US", "GB", "DE", "NG", "JP", "CA", "FR", "BR"];
	let oses = ["macOS", "iOS", "Android", "Linux", "Windows"];
	let ev_names = ["page_view", "rpc_call", "click", "scroll", "purchase"];
	let sparse: Vec<SparseEvent> = (0..500u64)
		.map(|i| SparseEvent {
			id: 1_000_000 + i,
			ts_ms: 1_733_470_000_000 + (i as i64) * 250,
			app_id: 42,
			event_name: ev_names[(i as usize) % ev_names.len()].to_owned(),
			country: countries[(i as usize) % countries.len()].to_owned(),
			os: oses[(i as usize) % oses.len()].to_owned(),
			is_bot: false,
			is_paid: i % 5 == 0,
			is_trial: i % 11 == 0,
			is_mobile: i % 2 == 0,
			user_id: if i % 4 == 0 {
				Some(5000 + (i % 30))
			} else {
				None
			},
			session_id: if i % 3 == 0 {
				Some(format!("sess_{:03}", i % 15))
			} else {
				None
			},
			referrer: if i % 10 == 0 {
				Some("https://github.com/leptoskit/leptoskit".into())
			} else {
				None
			},

			utm_source: None,
			utm_medium: None,
			utm_campaign: None,
			revenue_cents: if i % 50 == 0 { Some(2900) } else { None },
			latency_ms: if i % 2 == 0 {
				Some(12 + (i % 15) as u32)
			} else {
				None
			},

			error_code: None,
			experiment: if i % 8 == 0 {
				Some("wire_v1".into())
			} else {
				None
			},
		})
		.collect();
	run_suite::<_, PbGetNote>(
		"8. 500-Row Sparse Wide Analytics Table (20 fields)",
		&sparse,
		None,
		None,
		150,
	);
}
