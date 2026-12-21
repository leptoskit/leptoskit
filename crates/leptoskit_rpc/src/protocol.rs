//! HTTP request generations. These describe the operation contract, independently
//! of app releases, native hosts, Wasm guests and LKW frame versions.

use crate::Error;

/// The requested generation. Absence always means 1.
pub const REQUEST: &str = "leptoskit-protocol";
/// The oldest generation the server accepts, inclusive.
pub const MINIMUM: &str = "leptoskit-protocol-minimum";
/// The newest generation the server accepts, inclusive.
pub const CURRENT: &str = "leptoskit-protocol-current";
/// Present with value `true` when the caller's generation is deprecated.
pub const DEPRECATED: &str = "leptoskit-protocol-deprecated";
/// Refusal code for a well-formed generation outside the supported window.
pub const UNSUPPORTED: &str = "unsupported_protocol";

/// The generation accepted for this request, available as an Axum extension.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RequestProtocol(pub u32);

/// An inclusive window of HTTP request generations. Defaults to v1 alone.
/// Deprecating older generations keeps them callable until the operator
/// explicitly raises the minimum.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProtocolSupport {
	protocol_minimum: u32,
	current_protocol: u32,
	deprecated_through: Option<u32>,
}

impl Default for ProtocolSupport {
	fn default() -> Self {
		Self {
			protocol_minimum: 1,
			current_protocol: 1,
			deprecated_through: None,
		}
	}
}

impl ProtocolSupport {
	/// Supports every generation from `protocol_minimum` through `current_protocol`.
	///
	/// # Errors
	///
	/// Returns an error for zero or an inverted window.
	pub fn new(protocol_minimum: u32, current_protocol: u32) -> crate::Result<Self> {
		if protocol_minimum == 0 || protocol_minimum > current_protocol {
			return Err(Error::invalid(
				"expected 1 <= protocol_minimum <= current_protocol",
			));
		}

		Ok(Self {
			protocol_minimum,
			current_protocol,
			deprecated_through: None,
		})
	}

	/// Warns callers from the minimum through `last`, inclusive.
	///
	/// # Errors
	///
	/// Returns an error if `last` is outside the window or includes the current generation.
	pub fn deprecate_through(mut self, last: u32) -> crate::Result<Self> {
		if !(self.protocol_minimum..self.current_protocol).contains(&last) {
			return Err(Error::invalid(
				"only supported generations before the current one can be deprecated",
			));
		}

		self.deprecated_through = Some(last);
		Ok(self)
	}

	/// The oldest generation still accepted.
	#[must_use]
	pub fn protocol_minimum(self) -> u32 {
		self.protocol_minimum
	}

	/// The newest generation accepted.
	#[must_use]
	pub fn current_protocol(self) -> u32 {
		self.current_protocol
	}

	/// The last deprecated generation, if any.
	#[must_use]
	pub fn deprecated_through(self) -> Option<u32> {
		self.deprecated_through
	}

	/// Checks the HTTP generation before dispatch. Missing means v1 even
	/// after v1 has been retired.
	///
	/// # Errors
	///
	/// Rejects repeated or malformed headers (400), and unsupported generations (409).
	pub fn check(self, headers: &http::HeaderMap) -> crate::Result<RequestProtocol> {
		let mut values = headers.get_all(REQUEST).iter();
		let generation = if let Some(value) = values.next() {
			let invalid = || {
				Error::invalid(
					"send one Leptoskit-Protocol header with a positive decimal generation",
				)
			};
			let text = value.to_str().map_err(|_| invalid())?;

			if values.next().is_some()
				|| text.starts_with('0')
				|| !text.bytes().all(|b| b.is_ascii_digit())
			{
				return Err(invalid());
			}
			text.parse::<u32>().map_err(|_| invalid())?
		} else {
			1
		};

		if !(self.protocol_minimum..=self.current_protocol).contains(&generation) {
			return Err(Error::refused(
				UNSUPPORTED,
				format!(
					"request protocol {generation} is unsupported, expected {} through {}",
					self.protocol_minimum, self.current_protocol
				),
			));
		}

		Ok(RequestProtocol(generation))
	}

	/// Checks existing routes before dispatch and advertises support on success
	/// and failure. Handlers can extract `Extension<RequestProtocol>`. Merge
	/// recovery and update routes afterwards to keep them independent.
	#[cfg(feature = "server")]
	pub fn apply<S: Clone + Send + Sync + 'static>(
		self,
		router: axum::Router<S>,
	) -> axum::Router<S> {
		use axum::extract::Request;
		use axum::middleware::Next;
		use axum::middleware::from_fn;
		use http::HeaderValue;

		if !router.has_routes() {
			return router;
		}

		router.route_layer(from_fn(
			move |mut request: Request, next: Next| async move {
				let (mut response, deprecated) = match self.check(request.headers()) {
					Ok(protocol) => {
						request.extensions_mut().insert(protocol);
						let deprecated = self
							.deprecated_through
							.is_some_and(|last| protocol.0 <= last);
						(next.run(request).await, deprecated)
					}
					Err(error) => (crate::server::respond::failure(&error), false),
				};

				let headers = response.headers_mut();
				headers.insert(MINIMUM, HeaderValue::from(self.protocol_minimum));
				headers.insert(CURRENT, HeaderValue::from(self.current_protocol));
				if deprecated {
					headers.insert(DEPRECATED, HeaderValue::from_static("true"));
				}

				response
			},
		))
	}
}
