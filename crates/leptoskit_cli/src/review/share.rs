//! `leptoskit review --share`: a link that opens anywhere.
//!
//! The review calls a relay, `LeptosKit` Cloud's or one of your own, and gets
//! an address there for its page and for each version. This computer listens on nothing new. The address and the
//! link's token are kept beside the review, so the link in a pull request
//! still works after the command, or the computer, starts again.

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;

use anyhow::Context as _;
use anyhow::Result;
use leptoskit_relay::Key;
use leptoskit_relay::client;
use leptoskit_relay::client::Event;
use leptoskit_relay::client::Origin;
use leptoskit_relay::client::Pass;
use leptoskit_relay::client::Token;
use leptoskit_relay::client::Tunnel;
use leptoskit_relay::server::Options;
use leptoskit_relay::server::Relay;
use leptoskit_relay::server::SharedSecret;
use serde::Deserialize;
use serde::Serialize;

use super::address::Addresses;
use super::address::Public;

/// The relay to use, such as `https://reviews.example.com`.
const RELAY: &str = "LEPTOSKIT_RELAY";
/// What lets this computer in there.
const RELAY_TOKEN: &str = "LEPTOSKIT_RELAY_TOKEN";

/// What makes a link: the address, and the token in it.
pub(super) struct Link {
	key: Key,
	/// The token that lets people in.
	pub(super) token: String,
}

#[derive(Serialize, Deserialize)]
struct Kept {
	key: String,
	token: String,
}

impl Link {
	/// The link in a file, or a new one that is then kept there.
	pub(super) fn kept(file: &Path) -> Result<Self> {
		let kept = std::fs::read(file)
			.ok()
			.and_then(|text| serde_json::from_slice::<Kept>(&text).ok())
			.filter(|kept| !kept.token.is_empty())
			.and_then(|kept| {
				Some(Self {
					key: kept.key.parse().ok()?,
					token: kept.token,
				})
			});

		if let Some(link) = kept {
			return Ok(link);
		}

		let link = Self {
			key: Key::fresh().context("couldn't make the link's address")?,
			token: leptoskit_codepush::dev::fresh_token()
				.context("couldn't make the link's token")?,
		};
		let text = serde_json::to_vec_pretty(&Kept {
			key: link.key.expose(),
			token: link.token.clone(),
		})?;

		if let Some(parent) = file.parent() {
			std::fs::create_dir_all(parent)
				.with_context(|| format!("couldn't create {}", parent.display()))?;
		}

		super::write_private(file, &text)?;
		Ok(link)
	}
}

/// Whose relay to use.
#[derive(Clone)]
enum Via {
	/// The one the environment names.
	Own(Pass),
	/// The cloud's, with what `leptoskit cloud login` keeps.
	Cloud,
}

impl Via {
	/// Reads the environment through `vars`.
	fn from_vars(vars: impl Fn(&str) -> Option<String>) -> Result<Self> {
		let set = |name: &str| vars(name).filter(|value| !value.trim().is_empty());

		match (set(RELAY), set(RELAY_TOKEN)) {
			(Some(relay), Some(token)) => {
				let relay = secure(&relay).with_context(|| {
					format!(
						"{RELAY} has to be an https address, such as https://reviews.example.com"
					)
				})?;
				Ok(Self::Own(Pass {
					relay,
					token: Token::new(token),
				}))
			}
			(None, None) => Ok(Self::Cloud),
			(Some(_), None) => anyhow::bail!("set {RELAY_TOKEN} to the secret of {RELAY}"),
			(None, Some(_)) => anyhow::bail!("set {RELAY} to the relay {RELAY_TOKEN} is for"),
		}
	}

	/// What the next call takes with it.
	async fn pass(self) -> Result<Pass, String> {
		match self {
			Self::Own(pass) => Ok(pass),
			Self::Cloud => {
				let ticket = tokio::task::spawn_blocking(crate::cloud::share_review)
					.await
					.map_err(|error| error.to_string())?
					.map_err(|error| why(&error))?;
				let relay = secure(&ticket.relay)
					.ok_or("LeptosKit Cloud named a relay without a secure address")?;
				Ok(Pass {
					relay,
					token: Token::new(ticket.ticket),
				})
			}
		}
	}
}

/// Why the cloud can't share a review, and what else can.
fn why(error: &anyhow::Error) -> String {
	format!(
		"{error:#} (--share uses LeptosKit Cloud's relay. To use your own, set {RELAY} and \
		 {RELAY_TOKEN})"
	)
}

/// `address`, when what goes there can't be read on the way.
fn secure(address: &str) -> Option<url::Url> {
	address.parse().ok().filter(|url: &url::Url| {
		let is_here = url.host_str().is_some_and(|host| {
			matches!(host, "localhost" | "127.0.0.1") || host.ends_with(".localhost")
		});
		url.scheme() == "https" || (url.scheme() == "http" && is_here)
	})
}

/// Gets the review its public addresses.
pub(super) async fn open(link: &Link, addresses: &mut Addresses) -> Result<Tunnel> {
	let via = Via::from_vars(|name| std::env::var(name).ok())?;
	let origin = |name: &str, address: SocketAddr| Origin {
		name: name.to_owned(),
		// It may listen on every address of this computer.
		address: SocketAddr::new(std::net::Ipv4Addr::LOCALHOST.into(), address.port()),
	};
	// The cloud whose relay it is also knows who may come in.
	let door = match via {
		Via::Own(_) => None,
		Via::Cloud => Some(
			tokio::task::spawn_blocking(crate::cloud::Door::find)
				.await
				.context("couldn't ask LeptosKit Cloud")?
				.map_err(|error| anyhow::anyhow!(why(&error)))?,
		),
	};
	let tunnel = client::open(client::Options {
		passes: Arc::new(move || Box::pin(via.clone().pass())),
		key: link.key.clone(),
		origins: vec![
			origin("", addresses.page),
			origin("before", addresses.before),
			origin("after", addresses.after),
		],
	})
	.await
	.context("couldn't share the review")?;
	let named = |name: &str| tunnel.origin(name).unwrap_or_default().to_owned();
	addresses.public = Some(Public {
		page: named(""),
		before: named("before"),
		after: named("after"),
		door,
	});
	Ok(tunnel)
}

/// Keeps the public addresses answering, and says when they don't.
pub(super) async fn serve(tunnel: Tunnel) {
	let mut told = false;
	tunnel
		.serve(move |event| match event {
			Event::Failed(error) if !told => {
				told = true;
				crate::ui::warning(format_args!(
					"the shared link doesn't answer right now, and is tried again until it does: \
					 {error}"
				));
			}
			// Most breaks are over before anybody would notice.
			Event::Lost | Event::Failed(_) => {}
			Event::Back => {
				if std::mem::take(&mut told) {
					anstream::println!("The shared link answers again.");
				}
			}
		})
		.await;
}

/// Runs `leptoskit review relay`.
pub(super) fn relay(base: url::Url, listen: SocketAddr) -> Result<()> {
	let secret = std::env::var(RELAY_TOKEN)
		.ok()
		.filter(|secret| secret.len() >= 16)
		.with_context(|| {
			format!("set {RELAY_TOKEN} to a secret of 16 characters or more, for the computers that may use this relay")
		})?;
	anyhow::ensure!(
		matches!(base.scheme(), "http" | "https")
			&& matches!(base.host(), Some(url::Host::Domain(_))),
		"give the address people use, such as https://reviews.example.com"
	);
	let runtime = tokio::runtime::Runtime::new().context("couldn't start the async runtime")?;
	runtime.block_on(async {
		let listener = tokio::net::TcpListener::bind(listen)
			.await
			.with_context(|| format!("couldn't listen on {listen}"))?;
		let domain = base.host_str().unwrap_or_default().to_owned();
		let relay = Relay::new(Options::new(base), SharedSecret::new(secret));
		crate::ui::heading("relay", format_args!("{listen}"));
		anstream::println!(
			"Send {domain} and *.{domain} here, with TLS in front. Reviews reach it with {RELAY} \
			 and {RELAY_TOKEN}."
		);
		axum::serve(listener, relay.router())
			.with_graceful_shutdown(leptoskit_axum::shutdown_signal())
			.await
			.context("the relay stopped")
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_link_is_the_same_the_next_time() {
		let dir = tempfile::tempdir().unwrap();
		let file = dir.path().join("links/calmer-home.json");
		let first = Link::kept(&file).unwrap();
		let second = Link::kept(&file).unwrap();
		assert_eq!(first.token, second.token);
		assert_eq!(first.key, second.key);

		#[cfg(unix)]
		{
			use std::os::unix::fs::PermissionsExt as _;
			let mode = std::fs::metadata(&file).unwrap().permissions().mode();
			assert_eq!(mode & 0o777, 0o600);
		}

		std::fs::write(&file, "{}").unwrap();
		assert_ne!(Link::kept(&file).unwrap().token, first.token);
	}

	#[test]
	fn the_environments_relay_goes_before_the_clouds() {
		let via = |relay: &'static str, token: &'static str| {
			Via::from_vars(move |name| {
				let value = if name == RELAY { relay } else { token };
				(!value.is_empty()).then(|| value.to_owned())
			})
		};
		assert!(matches!(via("", "").unwrap(), Via::Cloud));
		assert!(matches!(
			via("https://reviews.example.com", "secret").unwrap(),
			Via::Own(pass) if pass.relay.as_str() == "https://reviews.example.com/"
		));

		for (relay, token, named) in [
			("https://reviews.example.com", "", RELAY_TOKEN),
			("", "secret", RELAY),
			("http://reviews.example.com", "secret", RELAY),
			("reviews.example.com", "secret", RELAY),
		] {
			let error = via(relay, token).err().expect(relay).to_string();
			assert!(error.contains(named), "{error}");
		}
	}

	#[test]
	fn a_ticket_only_goes_where_nobody_can_read_it() {
		assert!(secure("https://relay.apps.example.com").is_some());
		assert!(secure("http://relay.apps.localhost:7360").is_some());
		assert!(secure("http://relay.apps.example.com").is_none());
		assert!(secure("http://notlocalhost").is_none());
	}
}
