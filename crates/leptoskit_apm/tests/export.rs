#![cfg(feature = "server")]
use leptoskit_apm::*;

#[test]
fn otlp_histograms_export_completed_delta_windows_with_standard_json_encoding() {
	let analytics = Analytics::new(
		Resource {
			service: "notes".into(),
			environment: "test".into(),
			release: "v1".into(),
			instance: "one".into(),
		},
		Limits::default(),
		|| 120,
	)
	.unwrap();
	analytics.record(
		SeriesKey {
			source: Source::Backend,
			signal: Signal::Http,
			operation: "/notes/{id}".into(),
			outcome: Outcome::Ok,
		},
		50.0,
		None,
	);
	let mut snapshot = analytics.snapshot();
	let pending = export::otlp_metrics(&snapshot, 0);
	assert_eq!(
		pending["resourceMetrics"][0]["scopeMetrics"][0]["metrics"][0]["histogram"]["dataPoints"],
		serde_json::json!([])
	);
	snapshot.observed_unix_seconds = 180;
	let payload = export::otlp_metrics(&snapshot, 0);
	let histogram = &payload["resourceMetrics"][0]["scopeMetrics"][0]["metrics"][0]["histogram"];

	assert_eq!(histogram["aggregationTemporality"], 1);
	assert_eq!(histogram["dataPoints"][0]["count"], "1");
	assert_eq!(
		histogram["dataPoints"][0]["startTimeUnixNano"],
		"120000000000"
	);
	assert_eq!(histogram["dataPoints"][0]["timeUnixNano"], "180000000000");
	assert_eq!(
		histogram["dataPoints"][0]["bucketCounts"]
			.as_array()
			.unwrap()
			.len(),
		12
	);
	assert_eq!(
		histogram["dataPoints"][0]["explicitBounds"]
			.as_array()
			.unwrap()
			.len(),
		11
	);
	assert_eq!(histogram["dataPoints"][0]["sum"], 50.0);
	let again = export::otlp_metrics(&snapshot, 180);

	assert_eq!(
		again["resourceMetrics"][0]["scopeMetrics"][0]["metrics"][0]["histogram"]["dataPoints"],
		serde_json::json!([])
	);
}

fn test_analytics() -> Analytics {
	Analytics::new(
		Resource {
			service: "notes".into(),
			environment: "test".into(),
			release: "v1".into(),
			instance: "one".into(),
		},
		Limits::default(),
		|| 120,
	)
	.unwrap()
}

#[test]
fn otlp_metrics_emits_only_operation_duration_when_network_is_absent() {
	let analytics = test_analytics();
	let snapshot = analytics.snapshot();
	assert!(snapshot.network.is_none());

	let payload = export::otlp_metrics(&snapshot, 0);
	let metrics = payload["resourceMetrics"][0]["scopeMetrics"][0]["metrics"]
		.as_array()
		.unwrap();
	assert_eq!(metrics.len(), 1);
	assert_eq!(metrics[0]["name"], "leptoskit.operation.duration");
}

#[test]
fn otlp_metrics_preserves_metrics_zero_and_appends_zero_pii_network_metrics() {
	let analytics = test_analytics();
	analytics.record(
		SeriesKey {
			source: Source::Backend,
			signal: Signal::Http,
			operation: "/notes/{id}".into(),
			outcome: Outcome::Ok,
		},
		25.0,
		None,
	);
	analytics.record_wire_transfer(300, 500, 2000);
	analytics.record_route_failover();
	analytics.record_route_upgrade();
	analytics.record_route_upgrade();
	analytics.record_offline_queue_depth(9);
	analytics.record_offline_queue_depth(2);

	let mut snapshot = analytics.snapshot();
	snapshot.observed_unix_seconds = 180;
	let payload = export::otlp_metrics(&snapshot, 0);
	let metrics = payload["resourceMetrics"][0]["scopeMetrics"][0]["metrics"]
		.as_array()
		.unwrap();

	assert_eq!(metrics[0]["name"], "leptoskit.operation.duration");
	assert_eq!(metrics[0]["histogram"]["aggregationTemporality"], 1);
	assert_eq!(metrics[0]["histogram"]["dataPoints"][0]["count"], "1");

	let by_name = |name: &str| {
		metrics[1..]
			.iter()
			.find(|metric| metric["name"] == name)
			.unwrap_or_else(|| panic!("missing OTLP metric {name}"))
	};

	for (name, unit, expected) in [
		("leptoskit.network.rx_bytes", "By", "500"),
		("leptoskit.network.tx_bytes", "By", "300"),
		("leptoskit.network.decoded_bytes", "By", "2000"),
		("leptoskit.network.failovers", "1", "1"),
		("leptoskit.network.route_upgrades", "1", "2"),
	] {
		let metric = by_name(name);
		assert_eq!(metric["unit"], unit);
		assert_eq!(metric["sum"]["aggregationTemporality"], 2);
		assert_eq!(metric["sum"]["isMonotonic"], true);
		let point = &metric["sum"]["dataPoints"][0];
		assert_eq!(point["attributes"], serde_json::json!([]));
		assert_eq!(point["startTimeUnixNano"], "120000000000");
		assert_eq!(point["timeUnixNano"], "180000000000");
		assert_eq!(point["asInt"], expected);
	}

	for (name, expected) in [
		("leptoskit.network.offline_queue_depth", "2"),
		("leptoskit.network.offline_queue_max_depth", "9"),
	] {
		let metric = by_name(name);
		assert_eq!(metric["unit"], "1");
		let point = &metric["gauge"]["dataPoints"][0];
		assert_eq!(point["attributes"], serde_json::json!([]));
		assert_eq!(point["startTimeUnixNano"], "120000000000");
		assert_eq!(point["timeUnixNano"], "180000000000");
		assert_eq!(point["asInt"], expected);
	}

	let ratio = by_name("leptoskit.network.compression_ratio");
	assert_eq!(ratio["unit"], "1");
	let ratio_point = &ratio["gauge"]["dataPoints"][0];
	assert_eq!(ratio_point["attributes"], serde_json::json!([]));
	assert_eq!(ratio_point["startTimeUnixNano"], "120000000000");
	assert_eq!(ratio_point["timeUnixNano"], "180000000000");
	assert_eq!(ratio_point["asDouble"], 4.0);
}

#[test]
fn otlp_metrics_omits_compression_ratio_when_rx_bytes_is_zero() {
	let analytics = test_analytics();
	analytics.record_route_failover();
	analytics.record_offline_queue_depth(5);

	let snapshot = analytics.snapshot();
	assert_eq!(snapshot.network.as_ref().unwrap().compression_ratio, None);

	let payload = export::otlp_metrics(&snapshot, 0);
	let metrics = payload["resourceMetrics"][0]["scopeMetrics"][0]["metrics"]
		.as_array()
		.unwrap();

	assert_eq!(metrics[0]["name"], "leptoskit.operation.duration");
	assert!(
		metrics[1..]
			.iter()
			.any(|m| m["name"] == "leptoskit.network.failovers")
	);
	assert!(
		metrics[1..]
			.iter()
			.any(|m| m["name"] == "leptoskit.network.offline_queue_max_depth")
	);
	assert!(
		!metrics[1..]
			.iter()
			.any(|m| m["name"] == "leptoskit.network.compression_ratio")
	);
}
