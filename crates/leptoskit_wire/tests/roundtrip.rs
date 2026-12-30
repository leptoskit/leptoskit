//! Exhaustive round-trip, codec, schema-evolution, and inspector tests for `leptoskit_wire`.

use std::collections::BTreeMap;
use std::collections::HashMap;

use leptoskit_wire::Compression;
use leptoskit_wire::DEFAULT_SCHEMA_CACHE_ENTRIES;
use leptoskit_wire::Error;
use leptoskit_wire::Limits;
use leptoskit_wire::Options;
use leptoskit_wire::SchemaCache;
use leptoskit_wire::extract_schema;
use leptoskit_wire::from_bytes;
use leptoskit_wire::from_bytes_with;
use leptoskit_wire::to_bytes;
use leptoskit_wire::to_bytes_compiled;
use leptoskit_wire::to_bytes_with;
#[cfg(feature = "json")]
use leptoskit_wire::to_json_value;
use serde::Deserialize;
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Primitives {
	unit: (),
	flag: bool,
	u8_v: u8,
	u16_v: u16,
	u32_v: u32,
	u64_v: u64,
	u128_v: u128,
	i8_v: i8,
	i16_v: i16,
	i32_v: i32,
	i64_v: i64,
	i128_v: i128,
	f32_v: f32,
	f64_v: f64,
	ch: char,
	text: String,
	raw_bytes: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
enum RichEvent {
	Ping,
	Click { x: f32, y: f32, double: bool },
	Key(u32, bool),
	Message(String),
	Nested(Option<Vec<u16>>),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct TradeRow {
	id: u64,
	channel_id: u64,
	symbol: String,
	url: String,
	price: f64,
	qty: u32,
	ts_ms: i64,
	is_maker: bool,
	note: Option<String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	skipped_tag: Option<String>,
	event: RichEvent,
	tags: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct TreeNode {
	id: u32,
	label: String,
	children: Vec<TreeNode>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
enum Expr {
	Lit(i64),
	Add(Box<Expr>, Box<Expr>),
	Neg(Box<Expr>),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum InternalTagged {
	Created { id: u64, name: String },
	Deleted { id: u64 },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
enum UntaggedVal {
	Int(i64),
	Text(String),
	List(Vec<u32>),
}

fn all_modes() -> Vec<Options> {
	#[cfg(feature = "deflate")]
	{
		vec![Options::fast(), Options::lz4(), Options::compact()]
	}
	#[cfg(not(feature = "deflate"))]
	{
		vec![Options::fast(), Options::lz4()]
	}
}

#[test]
fn all_primitives_roundtrip_across_modes() {
	let val = Primitives {
		unit: (),
		flag: true,
		u8_v: 255,
		u16_v: 65_535,
		u32_v: u32::MAX,
		u64_v: u64::MAX,
		u128_v: u128::MAX,
		i8_v: i8::MIN,
		i16_v: i16::MIN,
		i32_v: i32::MIN,
		i64_v: i64::MIN,
		i128_v: i128::MIN,
		f32_v: -0.0,
		f64_v: std::f64::consts::PI,
		ch: '🦀',
		text: "hello 世界 🚀".into(),
		raw_bytes: (0u8..=255).collect(),
	};

	for opts in all_modes() {
		let bytes = to_bytes_with(&val, opts).unwrap();
		let back: Primitives = from_bytes(&bytes).unwrap();
		assert_eq!(back, val);
		assert_eq!(back.f32_v.to_bits(), (-0.0f32).to_bits());
	}
}

#[test]
fn columnar_trades_exercise_all_codecs_and_compress_massively() {
	let symbols = ["AAPL", "MSFT", "GOOG", "NVDA", "TSLA", "AMZN"];
	let tags_pool = ["urgent", "algo", "dark-pool", "retail", "hedge", "block"];
	let rows: Vec<TradeRow> = (0..500u64)
		.map(|i| TradeRow {
			id: 100_000 + i,
			channel_id: 42,
			symbol: symbols[(i as usize) % symbols.len()].to_owned(),
			url: format!("https://api.exchange.example/v2/trades/2026-12-06/{i:06}"),
			price: 150.0 + ((i % 40) as f64) * 0.25,
			qty: 10 + ((i % 5) as u32) * 5,
			ts_ms: 1_733_470_000_000 + (i as i64) * 1_000 + ((i % 3) as i64),
			is_maker: i % 10 == 0,
			note: if i % 25 == 0 {
				Some(format!("note-{i}"))
			} else {
				None
			},
			skipped_tag: if i % 50 == 0 {
				Some("vip".into())
			} else {
				None
			},
			event: match i % 5 {
				0 => RichEvent::Ping,
				1 => RichEvent::Click {
					x: (i as f32) * 0.5,
					y: 12.25,
					double: i % 2 == 0,
				},
				2 => RichEvent::Key(65 + (i as u32 % 26), false),
				3 => RichEvent::Message(symbols[(i as usize) % symbols.len()].to_owned()),
				_ => RichEvent::Nested(if i % 10 == 4 {
					Some(vec![1, 2, 3])
				} else {
					None
				}),
			},

			tags: vec![
				tags_pool[(i as usize) % tags_pool.len()].to_owned(),
				tags_pool[((i as usize) + 2) % tags_pool.len()].to_owned(),
			],
		})
		.collect();

	let wire_fast = to_bytes_with(&rows, Options::fast()).unwrap();
	let wire_lz4 = to_bytes_with(&rows, Options::lz4()).unwrap();

	assert_eq!(from_bytes::<Vec<TradeRow>>(&wire_fast).unwrap(), rows);
	assert_eq!(from_bytes::<Vec<TradeRow>>(&wire_lz4).unwrap(), rows);

	#[cfg(feature = "deflate")]
	{
		let wire_compact = to_bytes_with(&rows, Options::compact()).unwrap();
		assert_eq!(from_bytes::<Vec<TradeRow>>(&wire_compact).unwrap(), rows);
		assert!(wire_compact.len() <= wire_fast.len());
	}

	#[cfg(feature = "json")]
	{
		let json_bytes = serde_json::to_vec(&rows).unwrap();
		// Columnar wire (even uncompressed!) must be dramatically smaller than JSON.
		assert!(
			wire_fast.len() * 6 < json_bytes.len(),
			"expected >6x reduction over JSON, got wire={} vs json={}",
			wire_fast.len(),
			json_bytes.len()
		);
	}
}

#[test]
fn all_none_and_all_some_options_and_empty_vecs() {
	#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
	struct Sparse {
		id: u64,
		a: Option<String>,
		b: Option<i64>,
		c: Vec<u32>,
	}

	let rows: Vec<Sparse> = (0..100)
		.map(|i| Sparse {
			id: i,
			a: None,
			b: Some(i as i64 * 10),
			c: Vec::new(),
		})
		.collect();

	let wire = to_bytes(&rows).unwrap();
	let back: Vec<Sparse> = from_bytes(&wire).unwrap();
	assert_eq!(back, rows);

	// Empty top-level vec.
	let empty: Vec<Sparse> = Vec::new();
	let wire_empty = to_bytes(&empty).unwrap();
	assert_eq!(from_bytes::<Vec<Sparse>>(&wire_empty).unwrap(), empty);
}

#[test]
fn recursive_trees_and_recursive_enums_roundtrip() {
	let tree = TreeNode {
		id: 1,
		label: "root".into(),
		children: vec![
			TreeNode {
				id: 2,
				label: "left".into(),
				children: vec![],
			},
			TreeNode {
				id: 3,
				label: "right".into(),
				children: vec![TreeNode {
					id: 4,
					label: "leaf".into(),
					children: vec![],
				}],
			},
		],
	};
	let bytes = to_bytes(&tree).unwrap();
	assert_eq!(from_bytes::<TreeNode>(&bytes).unwrap(), tree);

	let exprs = vec![
		Expr::Lit(1),
		Expr::Neg(Box::new(Expr::Lit(42))),
		Expr::Add(
			Box::new(Expr::Lit(10)),
			Box::new(Expr::Add(Box::new(Expr::Lit(20)), Box::new(Expr::Lit(30)))),
		),
		Expr::Lit(-7),
		Expr::Neg(Box::new(Expr::Add(
			Box::new(Expr::Lit(3)),
			Box::new(Expr::Lit(4)),
		))),
	];
	let ebytes = to_bytes(&exprs).unwrap();
	assert_eq!(from_bytes::<Vec<Expr>>(&ebytes).unwrap(), exprs);
}

#[test]
fn maps_tuples_results_and_serde_enum_tags() {
	let mut map: BTreeMap<u64, (String, Result<i32, String>)> = BTreeMap::new();

	for i in 0..20u64 {
		let res = if i % 3 == 0 {
			Err(format!("err-{i}"))
		} else {
			Ok(i as i32 * 7)
		};

		map.insert(1000 + i, (format!("k-{i}"), res));
	}

	let bytes = to_bytes(&map).unwrap();

	let back: BTreeMap<u64, (String, Result<i32, String>)> = from_bytes(&bytes).unwrap();
	assert_eq!(back, map);

	let tagged = vec![
		InternalTagged::Created {
			id: 1,
			name: "alpha".into(),
		},
		InternalTagged::Deleted { id: 2 },
		InternalTagged::Created {
			id: 3,
			name: "beta".into(),
		},
		InternalTagged::Deleted { id: 4 },
		InternalTagged::Created {
			id: 5,
			name: "gamma".into(),
		},
	];
	let tbytes = to_bytes(&tagged).unwrap();
	assert_eq!(from_bytes::<Vec<InternalTagged>>(&tbytes).unwrap(), tagged);

	let untagged = vec![
		UntaggedVal::Int(1),
		UntaggedVal::Text("hello".into()),
		UntaggedVal::List(vec![10, 20, 30]),
		UntaggedVal::Int(-99),
	];
	let ubytes = to_bytes(&untagged).unwrap();
	assert_eq!(from_bytes::<Vec<UntaggedVal>>(&ubytes).unwrap(), untagged);

	#[cfg(feature = "json")]
	{
		let dyn_json = serde_json::json!({
			"ok": true,
			"items": [1, "two", null, {"nested": [3.5, false]}],
			"count": 42
		});
		let dbytes = to_bytes(&dyn_json).unwrap();
		let back_json: serde_json::Value = from_bytes(&dbytes).unwrap();
		assert_eq!(back_json, dyn_json);
	}
}

#[test]
fn compiled_mode_and_schema_cache_shrink_tiny_rpcs() {
	#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
	struct GetNote {
		id: u64,
	}

	#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
	struct OtherMsg {
		label: String,
		values: Vec<i64>,
	}

	let req = GetNote { id: 42 };
	let (compiled, schema) = to_bytes_compiled(&req, Options::fast()).unwrap();
	// 2-byte header + 1-byte varint `42` = 3 bytes total (vs `{"id":42}` = 9 bytes)!
	assert_eq!(compiled.len(), 3, "compiled tiny RPC should be 3 bytes");
	let back: GetNote =
		from_bytes_with(&compiled, Some(&schema), &Limits::default(), false).unwrap();
	assert_eq!(back, req);

	// SchemaCache sends schema once on frame 1, omits it on frames 2..N,
	// and handles multiple interleaved schemas + LZ4 frames cleanly.
	let mut tx_cache = SchemaCache::new();
	let mut rx_cache = SchemaCache::new();
	assert!(tx_cache.is_empty());

	let f1 = tx_cache
		.encode(&GetNote { id: 1 }, Options::fast())
		.unwrap();
	let f2 = tx_cache
		.encode(&GetNote { id: 2 }, Options::fast())
		.unwrap();
	let other = OtherMsg {
		label: "stream".into(),
		values: (0..200).collect(),
	};
	let f3 = tx_cache.encode(&other, Options::lz4()).unwrap();
	let f4 = tx_cache.encode(&other, Options::lz4()).unwrap();

	assert_eq!(tx_cache.len(), 2);
	assert!(f2.len() < f1.len());
	assert!(f4.len() <= f3.len());

	// Decoding warm frame on an empty receiver fails with MissingExternalSchema.
	let mut empty_rx = SchemaCache::new();
	assert!(matches!(
		empty_rx.decode::<GetNote>(&f2, &Limits::default(), false),
		Err(Error::MissingExternalSchema)
	));

	assert_eq!(
		rx_cache
			.decode::<GetNote>(&f1, &Limits::default(), false)
			.unwrap(),
		GetNote { id: 1 }
	);
	assert_eq!(
		rx_cache
			.decode::<GetNote>(&f2, &Limits::default(), false)
			.unwrap(),
		GetNote { id: 2 }
	);
	assert_eq!(
		rx_cache
			.decode::<OtherMsg>(&f3, &Limits::default(), false)
			.unwrap(),
		other
	);
	assert_eq!(
		rx_cache
			.decode::<OtherMsg>(&f4, &Limits::default(), false)
			.unwrap(),
		other
	);
	assert_eq!(rx_cache.len(), 2);

	// Mismatched hash must be rejected cleanly.
	let (hashed, _) = to_bytes_compiled(&req, Options::fast().with_schema_hash(true)).unwrap();
	let mut wrong_schema = schema;
	wrong_schema.fingerprint ^= 1;
	let err = from_bytes_with::<GetNote>(&hashed, Some(&wrong_schema), &Limits::default(), false)
		.unwrap_err();
	assert!(matches!(err, Error::SchemaMismatch { .. }));
}

#[test]
fn forward_and_backward_schema_evolution_in_self_describing_and_columnar_mode() {
	#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
	struct UserV1 {
		id: u64,
		name: String,
	}

	#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
	struct UserV2 {
		id: u64,
		name: String,
		#[serde(default)]
		avatar: Option<String>,
		#[serde(default)]
		verified: bool,
	}

	let v2_rows: Vec<UserV2> = (0..10)
		.map(|i| UserV2 {
			id: i,
			name: format!("user-{i}"),
			avatar: Some(format!("https://cdn.example/{i}.png")),
			verified: i % 2 == 0,
		})
		.collect();

	// Forward compat: V1 client decodes V2 server response without crashing.
	let v2_bytes = to_bytes(&v2_rows).unwrap();
	let as_v1: Vec<UserV1> = from_bytes(&v2_bytes).unwrap();
	assert_eq!(as_v1.len(), 10);
	assert_eq!(as_v1[3].name, "user-3");

	// Backward compat: V2 server decodes V1 client payload, defaulting new fields.
	let v1_bytes = to_bytes(&as_v1).unwrap();
	let as_v2: Vec<UserV2> = from_bytes(&v1_bytes).unwrap();
	assert_eq!(as_v2.len(), 10);
	assert_eq!(as_v2[3].avatar, None);
	assert!(!as_v2[3].verified);

	// Zero-schema DevTools inspection via `to_json_value`.
	#[cfg(feature = "json")]
	{
		let inspected = to_json_value(&v2_bytes).unwrap();
		assert_eq!(inspected[3]["name"], "user-3");
		assert_eq!(inspected[3]["verified"], false);
	}
}

#[test]
fn float_special_values_and_bit_exact_roundtrip() {
	let f64s = vec![
		0.0_f64,
		-0.0,
		1.0,
		-1.0,
		0.1,
		0.2,
		0.3,
		f64::from_bits(1), // smallest positive subnormal
		f64::MIN_POSITIVE,
		f64::MAX,
		f64::MIN,
		f64::INFINITY,
		f64::NEG_INFINITY,
		f64::NAN,
		12_345.678_901_234_56,
	];
	let bytes = to_bytes(&f64s).unwrap();
	let back: Vec<f64> = from_bytes(&bytes).unwrap();
	assert_eq!(back.len(), f64s.len());

	for (a, b) in f64s.iter().zip(back.iter()) {
		assert_eq!(a.to_bits(), b.to_bits());
	}

	// Integer-valued floats (scale == 0 fast path) + negative zero must preserve sign bit!
	let int_f64s: Vec<f64> = (0..100).map(|i| f64::from(i) - 50.0).collect();
	let back_int: Vec<f64> = from_bytes(&to_bytes(&int_f64s).unwrap()).unwrap();
	assert_eq!(back_int, int_f64s);

	let mut with_neg_zero = int_f64s.clone();
	with_neg_zero[50] = -0.0;
	let back_nz: Vec<f64> = from_bytes(&to_bytes(&with_neg_zero).unwrap()).unwrap();
	assert_eq!(back_nz[50].to_bits(), (-0.0_f64).to_bits());

	let int_f32s: Vec<f32> = (0..100).map(|i| (i as f32) - 50.0).collect();
	let back_f32_int: Vec<f32> = from_bytes(&to_bytes(&int_f32s).unwrap()).unwrap();
	assert_eq!(back_f32_int, int_f32s);

	let mut f32_nz = int_f32s;
	f32_nz[50] = -0.0_f32;
	let back_f32_nz: Vec<f32> = from_bytes(&to_bytes(&f32_nz).unwrap()).unwrap();
	assert_eq!(back_f32_nz[50].to_bits(), (-0.0_f32).to_bits());

	// Smooth sensor floats (triggers XOR_BYTE or SCALED_INT).
	let smooth: Vec<f32> = (0..200).map(|i| 98.6 + (i as f32 * 0.01).sin()).collect();
	let sbytes = to_bytes(&smooth).unwrap();
	let sback: Vec<f32> = from_bytes(&sbytes).unwrap();

	for (a, b) in smooth.iter().zip(sback.iter()) {
		assert_eq!(a.to_bits(), b.to_bits());
	}

	// Low-cardinality high-precision floats (exercises float DICT + DictIndex growth).
	let dict_f64: Vec<f64> = (0..1000)
		.map(|i| std::f64::consts::PI * (f64::from(i % 150) + 1.000_000_007))
		.collect();
	let df_back: Vec<f64> = from_bytes(&to_bytes(&dict_f64).unwrap()).unwrap();

	for (a, b) in dict_f64.iter().zip(df_back.iter()) {
		assert_eq!(a.to_bits(), b.to_bits());
	}

	let dict_f32: Vec<f32> = (0..1000)
		.map(|i| std::f32::consts::PI * ((i % 150) as f32 + 1.000_07))
		.collect();
	let df32_back: Vec<f32> = from_bytes(&to_bytes(&dict_f32).unwrap()).unwrap();

	for (a, b) in dict_f32.iter().zip(df32_back.iter()) {
		assert_eq!(a.to_bits(), b.to_bits());
	}

	let _ = (Compression::None, HashMap::<String, u32>::new());
}

#[test]
fn integer_codecs_extremes_and_dict_growth() {
	// Exercise every integer codec path: CONST, RLE, BITPACK, DELTA, DELTA_BITPACK, DICT, RAW_VARINT.
	let u64_cases: Vec<Vec<u64>> = vec![
		vec![42; 200],                                               // CONST
		(0..200u64).map(|i| (i / 25) * 100_000).collect(),           // RLE
		(0..200u64).map(|i| 1_000_000 + (i * 13) % 31).collect(),    // BITPACK
		(0..200u64).map(|i| 10_000_000 + i * 7 + (i % 3)).collect(), // DELTA_BITPACK
		(0..1000u64)
			.map(|i| ((i % 200) + 1) * 1_000_000_007)
			.collect(), // DICT (>200 distinct)
		vec![
			0,
			u64::MAX,
			1,
			u64::MAX - 1,
			u64::MAX / 2,
			0,
			u64::MAX,
			123_456_789,
		], // overflow/RAW
	];

	for case in &u64_cases {
		let wire = to_bytes(case).unwrap();
		assert_eq!(&from_bytes::<Vec<u64>>(&wire).unwrap(), case);
	}

	let i64_cases: Vec<Vec<i64>> = vec![
		vec![-99; 200],                                               // CONST
		(0..200i64).map(|i| (i / 20) * -50_000).collect(),            // RLE
		(0..200i64).map(|i| -500 + (i * 17) % 63).collect(),          // BITPACK
		(0..200i64).map(|i| -1_000_000 + i * 11 - (i % 4)).collect(), // DELTA_BITPACK
		(0..1000i64)
			.map(|i| ((i % 200) - 100) * 1_000_000_009)
			.collect(), // DICT (>200 distinct)
		vec![
			i64::MIN,
			i64::MAX,
			0,
			-1,
			1,
			i64::MIN + 1,
			i64::MAX - 1,
			i64::MIN,
		], // overflow/RAW
	];

	for case in &i64_cases {
		let wire = to_bytes(case).unwrap();
		assert_eq!(&from_bytes::<Vec<i64>>(&wire).unwrap(), case);
	}

	let u128s = vec![0u128, 1, u128::from(u64::MAX) + 1, u128::MAX];
	assert_eq!(
		from_bytes::<Vec<u128>>(&to_bytes(&u128s).unwrap()).unwrap(),
		u128s
	);
	let i128s = vec![i128::MIN, -1, 0, 1, i128::MAX];
	assert_eq!(
		from_bytes::<Vec<i128>>(&to_bytes(&i128s).unwrap()).unwrap(),
		i128s
	);
}

#[test]
fn string_dict_growth_and_multibyte_utf8_prefix_compression() {
	// >150 distinct strings repeated 1000 times exercises DictIndex growth + DICT+PREFIX.
	let repeated: Vec<String> = (0..1000)
		.map(|i| format!("https://cdn.example.com/assets/v2/region-{:03}", i % 160))
		.collect();
	let wire_dict = to_bytes(&repeated).unwrap();
	assert_eq!(from_bytes::<Vec<String>>(&wire_dict).unwrap(), repeated);

	// Multibyte UTF-8 strings sharing byte prefixes that cut inside a 4-byte emoji / 3-byte CJK char.
	let utf8_prefixed: Vec<String> = (0..64)
		.map(|i| {
			format!(
				"日本語プレフィックス🦀テスト/{i:04}/🚀{}",
				['α', 'β', 'γ', 'δ'][i % 4]
			)
		})
		.collect();
	let wire_utf8 = to_bytes(&utf8_prefixed).unwrap();
	assert_eq!(
		from_bytes::<Vec<String>>(&wire_utf8).unwrap(),
		utf8_prefixed
	);

	// Bytes + FixedBytes columns with CONST, DICT, and RAW.
	let blobs: Vec<Vec<u8>> = (0..200)
		.map(|i| vec![(i % 20) as u8; 16 + (i % 4)])
		.collect();
	assert_eq!(
		from_bytes::<Vec<Vec<u8>>>(&to_bytes(&blobs).unwrap()).unwrap(),
		blobs
	);

	let uuids: Vec<[u8; 16]> = (0..200).map(|i| [(i % 25) as u8; 16]).collect();
	assert_eq!(
		from_bytes::<Vec<[u8; 16]>>(&to_bytes(&uuids).unwrap()).unwrap(),
		uuids
	);
}

#[cfg(feature = "json")]
#[test]
fn columnar_from_json_value_roundtrip_and_typed_interop() {
	let payload = serde_json::json!({
		"readings": (0..200).map(|i| serde_json::json!({
			"ts_ms": 1_730_000_000_000_i64 + i * 250,
			"device": format!("watch-{}", i % 4),
			"metric": if i % 2 == 0 { "heart_rate" } else { "spo2" },
			"value": if i % 5 == 0 { serde_json::json!(72) } else { serde_json::json!(72.5 + (i % 7) as f64 * 0.25) },
			"note": if i % 10 == 0 { serde_json::Value::Null } else { serde_json::json!(format!("ok-{}", i % 3)) },
			"valid": i % 19 != 0
		})).collect::<Vec<_>>()
	});

	let json_bytes = serde_json::to_vec(&payload).unwrap();
	let wire_fast = leptoskit_wire::from_json_value(&payload, Options::fast()).unwrap();
	let wire_lz4 = leptoskit_wire::from_json_value(&payload, Options::lz4()).unwrap();

	// True columnar Struct-of-Arrays from untyped JSON must crush JSON size (>10x uncompressed).
	assert!(
		wire_fast.len() * 10 < json_bytes.len(),
		"expected >10x raw reduction from columnar JSON encoding, got {} vs {}",
		wire_fast.len(),
		json_bytes.len()
	);
	assert!(wire_lz4.len() < wire_fast.len());

	let back_fast = to_json_value(&wire_fast).unwrap();
	let back_lz4 = to_json_value(&wire_lz4).unwrap();
	assert_eq!(back_fast["readings"].as_array().unwrap().len(), 200);
	assert_eq!(back_lz4["readings"].as_array().unwrap().len(), 200);
	assert_eq!(back_fast["readings"][0]["note"], serde_json::Value::Null);
	assert_eq!(back_fast["readings"][1]["note"], "ok-1");
	assert_eq!(back_fast["readings"][0]["value"].as_f64().unwrap(), 72.0);
	assert_eq!(back_fast["readings"][1]["value"].as_f64().unwrap(), 72.75);

	// Typed Rust struct can deserialize directly from the JSON-originated LKW frame!
	#[derive(Debug, Deserialize)]
	struct Reading {
		ts_ms: i64,
		device: String,
		metric: String,
		value: f64,
		note: Option<String>,
		valid: bool,
	}
	#[derive(Debug, Deserialize)]
	struct Batch {
		readings: Vec<Reading>,
	}
	let typed: Batch = from_bytes(&wire_lz4).unwrap();
	assert_eq!(typed.readings.len(), 200);
	assert_eq!(typed.readings[0].ts_ms, 1_730_000_000_000);
	assert_eq!(typed.readings[0].device, "watch-0");
	assert_eq!(typed.readings[0].metric, "heart_rate");
	assert_eq!(typed.readings[0].value, 72.0);
	assert_eq!(typed.readings[1].value, 72.75);
	assert_eq!(typed.readings[0].note, None);

	assert_eq!(typed.readings[1].note.as_deref(), Some("ok-1"));
	assert!(!typed.readings[0].valid);
	assert!(typed.readings[1].valid);
}

#[test]
fn enum_variant_newtype_tuple_and_struct_interop() {
	#[derive(Debug, PartialEq, Serialize, Deserialize)]
	enum NativeEnum {
		Ping,
		Click { x: i32, y: i32 },
		Range(u32, u32),
	}

	#[derive(Debug, PartialEq, Serialize, Deserialize)]
	struct ClickBody {
		x: i32,
		y: i32,
	}

	#[derive(Debug, PartialEq, Serialize, Deserialize)]
	enum SchemaSdkEnum {
		Ping,
		Click(ClickBody),
		Range((u32, u32)),
	}

	let native_rows = vec![
		NativeEnum::Ping,
		NativeEnum::Click { x: -10, y: 20 },
		NativeEnum::Range(1, 11),
		NativeEnum::Ping,
		NativeEnum::Click { x: 30, y: 40 },
		NativeEnum::Range(2, 12),
		NativeEnum::Range(3, 13),
		NativeEnum::Click { x: 50, y: 60 },
	];
	let sdk_rows = vec![
		SchemaSdkEnum::Ping,
		SchemaSdkEnum::Click(ClickBody { x: -10, y: 20 }),
		SchemaSdkEnum::Range((1, 11)),
		SchemaSdkEnum::Ping,
		SchemaSdkEnum::Click(ClickBody { x: 30, y: 40 }),
		SchemaSdkEnum::Range((2, 12)),
		SchemaSdkEnum::Range((3, 13)),
		SchemaSdkEnum::Click(ClickBody { x: 50, y: 60 }),
	];

	// 1. Direct row mode (both directions: Native -> SDK and SDK -> Native).
	for (native, sdk) in native_rows.iter().zip(sdk_rows.iter()) {
		let nb = to_bytes(native).unwrap();
		assert_eq!(&from_bytes::<SchemaSdkEnum>(&nb).unwrap(), sdk);
		let sb = to_bytes(sdk).unwrap();
		assert_eq!(&from_bytes::<NativeEnum>(&sb).unwrap(), native);
	}

	// 2. Columnar Vec mode (>= COLUMNAR_THRESHOLD, both directions).
	let native_col = to_bytes(&native_rows).unwrap();
	assert_eq!(
		from_bytes::<Vec<SchemaSdkEnum>>(&native_col).unwrap(),
		sdk_rows
	);
	let sdk_col = to_bytes(&sdk_rows).unwrap();
	assert_eq!(
		from_bytes::<Vec<NativeEnum>>(&sdk_col).unwrap(),
		native_rows
	);
}

#[test]
fn schema_cache_default_capacity_clamping_and_clear() {
	#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
	struct Msg {
		id: u64,
	}

	assert_eq!(DEFAULT_SCHEMA_CACHE_ENTRIES, 512);
	assert_eq!(SchemaCache::DEFAULT_MAX_ENTRIES, 512);
	assert_eq!(SchemaCache::new().max_entries(), 512);
	assert_eq!(SchemaCache::default().max_entries(), 512);
	assert_eq!(SchemaCache::with_max_entries(0).max_entries(), 1);

	let mut cache = SchemaCache::with_max_entries(4);
	let f1 = cache.encode(&Msg { id: 1 }, Options::fast()).unwrap();
	let f2 = cache.encode(&Msg { id: 2 }, Options::fast()).unwrap();
	assert_eq!(cache.len(), 1);
	assert!(f2.len() < f1.len());

	cache.clear();
	assert!(cache.is_empty());
	assert_eq!(cache.len(), 0);
	assert_eq!(cache.max_entries(), 4);

	// After clear, the next encode re-emits a self-describing frame that a fresh receiver can decode.
	let f3 = cache.encode(&Msg { id: 3 }, Options::fast()).unwrap();
	assert_eq!(f3.len(), f1.len());
	let mut fresh_rx = SchemaCache::new();
	assert_eq!(
		fresh_rx
			.decode::<Msg>(&f3, &Limits::default(), false)
			.unwrap(),
		Msg { id: 3 }
	);
}

#[test]
fn schema_cache_bounded_lru_eviction_and_resync() {
	#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
	struct Alpha {
		a: u64,
	}

	#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
	struct Beta {
		b: String,
	}

	#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
	struct Gamma {
		c: bool,
		d: i32,
	}

	let limits = Limits::default();
	let mut tx = SchemaCache::with_max_entries(2);
	let mut rx = SchemaCache::with_max_entries(2);

	// 1. Insert Alpha and Beta: both caches hold [Alpha, Beta].
	let a1 = tx.encode(&Alpha { a: 1 }, Options::fast()).unwrap();
	let b1 = tx
		.encode(&Beta { b: "one".into() }, Options::fast())
		.unwrap();
	assert_eq!(tx.len(), 2);
	assert_eq!(
		rx.decode::<Alpha>(&a1, &limits, false).unwrap(),
		Alpha { a: 1 }
	);
	assert_eq!(
		rx.decode::<Beta>(&b1, &limits, false).unwrap(),
		Beta { b: "one".into() }
	);
	assert_eq!(rx.len(), 2);

	// 2. Touch Alpha so Beta becomes least-recently-used: order is now [Beta, Alpha].
	let a2 = tx.encode(&Alpha { a: 2 }, Options::fast()).unwrap();
	assert!(a2.len() < a1.len());
	assert_eq!(
		rx.decode::<Alpha>(&a2, &limits, false).unwrap(),
		Alpha { a: 2 }
	);
	assert_eq!(tx.len(), 2);
	assert_eq!(rx.len(), 2);

	// 3. Encode Gamma: both caches evict Beta and retain [Alpha, Gamma].
	let g1 = tx
		.encode(&Gamma { c: true, d: -7 }, Options::fast())
		.unwrap();
	assert_eq!(tx.len(), 2);
	assert_eq!(
		rx.decode::<Gamma>(&g1, &limits, false).unwrap(),
		Gamma { c: true, d: -7 }
	);
	assert_eq!(rx.len(), 2);

	// 4. Alpha is still cached (compact frame), fails on an empty cache, succeeds on rx.
	let a3 = tx.encode(&Alpha { a: 3 }, Options::fast()).unwrap();
	assert!(a3.len() < a1.len());
	let mut empty_rx = SchemaCache::with_max_entries(2);
	assert!(matches!(
		empty_rx.decode::<Alpha>(&a3, &limits, false),
		Err(Error::MissingExternalSchema)
	));
	assert_eq!(
		rx.decode::<Alpha>(&a3, &limits, false).unwrap(),
		Alpha { a: 3 }
	);

	// 5. Beta was evicted, so encode automatically re-emits it as self-describing;
	//    both rx (capacity 2) and a brand-new receiver decode it cleanly.
	let b2 = tx
		.encode(&Beta { b: "two".into() }, Options::fast())
		.unwrap();
	assert_eq!(b2.len(), b1.len());
	assert_eq!(tx.len(), 2);
	assert_eq!(
		rx.decode::<Beta>(&b2, &limits, false).unwrap(),
		Beta { b: "two".into() }
	);
	assert_eq!(rx.len(), 2);
	assert_eq!(
		empty_rx.decode::<Beta>(&b2, &limits, false).unwrap(),
		Beta { b: "two".into() }
	);
}

#[test]
fn schema_cache_capacity_one_alternating_schemas() {
	#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
	struct Alpha {
		a: u64,
	}

	#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
	struct Beta {
		b: String,
	}

	let limits = Limits::default();
	let mut tx1 = SchemaCache::with_max_entries(1);
	let mut rx1 = SchemaCache::with_max_entries(1);
	for i in 0..4u64 {
		let fa = tx1.encode(&Alpha { a: i }, Options::fast()).unwrap();
		assert_eq!(tx1.len(), 1);
		assert_eq!(
			rx1.decode::<Alpha>(&fa, &limits, false).unwrap(),
			Alpha { a: i }
		);
		assert_eq!(rx1.len(), 1);

		let fb = tx1
			.encode(
				&Beta {
					b: format!("msg-{i}"),
				},
				Options::fast(),
			)
			.unwrap();
		assert_eq!(tx1.len(), 1);
		assert_eq!(
			rx1.decode::<Beta>(&fb, &limits, false).unwrap(),
			Beta {
				b: format!("msg-{i}"),
			}
		);
		assert_eq!(rx1.len(), 1);
	}
}

#[test]
fn schema_cache_insert_enforces_bound_and_recency() {
	#[derive(Serialize, Deserialize)]
	struct S1 {
		x: u32,
	}
	#[derive(Serialize, Deserialize)]
	struct S2 {
		y: String,
	}
	#[derive(Serialize, Deserialize)]
	struct S3 {
		z: f64,
	}

	let s1 = extract_schema(&S1 { x: 1 }, false).unwrap();
	let s2 = extract_schema(&S2 { y: "a".into() }, false).unwrap();
	let s3 = extract_schema(&S3 { z: 1.5 }, false).unwrap();

	let mut cache = SchemaCache::with_max_entries(2);
	cache.insert(s1.clone());
	cache.insert(s2);
	assert_eq!(cache.len(), 2);

	// Re-inserting s1 refreshes its recency, so inserting s3 evicts s2 instead of s1.
	cache.insert(s1);
	cache.insert(s3);
	assert_eq!(cache.len(), 2);

	// Encoding S1 must hit the cache (compact frame -> fails on empty receiver),
	// whereas encoding S2 must miss and emit a self-describing frame.
	let f_s1 = cache.encode(&S1 { x: 9 }, Options::fast()).unwrap();
	let f_s2 = cache
		.encode(&S2 { y: "b".into() }, Options::fast())
		.unwrap();
	assert_eq!(cache.len(), 2);

	let mut empty = SchemaCache::new();
	assert!(matches!(
		empty.decode::<S1>(&f_s1, &Limits::default(), false),
		Err(Error::MissingExternalSchema)
	));
	let decoded_s2: S2 = empty.decode(&f_s2, &Limits::default(), false).unwrap();
	assert_eq!(decoded_s2.y, "b");
}

#[cfg(feature = "json")]
#[test]
fn serde_json_value_and_internally_tagged_flatten_roundtrip() {
	#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
	struct Meta {
		seq: u64,
		note: Option<String>,
	}

	#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
	#[serde(tag = "type", rename_all = "snake_case")]
	enum LiveEnvelope {
		Ping,
		Patch {
			channel: String,
			payload: serde_json::Value,
			bytes: Vec<u8>,
		},
		Batch {
			items: Vec<Meta>,
		},
		Wrapped(Meta),
	}

	#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
	struct FlattenedMsg {
		id: u64,
		#[serde(flatten)]
		meta: Meta,
		#[serde(flatten)]
		extra: BTreeMap<String, serde_json::Value>,
	}

	let limits = Limits::default();
	let mut tx = SchemaCache::with_max_entries(4);
	let mut rx = SchemaCache::with_max_entries(4);

	let json_values = vec![
		serde_json::Value::Null,
		serde_json::json!(true),
		serde_json::json!(-42),
		serde_json::json!(3.25),
		serde_json::json!("hello"),
		serde_json::json!([]),
		serde_json::json!([1]),
		serde_json::json!([1, "two", null, {"k": [true, 2.5]}]),
		serde_json::json!({}),
		serde_json::json!({"only": 1}),
		serde_json::json!({"a": 1, "b": "two", "c": null, "d": {"nested": [1, 2, 3, 4]}}),
	];

	for val in &json_values {
		let direct = to_bytes_with(val, Options::fast()).unwrap();
		let back: serde_json::Value = from_bytes_with(&direct, None, &limits, false).unwrap();
		assert_eq!(&back, val);

		let cached = tx.encode(val, Options::fast()).unwrap();
		let back_cached: serde_json::Value = rx.decode(&cached, &limits, false).unwrap();
		assert_eq!(&back_cached, val);
	}

	let envelopes = vec![
		LiveEnvelope::Ping,
		LiveEnvelope::Patch {
			channel: "todos".into(),
			payload: serde_json::json!({"op": "replace", "items": [1, 2, 3, 4]}),
			bytes: vec![1, 2, 3, 4, 5],
		},
		LiveEnvelope::Batch {
			items: (0..6)
				.map(|seq| Meta {
					seq,
					note: (seq % 2 == 0).then(|| format!("n-{seq}")),
				})
				.collect(),
		},
		LiveEnvelope::Wrapped(Meta {
			seq: 99,
			note: None,
		}),
	];

	for env in &envelopes {
		let direct = to_bytes_with(env, Options::fast()).unwrap();
		let back: LiveEnvelope = from_bytes_with(&direct, None, &limits, false).unwrap();
		assert_eq!(&back, env);

		let cached = tx.encode(env, Options::fast()).unwrap();
		let back_cached: LiveEnvelope = rx.decode(&cached, &limits, false).unwrap();
		assert_eq!(&back_cached, env);
	}

	let mut extra = BTreeMap::new();
	extra.insert("tag".into(), serde_json::json!("v1"));
	extra.insert("count".into(), serde_json::json!(7));
	let flattened = FlattenedMsg {
		id: 12,
		meta: Meta {
			seq: 34,
			note: Some("ok".into()),
		},
		extra,
	};
	let flat_direct = to_bytes_with(&flattened, Options::fast()).unwrap();
	let flat_back: FlattenedMsg = from_bytes_with(&flat_direct, None, &limits, false).unwrap();
	assert_eq!(flat_back, flattened);

	let flat_cached = tx.encode(&flattened, Options::fast()).unwrap();
	let flat_cached_back: FlattenedMsg = rx.decode(&flat_cached, &limits, false).unwrap();
	assert_eq!(flat_cached_back, flattened);

	let col_vals: Vec<serde_json::Value> = (0..10)
		.map(|i| serde_json::json!({"i": i, "s": format!("v-{i}"), "even": i % 2 == 0}))
		.collect();
	let col_bytes = tx.encode(&col_vals, Options::fast()).unwrap();
	let col_back: Vec<serde_json::Value> = rx.decode(&col_bytes, &limits, false).unwrap();
	assert_eq!(col_back, col_vals);

	assert!(tx.len() <= 4);
	assert!(rx.len() <= 4);
}

#[test]
fn schema_cache_json_value_omits_repeated_schema_and_recovers_after_eviction() {
	let limits = Limits::default();
	let mut tx = SchemaCache::with_max_entries(2);
	let mut rx = SchemaCache::with_max_entries(2);

	let make_delta = |offset: usize, chunk: &str| {
		serde_json::json!({
			"type": "transition",
			"version": offset,
			"updates": [{
				"id": 1,
				"patch": {
					"remove": [],
					"upsert": [],
					"modify": [{
						"id": "msg-1",
						"text": [{
							"field": "body",
							"offset": offset,
							"chunk": chunk
						}]
					}]
				}
			}]
		})
	};

	let first_val = make_delta(0, "hello world ");
	let second_val = make_delta(12, "next token! ");

	let f1 = tx.encode_json_value(&first_val, Options::lz4()).unwrap();
	let f2 = tx.encode_json_value(&second_val, Options::lz4()).unwrap();

	assert!(
		f2.len() < f1.len() / 2,
		"cached schema-ref JSON frame ({} B) should be less than half of first self-describing frame ({} B)",
		f2.len(),
		f1.len()
	);

	assert_eq!(rx.decode_json_value(&f1, &limits).unwrap(), first_val);
	assert_eq!(rx.decode_json_value(&f2, &limits).unwrap(), second_val);

	// Evict the delta schema with two distinct schemas, then re-send delta: tx must re-emit self-describing.
	let other_a = serde_json::json!({"alpha": 1, "flag": true});
	let other_b = serde_json::json!({"beta": "two", "items": [{"k": 1}, {"k": 2}]});
	let fa = tx.encode_json_value(&other_a, Options::lz4()).unwrap();
	let fb = tx.encode_json_value(&other_b, Options::lz4()).unwrap();
	assert_eq!(rx.decode_json_value(&fa, &limits).unwrap(), other_a);
	assert_eq!(rx.decode_json_value(&fb, &limits).unwrap(), other_b);

	let third_val = make_delta(24, "after eviction");
	let f3 = tx.encode_json_value(&third_val, Options::lz4()).unwrap();
	assert_eq!(rx.decode_json_value(&f3, &limits).unwrap(), third_val);
	assert_eq!(tx.len(), 2);
	assert_eq!(rx.len(), 2);
}
