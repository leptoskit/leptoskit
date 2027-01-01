//! Development guests: how `leptoskit dev` reloads native apps.
//!
//! `leptoskit dev` builds each platform's Wasm guest on every change and
//! serves it to the apps it launched, whether they run on this machine, in a
//! simulator or emulator, or on a device. A debug build launched with the
//! guest URL in [`GUEST_ENV`] (an intent extra named [`GUEST_EXTRA`] on
//! Android) follows it with [`DevGuests`] and swaps each new guest in without
//! being reinstalled.
//!
//! The protocol is one long-polled request. `GET <url>?after=<sha256>`
//! answers `200 OK` with a guest whose SHA-256, sent as its `ETag`, differs
//! from `after`, as soon as the server has one. With nothing newer, it
//! answers `204 No Content` after holding the request for [`WAIT`]. Without
//! `after`, the current guest is returned at once.
//!
//! Every request also carries the session's capability token, which
//! [`fresh_token`] mints per run, [`guest_path`] puts in the guest path, and
//! [`token_matches`] checks before anything is served or waited for.
//!
//! A server that shows what the app displays names a `DevTools` hub with each
//! guest, in [`HUB_HEADER`]. It is a path on the server itself, so a guest's
//! server only ever has the app report to where its code came from.
//!
//! Development guests are unsigned, so only debug builds accept them: in a
//! release build [`DevGuests::new`] fails, however the app was launched.

use std::time::Duration;

/// How many random bytes a session token carries: 128 bits, enough that
/// guessing one within a dev session is not feasible. Only
/// `fresh_token` reads it, and it isn't built for wasm.
#[cfg(not(target_arch = "wasm32"))]
const TOKEN_BYTES: usize = 16;

/// The environment variable carrying the guest URL to an app `leptoskit dev`
/// launched on a desktop or in the iOS Simulator.
pub const GUEST_ENV: &str = "LEPTOSKIT_DEV_GUEST";

/// The Android intent extra carrying the guest URL.
pub const GUEST_EXTRA: &str = "leptoskit.dev_guest";

/// The response header that names the `DevTools` hub an app reports to while
/// it runs the guest it came with: a path on the same server.
pub const HUB_HEADER: &str = "leptoskit-devtools";

/// What a link to the `LeptosKit` app starts with. The address of a
/// development server follows, percent-encoded, and the app asks before it
/// runs what is there.
pub const APP_LINK: &str = "leptoskit://open?url=";

/// How long the server holds a request with no newer guest to send.
pub const WAIT: Duration = Duration::from_secs(25);

/// The path of a platform's guest on the development server, under the
/// session `token` the server runs with and requires of every request.
#[must_use]
pub fn guest_path(token: &str, platform: &str) -> String {
	format!("/_leptoskit/dev/{token}/{platform}/guest")
}

/// Mints the session token a development server runs with: 128 bits from the
/// operating system's randomness, as lowercase hex. The server's printed
/// link and the URLs of its launched apps carry it. Returns `None` on a
/// platform without a source of randomness.
#[cfg(not(target_arch = "wasm32"))]
#[must_use]
pub fn fresh_token() -> Option<String> {
	let mut bytes = [0_u8; TOKEN_BYTES];
	getrandom::fill(&mut bytes).ok()?;
	Some(hex::encode(bytes))
}

/// Whether the token a request presented is the session's, comparing every
/// byte so the time taken does not hint at how much of it matched.
#[must_use]
pub fn token_matches(presented: &str, expected: &str) -> bool {
	let (presented, expected) = (presented.as_bytes(), expected.as_bytes());

	if presented.len() != expected.len() {
		return false;
	}

	presented
		.iter()
		.zip(expected)
		.fold(0_u8, |diff, (a, b)| diff | (a ^ b))
		== 0
}

#[cfg(all(feature = "http", not(target_arch = "wasm32")))]
pub use client::DevGuests;
#[cfg(all(feature = "http", not(target_arch = "wasm32")))]
pub use client::follow_environment;

#[cfg(all(feature = "http", not(target_arch = "wasm32")))]
mod client {
	use std::sync::mpsc;
	use std::time::Duration;

	use super::GUEST_ENV;
	use super::HUB_HEADER;
	use super::WAIT;
	use crate::CodePushError;
	use crate::hash_bytes;
	use crate::installed::MAX_BUNDLE_BYTES;

	// droidsim exports this Bionic function to linked code but not through dlsym.
	#[cfg(all(target_os = "android", debug_assertions))]
	#[allow(
		unsafe_code,
		reason = "Bionic exposes Android system properties through its C ABI"
	)]
	fn on_apksim() -> bool {
		use std::ffi::c_char;

		unsafe extern "C" {
			fn __system_property_get(name: *const c_char, value: *mut c_char) -> i32;
		}

		let mut value = [0; 92];

		// SAFETY: The name is NUL-terminated and PROP_VALUE_MAX is 92 bytes.
		let len = unsafe { __system_property_get(c"ro.droidsim".as_ptr(), value.as_mut_ptr()) };
		len == 1 && value[0] == b'1' as c_char
	}

	/// Time beyond [`WAIT`] for the server's answer to arrive.
	const RESPONSE_MARGIN: Duration = Duration::from_secs(10);

	/// How long to wait before asking an unreachable server again.
	const RETRY: Duration = Duration::from_secs(1);

	/// Follows the guest URL in [`GUEST_ENV`] on a background thread, for a
	/// desktop app `leptoskit dev` launched, and returns the receiver its new
	/// guests arrive on. Poll it from the UI thread. Returns `None` when the
	/// variable is unset, and reports why on stderr when this build cannot
	/// follow it. The thread ends once the receiver is dropped.
	#[must_use]
	pub fn follow_environment(running: &[u8]) -> Option<mpsc::Receiver<Vec<u8>>> {
		follow(&std::env::var(GUEST_ENV).ok()?, running)
	}

	/// [`follow_environment`] for the guest at `url`.
	fn follow(url: &str, running: &[u8]) -> Option<mpsc::Receiver<Vec<u8>>> {
		let mut guests = DevGuests::new(url, running)
			.inspect_err(|error| eprintln!("leptoskit dev: {error}"))
			.ok()?;
		let (sender, receiver) = mpsc::channel();
		std::thread::Builder::new()
			.name("leptoskit-dev-guests".to_owned())
			.spawn(move || {
				loop {
					match guests.next_guest() {
						Ok(Some(wasm)) => {
							if sender.send(wasm).is_err() {
								return;
							}
						}
						Ok(None) => {}
						Err(error) => {
							eprintln!("leptoskit dev: {error}");
							std::thread::sleep(RETRY);
						}
					}
				}
			})
			.inspect_err(|error| eprintln!("leptoskit dev: {error}"))
			.ok()?;
		Some(receiver)
	}

	/// Follows a development server's guest for one platform. Each
	/// [`Self::next_guest`] blocks, so call it on a background thread, never
	/// the UI thread.
	pub struct DevGuests {
		agent: ureq::Agent,
		url: String,
		running: String,
		hub: Option<String>,
	}

	impl DevGuests {
		/// Follows the guest at `url`, starting from the guest the app already
		/// runs, so the first [`Self::next_guest`] waits for a change instead
		/// of returning the same module.
		///
		/// # Errors
		///
		/// Fails in release builds, which never run unsigned code, and for a
		/// URL that is not plain `http` or `https` without a query.
		pub fn new(url: &str, running: &[u8]) -> Result<Self, CodePushError> {
			if !cfg!(debug_assertions) {
				return Err(CodePushError::Activation(
					"development guests are only accepted by debug builds".to_owned(),
				));
			}

			let scheme = url.starts_with("http://") || url.starts_with("https://");

			if !scheme || url.contains(['?', '#']) {
				return Err(CodePushError::Transport(format!(
					"invalid development guest URL {url:?}"
				)));
			}

			// droidsim on macOS cannot poll a nonblocking connect (ENXIO).
			// Only its debug guest uses a blocking loopback connection.
			let connect_timeout = Some(Duration::from_secs(5));
			#[cfg(all(target_os = "android", debug_assertions))]
			let connect_timeout = if on_apksim() { None } else { connect_timeout };
			let config = ureq::Agent::config_builder()
				.max_redirects(0)
				.http_status_as_error(false)
				.timeout_connect(connect_timeout)
				.timeout_recv_response(Some(WAIT + RESPONSE_MARGIN))
				.build();

			Ok(Self {
				agent: config.into(),
				url: url.to_owned(),
				running: hash_bytes(running),
				hub: None,
			})
		}

		/// The SHA-256 of the guest the app runs, as lowercase hex.
		#[must_use]
		pub fn running(&self) -> &str {
			&self.running
		}

		/// The `DevTools` hub that the server of the running guest wants to
		/// hear from, if it named one.
		#[must_use]
		pub fn hub(&self) -> Option<&str> {
			self.hub.as_deref()
		}

		/// Waits up to [`WAIT`] for a guest other than the running one. The
		/// returned guest counts as running from then on, so one that fails to
		/// start is not offered again; the next change is.
		///
		/// # Errors
		///
		/// Fails when the server is unreachable, answers with an unexpected
		/// status, or sends bytes that do not match their `ETag`.
		pub fn next_guest(&mut self) -> Result<Option<Vec<u8>>, CodePushError> {
			let url = format!("{}?after={}", self.url, self.running);
			let mut response = self
				.agent
				.get(&url)
				.call()
				.map_err(|error| CodePushError::Transport(error.to_string()))?;

			match response.status().as_u16() {
				204 => return Ok(None),
				200 => {}
				status => {
					return Err(CodePushError::Transport(format!(
						"HTTP {status} from {}",
						self.url
					)));
				}
			}

			let expected = response
				.headers()
				.get(ureq::http::header::ETAG)
				.and_then(|value| value.to_str().ok())
				.map(|value| value.trim_matches('"').to_owned())
				.ok_or_else(|| {
					CodePushError::Transport("the development guest has no ETag".to_owned())
				})?;
			let hub = response
				.headers()
				.get(HUB_HEADER)
				.and_then(|path| hub_url(&self.url, path.to_str().ok()?));
			let wasm = response
				.body_mut()
				.with_config()
				.limit(MAX_BUNDLE_BYTES)
				.read_to_vec()
				.map_err(|error| CodePushError::Transport(error.to_string()))?;
			let actual = hash_bytes(&wasm);

			if actual != expected {
				return Err(CodePushError::HashMismatch {
					path: self.url.clone(),
					expected,
					actual,
				});
			}

			self.running = actual;
			self.hub = hub;
			Ok(Some(wasm))
		}
	}

	/// The hub at `path` on the server of the guest at `guest`. Anything but
	/// a path would lead to another server, so it is no hub.
	fn hub_url(guest: &str, path: &str) -> Option<String> {
		let host = guest.find("://")? + "://".len();
		let end = guest[host..]
			.find('/')
			.map_or(guest.len(), |slash| host + slash);
		let is_path = path.starts_with('/')
			&& path
				.bytes()
				.all(|byte| byte.is_ascii_alphanumeric() || b"/-_.~".contains(&byte));
		is_path.then(|| format!("{}{}", &guest[..end], path.trim_end_matches('/')))
	}

	#[cfg(test)]
	mod tests {
		use std::io::BufRead as _;
		use std::io::BufReader;
		use std::io::Write as _;
		use std::net::TcpListener;
		use std::net::TcpStream;
		use std::thread::JoinHandle;

		use super::*;

		/// Answers one request per canned response, in order.
		fn serve(responses: Vec<Vec<u8>>) -> (String, JoinHandle<()>) {
			let listener = TcpListener::bind("127.0.0.1:0").unwrap();
			let url = format!(
				"http://{}/_leptoskit/dev/linux/guest",
				listener.local_addr().unwrap()
			);
			let server = std::thread::spawn(move || {
				for response in responses {
					let (mut stream, _) = listener.accept().unwrap();
					read_head(&stream);
					stream.write_all(&response).unwrap();
				}
			});
			(url, server)
		}

		/// Reads a request up to the blank line that ends its headers.
		fn read_head(stream: &TcpStream) {
			let mut reader = BufReader::new(stream);
			let mut line = String::new();

			while reader.read_line(&mut line).unwrap() > 0 && line != "\r\n" {
				line.clear();
			}
		}

		fn respond(status: &str, etag: Option<&str>, body: &[u8]) -> Vec<u8> {
			respond_with(status, etag, "", body)
		}

		fn respond_with(status: &str, etag: Option<&str>, headers: &str, body: &[u8]) -> Vec<u8> {
			let etag = etag.map_or_else(String::new, |etag| format!("ETag: \"{etag}\"\r\n"));
			let mut response = format!(
				"HTTP/1.1 {status}\r\nContent-Length: {}\r\n{etag}{headers}Connection: \
				 close\r\n\r\n",
				body.len()
			)
			.into_bytes();
			response.extend_from_slice(body);
			response
		}

		fn guest(wasm: &[u8]) -> Vec<u8> {
			respond("200 OK", Some(&hash_bytes(wasm)), wasm)
		}

		#[test]
		fn following_delivers_each_new_guest_and_retries_a_failing_server() {
			let (url, server) = serve(vec![
				respond("500 Internal Server Error", None, b""),
				respond("204 No Content", None, b""),
				guest(b"first"),
				guest(b"second"),
			]);
			let guests = follow(&url, b"running").unwrap();
			assert_eq!(
				guests.recv_timeout(Duration::from_secs(10)).unwrap(),
				b"first"
			);
			// Once nobody receives, the next guest ends the thread.
			drop(guests);
			server.join().unwrap();
		}

		#[test]
		fn an_invalid_url_or_no_url_is_not_followed() {
			assert!(follow("ftp://example.com/guest", b"").is_none());
			assert!(follow("http://example.com/guest?after=x", b"").is_none());

			if std::env::var_os(GUEST_ENV).is_none() {
				assert!(follow_environment(b"").is_none());
			}
		}

		#[test]
		fn a_guest_names_a_hub_on_its_own_server_only() {
			let (url, server) = serve(vec![
				respond_with(
					"200 OK",
					Some(&hash_bytes(b"first")),
					"Leptoskit-Devtools: /_leptoskit/dev/token/hub/after\r\n",
					b"first",
				),
				guest(b"second"),
			]);
			let mut guests = DevGuests::new(&url, b"running").unwrap();
			assert_eq!(guests.hub(), None);
			guests.next_guest().unwrap().unwrap();
			let server_url = url.strip_suffix("/_leptoskit/dev/linux/guest").unwrap();
			assert_eq!(
				guests.hub(),
				Some(&*format!("{server_url}/_leptoskit/dev/token/hub/after"))
			);
			// A guest whose server doesn't ask isn't reported.
			guests.next_guest().unwrap().unwrap();
			assert_eq!(guests.hub(), None);
			server.join().unwrap();

			for elsewhere in [
				"http://example.com/hub",
				"@example.com/hub",
				".example.com",
				"/hub?to=elsewhere",
				"/hub#part",
				"",
			] {
				assert_eq!(hub_url("http://127.0.0.1:1/guest", elsewhere), None);
			}

			assert_eq!(
				hub_url("http://[::1]:7350", "/hub/").as_deref(),
				Some("http://[::1]:7350/hub")
			);
		}

		#[test]
		fn a_guest_must_carry_the_etag_it_hashes_to() {
			let (url, server) = serve(vec![
				respond("200 OK", None, b"guest"),
				respond("200 OK", Some("0000"), b"guest"),
				respond("204 No Content", None, b""),
				guest(b"guest"),
			]);
			let mut guests = DevGuests::new(&url, b"running").unwrap();
			assert_eq!(guests.running(), hash_bytes(b"running"));

			let error = guests.next_guest().unwrap_err();
			assert!(error.to_string().contains("no ETag"), "{error}");
			let error = guests.next_guest().unwrap_err();
			assert!(
				matches!(error, CodePushError::HashMismatch { .. }),
				"{error}"
			);
			assert_eq!(guests.next_guest().unwrap(), None);
			assert_eq!(guests.next_guest().unwrap(), Some(b"guest".to_vec()));
			assert_eq!(guests.running(), hash_bytes(b"guest"));
			server.join().unwrap();
		}
	}
}
