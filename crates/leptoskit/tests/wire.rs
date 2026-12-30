//! `leptoskit::wire` re-exports `leptoskit_wire` directly behind the `wire`
//! feature (also enabled by `rpc`).

#![cfg(feature = "wire")]

#[test]
fn wire_round_trips_and_decodes_json_through_the_facade() {
	let rows = vec![
		("alpha".to_owned(), 1_i64),
		("beta".to_owned(), 2_i64),
		("gamma".to_owned(), 3_i64),
		("delta".to_owned(), 4_i64),
	];
	let encoded = leptoskit::wire::to_bytes(&rows).expect("encode wire frame");
	let decoded: Vec<(String, i64)> =
		leptoskit::wire::from_bytes(&encoded).expect("decode wire frame");
	assert_eq!(decoded, rows);

	let json = leptoskit::wire::to_json_value(&encoded).expect("decode wire frame as json");
	let text = json.to_string();
	assert!(text.contains("alpha"), "{text}");
	assert!(text.contains("delta"), "{text}");
}
