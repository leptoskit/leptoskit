//! Request and response bodies on the HTTP operation routes.
//!
//! The server speaks JSON (`application/json`) by default and optionally LKW v1
//! binary wire (`application/vnd.leptoskit.wire.v1`) when enabled via
//! `[rpc] transports = ["json", "wire"]` or [`crate::server::Server::with_wire`].
//! A client that sends the retired LK Pod content type is still refused so the
//! mismatch is obvious.

use serde_json::Value;

pub(crate) use crate::JSON_CONTENT_TYPE;

/// Content type of the LKW v1 binary columnar wire encoding (`leptoskit_wire`).
pub const WIRE_CONTENT_TYPE: &str = leptoskit_wire::CONTENT_TYPE;

/// Content type of the retired LK Pod encoding. It is not a configured
/// transport; requests that send it are rejected.
#[cfg(any(test, feature = "server"))]
const RETIRED_POD_CONTENT_TYPE: &str = "application/vnd.leptoskit.rpc.v1+bin";

/// Which wire encoding a call uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transport {
	/// `application/json`.
	Json,
	/// `application/vnd.leptoskit.wire.v1` (LKW v1 binary columnar wire).
	Wire(leptoskit_wire::Compression),
}

impl Transport {
	/// Smart LKW v1 binary columnar wire (`application/vnd.leptoskit.wire.v1`) with
	/// automatic LZ4 compression (skips payloads < 384 B and incompressible data).
	///
	/// This is the single recommended binary transport for 99% of RPC traffic.
	pub const WIRE: Self = Self::Wire(leptoskit_wire::Compression::Lz4);

	/// Uncompressed LKW v1 binary wire (`compress=none`).
	///
	/// Optional override when sitting behind an edge Brotli/zstd proxy on a fast LAN.
	pub const WIRE_RAW: Self = Self::Wire(leptoskit_wire::Compression::None);

	/// Alias for [`Self::WIRE`] (smart Auto-LZ4).
	pub const WIRE_LZ4: Self = Self::WIRE;

	/// LKW v1 binary wire with Raw Deflate compression for payloads >= 192 B.
	///
	/// Optional override for severely bandwidth-constrained links. Needs the
	/// `deflate` feature, which `web`, `guest`, and `services` turn on.
	#[cfg(feature = "deflate")]
	pub const WIRE_DEFLATE: Self = Self::Wire(leptoskit_wire::Compression::Deflate);

	/// HTTP `Content-Type` header value for this transport.
	#[must_use]
	pub const fn content_type(self) -> &'static str {
		match self {
			Self::Json => JSON_CONTENT_TYPE,
			Self::Wire(_) => WIRE_CONTENT_TYPE,
		}
	}

	/// HTTP `Accept` header value requesting this transport (including compression hint).
	#[must_use]
	pub const fn accept_header(self) -> &'static str {
		match self {
			Self::Json => JSON_CONTENT_TYPE,
			Self::Wire(leptoskit_wire::Compression::Lz4) => WIRE_CONTENT_TYPE,
			Self::Wire(leptoskit_wire::Compression::None) => {
				"application/vnd.leptoskit.wire.v1; compress=none"
			}
			#[cfg(feature = "deflate")]
			Self::Wire(leptoskit_wire::Compression::Deflate) => {
				"application/vnd.leptoskit.wire.v1; compress=deflate"
			}
		}
	}
}

/// Which transports the server allows on operation routes.
///
/// JSON is enabled by default. Enable `wire` via `[rpc] transports = ["json", "wire"]`
/// or [`crate::server::Server::with_wire`] to negotiate LKW v1 binary frames on the
/// exact same `/rpc/<name>` routes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TransportSet {
	/// JSON through serde (`application/json`).
	pub json: bool,
	/// LKW v1 binary wire (`application/vnd.leptoskit.wire.v1`).
	pub wire: bool,
}

impl Default for TransportSet {
	fn default() -> Self {
		Self {
			json: true,
			wire: false,
		}
	}
}

impl TransportSet {
	/// Allows both JSON and LKW v1 binary wire on every operation route.
	#[must_use]
	pub const fn json_and_wire() -> Self {
		Self {
			json: true,
			wire: true,
		}
	}

	/// Builds the set from `[rpc].transports` names (`json`, `wire`).
	/// An empty list defaults to JSON, matching the configuration default.
	#[must_use]
	pub fn from_names(names: &[String]) -> Self {
		if names.is_empty() {
			return Self::default();
		}

		Self {
			json: names.iter().any(|name| name == "json"),
			wire: names.iter().any(|name| name == "wire"),
		}
	}

	/// Whether `transport` is allowed.
	#[must_use]
	pub const fn allows(self, transport: Transport) -> bool {
		match transport {
			Transport::Json => self.json,
			Transport::Wire(_) => self.wire,
		}
	}
}

/// Arguments on the wire before they reach a handler.
#[derive(Clone, Debug)]
pub enum WireArgs {
	/// One JSON object.
	Json(Value),
	/// One LKW v1 binary frame (empty [`bytes::Bytes`] denotes `{}`).
	Wire(bytes::Bytes),
}

impl WireArgs {
	/// Empty arguments: `{}` for JSON, or empty frame for Wire.
	#[must_use]
	pub fn empty(transport: Transport) -> Self {
		match transport {
			Transport::Json => Self::Json(Value::Object(serde_json::Map::new())),
			Transport::Wire(_) => Self::Wire(bytes::Bytes::new()),
		}
	}
}

/// A successful result on the wire.
#[derive(Clone, Debug)]
pub enum WireBody {
	/// JSON value.
	Json(Value),
	/// LKW v1 binary frame bytes.
	Wire(Vec<u8>),
}

/// Parses `Content-Type` into a [`Transport`] the server allows.
///
/// A missing content type defaults to JSON when enabled (or Wire if wire-only).
/// The retired Pod content type is always rejected.
#[cfg(any(test, feature = "server"))]
pub(crate) fn request_transport(
	content_type: Option<&str>,
	allowed: TransportSet,
) -> Result<Transport, &'static str> {
	let requested = content_type.map_or(
		if allowed.json {
			JSON_CONTENT_TYPE
		} else {
			WIRE_CONTENT_TYPE
		},
		media_type,
	);

	if requested == RETIRED_POD_CONTENT_TYPE {
		return Err(
			"LK Pod is retired; send application/json or application/vnd.leptoskit.wire.v1",
		);
	}

	if requested == WIRE_CONTENT_TYPE {
		return if allowed.wire {
			Ok(Transport::WIRE)
		} else {
			Err("LKW wire transport is not enabled for this server; send application/json")
		};
	}

	if requested == JSON_CONTENT_TYPE {
		return if allowed.json {
			Ok(Transport::Json)
		} else {
			Err("JSON is not enabled for this server; send application/vnd.leptoskit.wire.v1")
		};
	}

	if allowed.wire && allowed.json {
		Err("send the arguments as application/json or application/vnd.leptoskit.wire.v1")
	} else if allowed.wire {
		Err("send the arguments as application/vnd.leptoskit.wire.v1")
	} else {
		Err("send the arguments as application/json")
	}
}

/// Negotiates the response [`Transport`] from the HTTP `Accept` header,
/// honoring comma-separated media types and `q=` quality weights (RFC 9110),
/// falling back to the request transport (or whichever transport is enabled).
#[cfg(any(test, feature = "server"))]
#[must_use]
pub(crate) fn response_transport(
	accept: Option<&str>,
	allowed: TransportSet,
	request: Transport,
) -> Transport {
	let mut best: Option<(u16, Transport)> = None;
	let mut wire_rejected = false;
	let mut json_rejected = false;

	if let Some(header) = accept {
		for entry in header.split(',') {
			let mt = media_type(entry);

			if mt.is_empty() {
				continue;
			}

			let q = parse_q_milli(entry);

			if mt.eq_ignore_ascii_case(WIRE_CONTENT_TYPE) {
				if q == 0 {
					wire_rejected = true;
				} else if allowed.wire && best.is_none_or(|(bq, _)| q > bq) {
					best = Some((q, Transport::Wire(parse_wire_compression(entry))));
				}
			} else if mt.eq_ignore_ascii_case(JSON_CONTENT_TYPE) {
				if q == 0 {
					json_rejected = true;
				} else if allowed.json && best.is_none_or(|(bq, _)| q > bq) {
					best = Some((q, Transport::Json));
				}
			}
		}
	}

	if let Some((_, transport)) = best {
		return transport;
	}

	let fallback_allows = |t: Transport| {
		allowed.allows(t)
			&& match t {
				Transport::Json => !json_rejected,
				Transport::Wire(_) => !wire_rejected,
			}
	};

	if fallback_allows(request) {
		request
	} else if fallback_allows(Transport::Json) {
		Transport::Json
	} else if fallback_allows(Transport::WIRE) {
		Transport::WIRE
	} else if allowed.allows(request) {
		request
	} else if allowed.json {
		Transport::Json
	} else {
		Transport::WIRE
	}
}

#[cfg(any(test, feature = "server"))]
fn media_type(value: &str) -> &str {
	value.split(';').next().unwrap_or(value).trim()
}

/// Parses an HTTP `Accept` `q=` quality factor into integer milli-units `0..=1000`.
/// Absent `q=` defaults to `1000` (`1.0`); invalid values yield `0`.
#[cfg(any(test, feature = "server"))]
fn parse_q_milli(entry: &str) -> u16 {
	for param in entry.split(';').skip(1) {
		let Some((k, v)) = param.split_once('=') else {
			continue;
		};

		if k.trim().eq_ignore_ascii_case("q") {
			let Ok(parsed) = v.trim().parse::<f32>() else {
				return 0;
			};

			if !parsed.is_finite() || parsed <= 0.0 {
				return 0;
			}

			#[expect(
				clippy::cast_possible_truncation,
				clippy::cast_sign_loss,
				reason = "clamped to 0.0..=1000.0"
			)]
			return (parsed.min(1.0) * 1000.0).round() as u16;
		}
	}

	1000
}

#[cfg(any(test, feature = "server"))]
fn parse_wire_compression(entry: &str) -> leptoskit_wire::Compression {
	for param in entry.split(';').skip(1) {
		let Some((k, v)) = param.split_once('=') else {
			continue;
		};

		if k.trim().eq_ignore_ascii_case("compress") {
			match v.trim().to_ascii_lowercase().as_str() {
				"none" | "raw" => return leptoskit_wire::Compression::None,
				#[cfg(feature = "deflate")]
				"deflate" => return leptoskit_wire::Compression::Deflate,
				// "lz4" and any unknown hint fall back to smart Auto-LZ4.
				_ => return leptoskit_wire::Compression::Lz4,
			}
		}
	}

	// Plain `application/vnd.leptoskit.wire.v1` defaults to smart Auto-LZ4
	// (skips payloads < 384 B and incompressible frames automatically).
	leptoskit_wire::Compression::Lz4
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn config_transports_name_json_and_wire() {
		let json = TransportSet::from_names(&["json".into()]);
		assert!(json.allows(Transport::Json));
		assert!(!json.allows(Transport::WIRE));

		let both = TransportSet::from_names(&["json".into(), "wire".into()]);
		assert!(both.allows(Transport::Json));
		assert!(both.allows(Transport::WIRE));

		let empty = TransportSet::from_names(&[]);
		assert!(empty.allows(Transport::Json));
		assert!(!empty.allows(Transport::WIRE));

		let unknown = TransportSet::from_names(&["pod".into()]);
		assert!(!unknown.allows(Transport::Json));
		assert!(!unknown.allows(Transport::WIRE));
	}

	#[test]
	fn negotiate_request_and_response() {
		let json = TransportSet::default();
		assert!(request_transport(Some(RETIRED_POD_CONTENT_TYPE), json).is_err());
		assert!(request_transport(Some(WIRE_CONTENT_TYPE), json).is_err());
		assert_eq!(
			request_transport(Some(JSON_CONTENT_TYPE), json).unwrap(),
			Transport::Json
		);
		assert_eq!(request_transport(None, json).unwrap(), Transport::Json);
		assert!(
			request_transport(
				Some(JSON_CONTENT_TYPE),
				TransportSet {
					json: false,
					wire: false,
				}
			)
			.is_err()
		);

		let both = TransportSet::json_and_wire();
		assert_eq!(
			request_transport(Some(WIRE_CONTENT_TYPE), both).unwrap(),
			Transport::WIRE
		);
		assert_eq!(
			response_transport(Some(WIRE_CONTENT_TYPE), both, Transport::Json),
			Transport::WIRE
		);
		assert_eq!(
			response_transport(
				Some("application/vnd.leptoskit.wire.v1; compress=none"),
				both,
				Transport::Json
			),
			Transport::WIRE_RAW
		);
		assert_eq!(
			response_transport(
				Some("application/vnd.leptoskit.wire.v1; compress=lz4"),
				both,
				Transport::Json
			),
			Transport::WIRE_LZ4
		);
		#[cfg(feature = "deflate")]
		assert_eq!(
			response_transport(
				Some("application/vnd.leptoskit.wire.v1; compress=deflate"),
				both,
				Transport::Json
			),
			Transport::WIRE_DEFLATE
		);
		// Without Deflate compiled in, a deflate hint gets the default Auto-LZ4.
		#[cfg(not(feature = "deflate"))]

		assert_eq!(
			response_transport(
				Some("application/vnd.leptoskit.wire.v1; compress=deflate"),
				both,
				Transport::Json
			),
			Transport::WIRE
		);
		assert_eq!(
			response_transport(Some("application/json"), both, Transport::WIRE),
			Transport::Json
		);
	}

	#[test]
	fn negotiate_multi_transport_accept_q_values() {
		let both = TransportSet::json_and_wire();
		let json_only = TransportSet::default();

		// Higher q-value wins even when listed second.
		assert_eq!(
			response_transport(
				Some("application/json;q=0.5, application/vnd.leptoskit.wire.v1;q=1.0"),
				both,
				Transport::Json,
			),
			Transport::WIRE
		);
		// Compression hint paired with q-value picks the highest-weighted variant.
		assert_eq!(
			response_transport(
				Some(
					"application/vnd.leptoskit.wire.v1;compress=deflate;q=0.7, \
					 application/vnd.leptoskit.wire.v1;compress=none;q=0.9"
				),
				both,
				Transport::Json,
			),
			Transport::WIRE_RAW
		);
		// Equal q-values keep declaration order.
		assert_eq!(
			response_transport(
				Some("application/vnd.leptoskit.wire.v1;q=0.8, application/json;q=0.8"),
				both,
				Transport::Json,
			),
			Transport::WIRE
		);
		// q=0 excludes a transport cleanly.
		assert_eq!(
			response_transport(
				Some("application/vnd.leptoskit.wire.v1;q=0, application/json;q=0.5"),
				both,
				Transport::WIRE,
			),
			Transport::Json
		);
		// Multi-transport Accept gracefully falls back to JSON on a JSON-only server.
		assert_eq!(
			response_transport(
				Some("application/vnd.leptoskit.wire.v1;q=1.0, application/json;q=0.5"),
				json_only,
				Transport::Json,
			),
			Transport::Json
		);
	}
}
