//! The APM plugin, `[infra.plugins.apm]`: its read-only evidence, and its
//! bindings' names.
//!
//! The plugin was `[infra.plugins.analytics]`, with `LEPTOSKIT_ANALYTICS_*`
//! bindings, until it was told apart from product analytics. For one
//! release the old names are still accepted with a warning, and generated
//! configuration writes both, so an app still on the previous
//! `leptoskit_apm` reads its settings. Drop [`old_name`] after that release.
//!
//! Read-only agent access returns one instance's evidence and preserves
//! that limitation instead of inventing a fleet aggregate.
use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use leptoskit_apm::Evidence;
use leptoskit_config::infra::ManagedInfraConfig as InfraConfig;

/// The read key the operator supplies.
pub(crate) const READ_KEY: &str = "LEPTOSKIT_APM_READ_KEY";
/// The write key the operator supplies for an explicit collector.
pub(crate) const WRITE_KEY: &str = "LEPTOSKIT_APM_WRITE_KEY";

/// The name a `LEPTOSKIT_APM*` binding had before the rename.
pub(crate) fn old_name(name: &str) -> Option<String> {
	name.strip_prefix("LEPTOSKIT_APM")
		.map(|rest| format!("LEPTOSKIT_ANALYTICS{rest}"))
}

/// `name` and, for one release, its old name.
pub(crate) fn names(name: &str) -> impl Iterator<Item = String> {
	std::iter::once(name.to_owned()).chain(old_name(name))
}

/// A setting from the operator's environment, under `name` or else its old
/// name, saying which name to use when it's the old one. Empty counts as
/// unset.
pub(crate) fn from_env(name: &str) -> Option<String> {
	let set = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
	set(name).or_else(|| {
		let old = old_name(name)?;
		let value = set(&old)?;
		eprintln!("warning: {old} is now {name}; the old name is accepted until the next release");
		Some(value)
	})
}

pub(super) fn query(c: &InfraConfig) -> Result<()> {
	let plugin = c
		.plugins
		.apm()
		.context("enable [infra.plugins.apm] first")?;
	let key = from_env(READ_KEY)
		.with_context(|| format!("set {READ_KEY}; this is a read-only APM credential"))?;
	let evidence = fetch(&format!("https://{}/_leptoskit/analytics", c.domain), &key)?;
	ensure!(
		evidence.snapshot.resource.service == c.name
			&& evidence.snapshot.resource.environment == plugin.environment,
		"APM identity differs from the selected service/environment"
	);
	println!("{}", serde_json::to_string_pretty(&evidence)?);
	Ok(())
}

fn fetch(url: &str, key: &str) -> Result<Evidence> {
	ensure!(
		(32..=256).contains(&key.len()) && key.bytes().all(|b| (33..127).contains(&b)),
		"invalid APM read key"
	);
	let agent: ureq::Agent = ureq::Agent::config_builder()
		.timeout_global(Some(std::time::Duration::from_secs(10)))
		.max_redirects(0)
		.build()
		.into();
	let mut response = agent
		.get(url)
		.header("Authorization", format!("Bearer {key}"))
		.call()
		.map_err(|_| {
			anyhow::anyhow!("APM request failed; check the read key, app integration and network")
		})?;
	ensure!(response.status() == 200, "APM API did not return evidence");
	let body = response
		.body_mut()
		.with_config()
		.limit(16 * 1024 * 1024)
		.read_to_string()
		.context("couldn't read bounded APM response")?;
	let evidence: Evidence =
		serde_json::from_str(&body).context("invalid APM evidence response")?;
	ensure!(
		evidence.snapshot.format_version == 1,
		"unsupported APM format version"
	);

	ensure!(
		!evidence.infrastructure_changes_authorized,
		"APM cannot authorize infrastructure changes"
	);
	Ok(evidence)
}

#[cfg(test)]
mod tests {
	use std::io::BufRead as _;
	use std::io::Write as _;
	use std::net::TcpListener;

	use super::*;

	#[test]
	fn a_binding_s_old_name_is_its_analytics_name() {
		assert_eq!(
			old_name(READ_KEY).as_deref(),
			Some("LEPTOSKIT_ANALYTICS_READ_KEY")
		);
		assert_eq!(
			old_name("LEPTOSKIT_APM").as_deref(),
			Some("LEPTOSKIT_ANALYTICS")
		);
		assert_eq!(old_name("LEPTOSKIT_RELEASE"), None);
		assert_eq!(
			names(WRITE_KEY).collect::<Vec<_>>(),
			["LEPTOSKIT_APM_WRITE_KEY", "LEPTOSKIT_ANALYTICS_WRITE_KEY"]
		);
	}

	#[test]
	fn a_redirect_is_not_followed_and_credentials_are_not_in_the_error() {
		let listener = TcpListener::bind("127.0.0.1:0").unwrap();
		let address = listener.local_addr().unwrap();
		let key = "test-only-analytics-read-key-0123456789";
		let server = std::thread::spawn(move || {
			let (mut socket, _) = listener.accept().unwrap();
			socket
				.set_read_timeout(Some(std::time::Duration::from_secs(5)))
				.unwrap();
			let mut reader = std::io::BufReader::new(&socket);
			let mut request = String::new();
			loop {
				let mut line = String::new();
				if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
					break;
				}

				request.push_str(&line);
			}

			let request = request.to_ascii_lowercase();
			assert!(request.contains(&format!("authorization: bearer {key}")));
			socket.write_all(b"HTTP/1.1 302 Found\r\nLocation: https://must-not-follow.example/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
		});
		let error = fetch(&format!("http://{address}/_leptoskit/analytics"), key).unwrap_err();
		assert!(!error.to_string().contains(key));
		server.join().unwrap();
	}
}
