//! Reaching addresses an organization gave, such as its single sign-on
//! provider's issuer: only public ones, over `https`, so an organization's
//! admin can't point the server at itself or at the network it runs in.
//!
//! The same rules as the identity provider's client metadata documents in
//! `leptoskit_idp`: special-use addresses ([RFC 6890]) are refused whether a
//! URL names them or a name resolves to them, which also stops a name that
//! resolves to a public address once and a private one the next time.
//!
//! [RFC 6890]: https://www.rfc-editor.org/rfc/rfc6890

use std::net::IpAddr;
use std::net::Ipv4Addr;
use std::net::SocketAddr;

/// Whether `ip` is an address on the internet at large, not a special-use
/// one: loopback, private, link-local (cloud metadata services among
/// them), shared, documentation, multicast, or one that tunnels to any of
/// those.
pub(crate) fn is_public(ip: IpAddr) -> bool {
	match ip.to_canonical() {
		IpAddr::V4(ip) => is_public_v4(ip),
		IpAddr::V6(ip) => {
			let s = ip.segments();
			let special = s[..6] == [0; 6]
				// NAT64, which reaches IPv4 addresses that may be private.
				|| (s[0] == 0x64 && s[1] == 0xff9b)
				// Discard-only.
				|| (s[0] == 0x100 && s[1..4] == [0; 3])
				// IETF protocol assignments, Teredo among them.
				|| (s[0] == 0x2001 && s[1] < 0x200)
				// Documentation.
				|| (s[0] == 0x2001 && s[1] == 0xdb8)
				|| (s[0] == 0x3fff && s[1] < 0x1000)
				// 6to4, which reaches IPv4 addresses that may be private.
				|| s[0] == 0x2002
				// Unique local, link-local, the old site-local, multicast.
				|| (s[0] & 0xfe00) == 0xfc00
				|| (s[0] & 0xffc0) == 0xfe80
				|| (s[0] & 0xffc0) == 0xfec0
				|| (s[0] & 0xff00) == 0xff00;
			!special
		}
	}
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
	let [a, b, c, _] = ip.octets();
	let special = a == 0
		|| a == 10
		|| a == 127
		// Multicast, reserved, and broadcast.
		|| a >= 224
		// Shared address space, for carrier-grade NAT.
		|| (a == 100 && (64..128).contains(&b))
		|| (a == 169 && b == 254)
		|| (a == 172 && (16..32).contains(&b))
		|| (a == 192 && b == 168)
		// IETF protocol assignments, documentation, and the 6to4 relay.
		|| (a == 192 && b == 0 && (c == 0 || c == 2))
		|| (a == 192 && b == 88 && c == 99)
		// Benchmarking, and documentation.
		|| (a == 198 && (b == 18 || b == 19))
		|| (a == 198 && b == 51 && c == 100)
		|| (a == 203 && b == 0 && c == 113);
	!special
}

/// Why `url` may not be fetched: it isn't `https`, has a user or a
/// password, or names a special-use address or `localhost`. `None` when it
/// may be, as far as the URL itself says; its name's addresses are checked
/// when it's resolved.
pub(crate) fn refusal(url: &str) -> Option<&'static str> {
	let Ok(url) = url::Url::parse(url) else {
		return Some("isn't a URL");
	};

	if url.scheme() != "https" {
		return Some("isn't https");
	}

	if !url.username().is_empty() || url.password().is_some() {
		return Some("can't have a user or a password");
	}

	let public = match url.host() {
		Some(url::Host::Ipv4(ip)) => is_public(IpAddr::V4(ip)),
		Some(url::Host::Ipv6(ip)) => is_public(IpAddr::V6(ip)),
		Some(url::Host::Domain(name)) => {
			let name = name.trim_end_matches('.').to_ascii_lowercase();
			name != "localhost" && !name.ends_with(".localhost")
		}
		None => false,
	};

	(!public).then_some("names an address that isn't on the public internet")
}

/// Resolves names to their public addresses only.
pub(crate) struct PublicOnly;

impl reqwest::dns::Resolve for PublicOnly {
	fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
		Box::pin(async move {
			let host = name.as_str().to_owned();
			let addresses: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), 0))
				.await?
				.filter(|address| is_public(address.ip()))
				.collect();

			if addresses.is_empty() {
				return Err(format!("{host} has no public address").into());
			}

			let addresses: reqwest::dns::Addrs = Box::new(addresses.into_iter());
			Ok(addresses)
		})
	}
}

#[cfg(test)]
mod tests {
	use super::is_public;
	use super::refusal;

	#[test]
	fn only_public_addresses_are_public() {
		for public in ["93.184.215.14", "1.1.1.1", "2606:4700::6810:84e5"] {
			assert!(is_public(public.parse().unwrap()), "{public}");
		}

		for special in [
			"127.0.0.1",
			"10.1.2.3",
			"172.16.0.1",
			"192.168.1.1",
			"169.254.169.254",
			"100.64.0.1",
			"0.0.0.0",
			"::1",
			"fd00::1",
			"fe80::1",
			"::ffff:169.254.169.254",
			"64:ff9b::a00:1",
			"2002:a00:1::",
		] {
			assert!(!is_public(special.parse().unwrap()), "{special}");
		}
	}

	#[test]
	fn urls_must_be_https_and_name_a_public_host() {
		assert_eq!(refusal("https://acme.okta.com/oauth2/default"), None);
		assert!(refusal("http://acme.okta.com").is_some());
		assert!(refusal("https://user:pass@acme.okta.com").is_some());
		assert!(refusal("https://localhost:8443").is_some());
		assert!(refusal("https://idp.localhost").is_some());
		assert!(refusal("https://169.254.169.254/latest").is_some());
		assert!(refusal("https://[::1]/").is_some());
		assert!(refusal("https://10.0.0.5/").is_some());

		assert!(refusal("not a url").is_some());
	}
}
