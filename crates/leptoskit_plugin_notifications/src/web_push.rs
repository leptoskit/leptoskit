//! Pushes on Android with no Firebase project: what a guest asks Google Play
//! services for, and the Web Push subscription it answers.

use leptoskit_bridge::Bytes;
use leptoskit_bridge::Error;
use leptoskit_bridge::codec::Decoder;
use leptoskit_bridge::codec::Encoder;

/// The longest Web Push address a host answers, in bytes, matching the
/// notifications service's own bound.
pub const MAX_WEB_ENDPOINT_BYTES: usize = 2_048;
/// An uncompressed P-256 point's 65 bytes, as unpadded base64.
const WEB_POINT_CHARS: usize = 87;
/// A subscription secret's 16 bytes, as unpadded base64.
const WEB_SECRET_CHARS: usize = 22;
/// A subscription's three fields as a snapshot carries them. The snapshot
/// counts the first one's length itself.
pub(crate) const MAX_SUBSCRIPTION_BYTES: usize =
	MAX_WEB_ENDPOINT_BYTES + 4 + WEB_POINT_CHARS + 4 + WEB_SECRET_CHARS;

/// Whether `value` is unpadded URL-safe base64 of exactly `chars`
/// characters. The host checks what the bytes mean; this keeps anything
/// else from crossing.
fn is_url_base64(value: &str, chars: usize) -> bool {
	value.len() == chars
		&& value
			.bytes()
			.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

/// A [`REMOTE_REGISTER`](crate::REMOTE_REGISTER) request for a Web Push address, on Android: which
/// server may send to it, and whether the address in use must be replaced.
///
/// An app with no Firebase project sends this when an empty request answers
/// [`WEB_KEY_NEEDED`](crate::remote_failure::WEB_KEY_NEEDED). The wire form is the key as a
/// length-prefixed string, then a `u32` flag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebRegistration {
	server_key: String,
	replace: bool,
}

impl WebRegistration {
	/// Asks for an address only the holder of `server_key`'s private half
	/// can send to. It is the server's VAPID public key as a browser takes
	/// it: an uncompressed P-256 point in unpadded URL-safe base64.
	///
	/// Asking again with the same key answers the same address. With
	/// `replace`, or with another key, the phone makes a new one and gives
	/// the old one up: for when the server has been told that the address
	/// is dead.
	pub fn new(server_key: impl Into<String>, replace: bool) -> Result<Self, Error> {
		let server_key = server_key.into();

		if !is_url_base64(&server_key, WEB_POINT_CHARS) {
			return Err(Error::InvalidArgument);
		}

		Ok(Self {
			server_key,
			replace,
		})
	}

	/// The server's public key.
	#[must_use]
	pub fn server_key(&self) -> &str {
		&self.server_key
	}

	/// Whether the address in use must be replaced.
	#[must_use]
	pub fn replace(&self) -> bool {
		self.replace
	}

	/// Encodes the request.
	pub fn encode(&self) -> Result<Bytes, Error> {
		let mut output = Encoder::default();
		output.bytes(self.server_key.as_bytes())?;
		output.u32(u32::from(self.replace));
		Ok(output.finish())
	}

	/// Validates a complete request, including trailing bytes.
	pub fn decode(payload: &[u8]) -> Result<Self, Error> {
		let mut input = Decoder::new(payload);
		let server_key = input.string()?;
		let replace = match input.u32()? {
			0 => false,
			1 => true,
			_ => return Err(Error::InvalidArgument),
		};
		input.finish()?;
		Self::new(server_key, replace)
	}
}

/// A Web Push subscription, as a browser would give it to a server: where
/// to send, and the keys to encrypt to. Secret-ish material that names a
/// device: [`Debug`](std::fmt::Debug) shows none of it, and logs and error
/// messages show none of it either.
#[derive(Clone, PartialEq, Eq)]
pub struct WebSubscription {
	endpoint: String,
	p256dh: String,
	auth: String,
}

impl WebSubscription {
	/// Validates a subscription's shape: an `https` address of at most
	/// [`MAX_WEB_ENDPOINT_BYTES`] printable ASCII bytes, and the two keys
	/// in unpadded URL-safe base64.
	pub fn new(
		endpoint: impl Into<String>,
		p256dh: impl Into<String>,
		auth: impl Into<String>,
	) -> Result<Self, Error> {
		let (endpoint, p256dh, auth) = (endpoint.into(), p256dh.into(), auth.into());
		let addressed = endpoint.len() <= MAX_WEB_ENDPOINT_BYTES
			&& endpoint.starts_with("https://")
			&& endpoint.bytes().all(|byte| byte.is_ascii_graphic());

		if !addressed
			|| !is_url_base64(&p256dh, WEB_POINT_CHARS)
			|| !is_url_base64(&auth, WEB_SECRET_CHARS)
		{
			return Err(Error::InvalidArgument);
		}

		Ok(Self {
			endpoint,
			p256dh,
			auth,
		})
	}

	/// The address a push is sent to.
	#[must_use]
	pub fn endpoint(&self) -> &str {
		&self.endpoint
	}

	/// The phone's public key, which a push is encrypted to.
	#[must_use]
	pub fn p256dh(&self) -> &str {
		&self.p256dh
	}

	/// The secret the phone shares with the server.
	#[must_use]
	pub fn auth(&self) -> &str {
		&self.auth
	}

	pub(crate) fn encode(&self, output: &mut Encoder) -> Result<(), Error> {
		for field in [&self.endpoint, &self.p256dh, &self.auth] {
			output.bytes(field.as_bytes())?;
		}

		Ok(())
	}

	pub(crate) fn decode(input: &mut Decoder<'_>) -> Result<Self, Error> {
		Self::new(input.string()?, input.string()?, input.string()?)
	}
}

impl std::fmt::Debug for WebSubscription {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str("WebSubscription(<redacted>)")
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::RemoteRegistration;
	use crate::RemoteState;

	fn web_point() -> String {
		format!("B{}", "x".repeat(WEB_POINT_CHARS - 1))
	}

	fn web_subscription() -> WebSubscription {
		WebSubscription::new(
			"https://push.example/send/device-1",
			web_point(),
			"s".repeat(WEB_SECRET_CHARS),
		)
		.unwrap()
	}

	#[test]
	fn a_web_registration_round_trips_and_rejects_broken_requests() {
		for replace in [false, true] {
			let request = WebRegistration::new(web_point(), replace).unwrap();
			assert_eq!(request.server_key(), web_point());
			assert_eq!(request.replace(), replace);
			assert_eq!(
				WebRegistration::decode(&request.encode().unwrap()),
				Ok(request)
			);
		}

		let short = "x".repeat(WEB_POINT_CHARS - 1);
		for key in [
			String::new(),
			short.clone(),
			format!("{short}xx"),
			format!("{short}="),
			format!("{short}+"),
			format!("{short}/"),
		] {
			assert!(WebRegistration::new(key.clone(), false).is_err(), "{key}");
		}

		let encoded = |flag: u32, trailing: bool| {
			let mut request = Encoder::default();
			request.bytes(web_point().as_bytes()).unwrap();
			request.u32(flag);
			if trailing {
				request.u32(0);
			}
			request.finish()
		};
		assert!(WebRegistration::decode(&encoded(1, false)).is_ok());
		assert!(WebRegistration::decode(&encoded(2, false)).is_err());
		assert!(WebRegistration::decode(&encoded(1, true)).is_err());
		assert!(WebRegistration::decode(&[]).is_err());
	}

	#[test]
	fn a_web_subscription_validates_each_field() {
		let secret = "s".repeat(WEB_SECRET_CHARS);
		let with_endpoint =
			|endpoint: String| WebSubscription::new(endpoint, web_point(), secret.clone()).is_ok();
		let longest = format!(
			"https://{}",
			"a".repeat(MAX_WEB_ENDPOINT_BYTES - "https://".len())
		);
		assert!(with_endpoint(longest.clone()));
		assert!(!with_endpoint(format!("{longest}a")));
		assert!(!with_endpoint("http://push.example/1".into()));
		assert!(!with_endpoint("https://push.example/a b".into()));
		assert!(!with_endpoint(String::new()));

		let endpoint = "https://push.example/1";
		assert!(WebSubscription::new(endpoint, "x", secret.clone()).is_err());
		assert!(WebSubscription::new(endpoint, web_point(), "s").is_err());
		assert!(WebSubscription::new(endpoint, secret, web_point()).is_err());
	}

	#[test]
	fn a_web_push_snapshot_round_trips_and_hides_what_it_carries() {
		let subscription = web_subscription();
		let snapshot =
			RemoteRegistration::new(3, RemoteState::WebPush(subscription.clone())).unwrap();
		assert_eq!(snapshot.token(), None, "an address is not a token");
		let encoded = snapshot.encode().unwrap();
		assert_eq!(RemoteRegistration::decode(&encoded), Ok(snapshot.clone()));

		let mut trailing = encoded.to_vec();
		trailing.push(0);
		assert!(RemoteRegistration::decode(&trailing).is_err());
		assert!(RemoteRegistration::decode(&encoded[..encoded.len() - 1]).is_err());

		for debug in [
			format!("{subscription:?}"),
			format!("{:?}", snapshot.state()),
			format!("{snapshot:?}"),
		] {
			for field in [
				subscription.endpoint(),
				subscription.p256dh(),
				subscription.auth(),
			] {
				assert!(!debug.contains(field), "{debug}");
			}
		}

		// The longest address a host may answer still fits the reply.
		let longest = WebSubscription::new(
			format!(
				"https://{}",
				"a".repeat(MAX_WEB_ENDPOINT_BYTES - "https://".len())
			),
			web_point(),
			"s".repeat(WEB_SECRET_CHARS),
		)
		.unwrap();
		let snapshot = RemoteRegistration::new(1, RemoteState::WebPush(longest)).unwrap();
		assert_eq!(
			RemoteRegistration::decode(&snapshot.encode().unwrap()),
			Ok(snapshot)
		);
	}
}
