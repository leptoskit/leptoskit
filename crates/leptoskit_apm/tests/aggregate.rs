use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;

use leptoskit_apm::*;

static NOW: AtomicU64 = AtomicU64::new(120);
// The collector accepts a function pointer, so its test clock is shared.
// Hold this guard throughout each clock-dependent test, including assertions.
static CLOCK_TEST: Mutex<()> = Mutex::new(());
fn clock() -> u64 {
	NOW.load(Ordering::Relaxed)
}
fn collector(limits: Limits) -> (MutexGuard<'static, ()>, Analytics) {
	let guard = CLOCK_TEST
		.lock()
		.unwrap_or_else(std::sync::PoisonError::into_inner);
	NOW.store(120, Ordering::Relaxed);
	let analytics = Analytics::new(
		Resource {
			service: "notes".into(),
			environment: "test".into(),
			release: "a1".into(),
			instance: "one".into(),
		},
		limits,
		clock,
	)
	.unwrap();
	(guard, analytics)
}
fn key(source: Source, operation: &str, outcome: Outcome) -> SeriesKey {
	SeriesKey {
		source,
		signal: Signal::Http,
		operation: operation.into(),
		outcome,
	}
}

#[test]
fn fixed_histograms_expire_and_handle_clock_steps() {
	let (_clock, analytics) = collector(Limits {
		retained_windows: 2,
		..Limits::default()
	});
	let key = key(Source::Backend, "/notes/{id}", Outcome::Ok);

	for value in [0.0, 5.0, 5.1, 10000.0, 10001.0] {
		assert!(analytics.record(key.clone(), value, None));
	}

	let snapshot = analytics.snapshot();
	let window = &snapshot.series[0].windows[0];
	assert_eq!(window.latency[0], 2);
	assert_eq!(window.latency[1], 1);

	assert_eq!(window.latency[10], 1);
	assert_eq!(window.latency[11], 1);
	assert_eq!(window.p95_upper_ms(), None);
	NOW.store(180, Ordering::Relaxed);
	analytics.record(key.clone(), 50.0, None);
	assert_eq!(analytics.snapshot().series[0].windows.len(), 2);
	NOW.store(100, Ordering::Relaxed); // Clock cannot reopen old windows.
	analytics.record(key.clone(), 50.0, None);

	assert_eq!(analytics.snapshot().observed_unix_seconds, 180);
	NOW.store(240, Ordering::Relaxed);
	assert_eq!(
		analytics.snapshot().series[0].windows[0].start_unix_seconds,
		180
	);
	NOW.store(300, Ordering::Relaxed);
	assert!(analytics.snapshot().series.is_empty());
}

#[test]
fn browsers_cannot_exhaust_backend_capacity_or_create_backend_findings() {
	let (_clock, analytics) = collector(Limits {
		max_series: 2,
		..Limits::default()
	});
	assert!(analytics.record(
		key(Source::Browser, "/forged", Outcome::ServerError),
		1.0,
		None
	));
	assert!(!analytics.record(key(Source::Browser, "/another", Outcome::Ok), 1.0, None));

	for _ in 0..200 {
		analytics.record(
			key(Source::Browser, "/forged", Outcome::ServerError),
			1.0,
			None,
		);
	}

	assert!(analytics.record(key(Source::Backend, "/first", Outcome::Ok), 1.0, None));
	assert!(analytics.record(key(Source::Backend, "/second", Outcome::Ok), 1.0, None));
	assert!(
		analytics
			.snapshot()
			.series
			.iter()
			.all(|s| s.key.source == Source::Backend)
	);

	assert!(!analytics.record(key(Source::Backend, "/third", Outcome::Ok), 1.0, None));
	NOW.store(180, Ordering::Relaxed);
	assert!(analytics.evidence().findings.is_empty());
	assert!(!analytics.evidence().infrastructure_changes_authorized);
	assert_eq!(analytics.snapshot().dropped_series_observations, 2);
	assert_eq!(analytics.snapshot().evicted_series, 1);
}

#[test]
fn findings_use_completed_backend_windows_and_actual_sample_counts() {
	let (_clock, analytics) = collector(Limits::default());

	for i in 0..100 {
		analytics.record(
			key(
				Source::Backend,
				"/api/notes",
				if i < 5 {
					Outcome::ServerError
				} else {
					Outcome::Ok
				},
			),
			10.0,
			None,
		);
	}

	assert!(analytics.evidence().findings.is_empty()); // current window
	NOW.store(180, Ordering::Relaxed);
	let evidence = analytics.evidence();
	assert_eq!(evidence.findings.len(), 1);
	assert_eq!(evidence.findings[0].samples, 100);

	assert_eq!(evidence.findings[0].failures, 5);
	assert!(!evidence.infrastructure_changes_authorized);
	assert!(
		evidence
			.snapshot
			.limitations
			.iter()
			.any(|s| s.contains("Single process"))
	);
}

#[test]
fn invalid_records_and_correlations_are_bounded_and_validated() {
	let (_clock, analytics) = collector(Limits {
		max_recent: 2,
		..Limits::default()
	});
	let key = key(Source::Backend, "/notes/{id}", Outcome::Ok);
	let context =
		TraceContext::parse("00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01").unwrap();

	for _ in 0..5 {
		analytics.record(key.clone(), 10.0, Some(context.clone()));
	}

	for duration in [f64::NAN, f64::INFINITY, -1.0, 86_400_001.0] {
		assert!(!analytics.record(key.clone(), duration, None));
	}

	assert!(!analytics.record(super_key("/notes?email=private@example.com"), 1.0, None));
	let snapshot = analytics.snapshot();
	assert_eq!(snapshot.invalid_observations, 5);
	assert_eq!(snapshot.recent.len(), 2);
	assert_eq!(snapshot.series[0].windows[0].count, 5);
	assert_eq!(snapshot.series[0].windows[0].p95_upper_ms(), Some(10));
	assert!(
		!serde_json::to_string(&snapshot)
			.unwrap()
			.contains("private@")
	);
	NOW.store(1200, Ordering::Relaxed);

	assert!(analytics.snapshot().recent.is_empty());
}

fn super_key(operation: &str) -> SeriesKey {
	key(Source::Backend, operation, Outcome::Ok)
}

#[test]
fn context_deserialization_enforces_w3c_version_zero() {
	for value in [
		"",
		"00-00000000000000000000000000000000-00f067aa0ba902b7-00",
		"00-4bf92f3577b34da6a3ce929d0e0e4736-0000000000000000-00",
		"ff-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-00",
		"00-4BF92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-00",
		"00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-00-extra",
	] {
		assert!(TraceContext::parse(value).is_none());
		assert!(serde_json::from_value::<TraceContext>(serde_json::json!(value)).is_err());
	}
}

#[test]
fn snapshot_omits_network_field_until_network_event_is_recorded() {
	let (_clock, analytics) = collector(Limits::default());
	let initial = analytics.snapshot();
	assert!(initial.network.is_none());

	let initial_json = serde_json::to_value(&initial).unwrap();
	assert!(initial_json.get("network").is_none());

	let round_tripped: Snapshot = serde_json::from_value(initial_json).unwrap();
	assert!(round_tripped.network.is_none());

	analytics.record(key(Source::Backend, "/notes/{id}", Outcome::Ok), 12.0, None);
	let after_http = analytics.snapshot();
	assert!(after_http.network.is_none());
	assert!(
		serde_json::to_value(&after_http)
			.unwrap()
			.get("network")
			.is_none()
	);
}

#[test]
fn network_telemetry_tracks_counters_peak_queue_depth_ratio_and_zero_pii_json() {
	let (_clock, analytics) = collector(Limits::default());

	analytics.record_wire_transfer(120, 250, 1000);
	analytics.record_wire_transfer(80, 250, 500);
	analytics.record_route_failover();
	analytics.record_route_failover();
	analytics.record_route_upgrade();
	analytics.record_route_upgrade();
	analytics.record_route_upgrade();
	analytics.record_offline_queue_depth(4);
	analytics.record_offline_queue_depth(17);
	analytics.record_offline_queue_depth(3);
	analytics.record_offline_queue_depth(0);

	let snapshot = analytics.snapshot();
	let expected = NetworkEvidence {
		rx_bytes: 500,
		tx_bytes: 200,
		decoded_bytes: 1500,
		compression_ratio: Some(3.0),
		failovers: 2,
		route_upgrades: 3,
		offline_queue_depth: 0,
		offline_queue_max_depth: 17,
	};
	assert_eq!(snapshot.network, Some(expected.clone()));

	let snapshot_json = serde_json::to_value(&snapshot).unwrap();
	let network_obj = snapshot_json["network"].as_object().unwrap();
	let mut actual_keys: Vec<&str> = network_obj.keys().map(String::as_str).collect();
	actual_keys.sort_unstable();
	assert_eq!(
		actual_keys,
		[
			"compression_ratio",
			"decoded_bytes",
			"failovers",
			"offline_queue_depth",
			"offline_queue_max_depth",
			"route_upgrades",
			"rx_bytes",
			"tx_bytes",
		]
	);
	assert!(network_obj.values().all(serde_json::Value::is_number));

	let round_tripped: Snapshot = serde_json::from_value(snapshot_json).unwrap();
	assert_eq!(round_tripped.network, Some(expected));
}

#[test]
fn network_compression_ratio_handles_zero_bytes_and_saturating_counters() {
	{
		let (_clock, analytics) = collector(Limits::default());
		analytics.record_wire_transfer(512, 0, 1024);

		let snapshot = analytics.snapshot();
		let net = snapshot.network.as_ref().unwrap();
		assert_eq!(net.tx_bytes, 512);
		assert_eq!(net.rx_bytes, 0);
		assert_eq!(net.decoded_bytes, 1024);
		assert_eq!(net.compression_ratio, None);

		let json = serde_json::to_value(net).unwrap();
		assert!(json.get("compression_ratio").is_none());
	}

	{
		let (_clock, analytics) = collector(Limits::default());
		analytics.record_wire_transfer(0, 256, 0);

		let snapshot = analytics.snapshot();
		let net = snapshot.network.as_ref().unwrap();
		assert_eq!(net.rx_bytes, 256);
		assert_eq!(net.decoded_bytes, 0);
		assert_eq!(net.compression_ratio, None);
		assert!(
			serde_json::to_value(net)
				.unwrap()
				.get("compression_ratio")
				.is_none()
		);
	}

	{
		let (_clock, analytics) = collector(Limits::default());
		analytics.record_wire_transfer(u64::MAX, u64::MAX, u64::MAX);
		analytics.record_wire_transfer(10, 20, 30);

		let snapshot = analytics.snapshot();
		let net = snapshot.network.unwrap();
		assert_eq!(net.tx_bytes, u64::MAX);
		assert_eq!(net.rx_bytes, u64::MAX);
		assert_eq!(net.decoded_bytes, u64::MAX);
		assert_eq!(net.compression_ratio, Some(1.0));
	}
}
