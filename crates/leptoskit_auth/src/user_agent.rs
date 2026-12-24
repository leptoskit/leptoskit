//! Reading a `User-Agent` header for the list of devices: the browser and
//! its version, the operating system, and the kind of device. Browsers
//! carry the tokens of the browsers they're built on (Edge's says `Chrome/`
//! and `Safari/` too), so the most specific token wins.

use crate::DeviceKind;

/// What a `User-Agent` says about the device it came from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Agent {
	/// The browser, such as "Chrome".
	pub browser: Option<&'static str>,
	/// Its version, as it gave it.
	pub version: Option<String>,
	/// The operating system, such as "macOS".
	pub os: Option<&'static str>,
	/// What kind of device it is.
	pub kind: DeviceKind,
}

/// Browsers by their own token, most specific first.
const BROWSERS: &[(&str, &str)] = &[
	("Electron/", "Electron"),
	("EdgiOS/", "Edge"),
	("EdgA/", "Edge"),
	("Edg/", "Edge"),
	("Edge/", "Edge"),
	("OPiOS/", "Opera"),
	("OPR/", "Opera"),
	("SamsungBrowser/", "Samsung Internet"),
	("Vivaldi/", "Vivaldi"),
	("YaBrowser/", "Yandex Browser"),
	("DuckDuckGo/", "DuckDuckGo"),
	("FxiOS/", "Firefox"),
	("Firefox/", "Firefox"),
	("CriOS/", "Chrome"),
	("Chromium/", "Chromium"),
	("Chrome/", "Chrome"),
];

/// Operating systems by their token, most specific first: an iPhone's agent
/// says "like Mac OS X", and Android's and Chromebooks' say "Linux".
const SYSTEMS: &[(&str, &str)] = &[
	("iPhone", "iOS"),
	("iPod", "iOS"),
	("iPad", "iPadOS"),
	("Android", "Android"),
	("CrOS", "ChromeOS"),
	("Windows", "Windows"),
	("Macintosh", "macOS"),
	("Mac OS X", "macOS"),
	("Linux", "Linux"),
];

/// The longest version kept, in characters.
const VERSION_LENGTH: usize = 32;

impl Agent {
	/// Reads `agent`.
	pub(crate) fn parse(agent: &str) -> Self {
		let token = BROWSERS
			.iter()
			.find(|(token, _)| agent.contains(token))
			.map(|(token, name)| (*name, version_after(agent, token)));
		// Safari names its version apart from its own token.
		let safari = || {
			(agent.contains("Safari/") && agent.contains("Version/"))
				.then(|| ("Safari", version_after(agent, "Version/")))
		};
		let (browser, version) = token.or_else(safari).unzip();
		let os = SYSTEMS
			.iter()
			.find(|(token, _)| agent.contains(token))
			.map(|(_, name)| *name);

		Self {
			browser,
			version: version.flatten(),
			os,
			kind: kind(agent, os),
		}
	}
}

/// The version that follows `token`, such as `131.0` after `Firefox/`.
fn version_after(agent: &str, token: &str) -> Option<String> {
	let start = agent.find(token)? + token.len();
	let version: String = agent[start..]
		.chars()
		.take_while(|character| character.is_ascii_alphanumeric() || *character == '.')
		.take(VERSION_LENGTH)
		.collect();

	(!version.is_empty()).then_some(version)
}

/// What kind of device `agent`, on `os`, is.
fn kind(agent: &str, os: Option<&str>) -> DeviceKind {
	let mobile = agent.contains("Mobi");

	match os {
		Some("iOS") => DeviceKind::Phone,
		// Android phones say "Mobile"; its tablets don't.
		Some("Android") if mobile => DeviceKind::Phone,
		Some("iPadOS" | "Android") => DeviceKind::Tablet,

		Some(_) if mobile => DeviceKind::Phone,
		Some(_) => DeviceKind::Desktop,
		None => DeviceKind::Unknown,
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn agent(browser: &'static str, version: &str, os: &'static str, kind: DeviceKind) -> Agent {
		Agent {
			browser: Some(browser),
			version: Some(version.to_owned()),
			os: Some(os),
			kind,
		}
	}

	#[test]
	fn browsers_systems_and_kinds_are_read() {
		for (header, expected) in [
			(
				"Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like \
				 Gecko) Chrome/131.0.0.0 Safari/537.36",
				agent("Chrome", "131.0.0.0", "macOS", DeviceKind::Desktop),
			),
			(
				"Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) \
				 Chrome/131.0.0.0 Safari/537.36 Edg/131.0.2903.86",
				agent("Edge", "131.0.2903.86", "Windows", DeviceKind::Desktop),
			),
			(
				"Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) \
				 Chrome/130.0.0.0 Safari/537.36 OPR/115.0.0.0",
				agent("Opera", "115.0.0.0", "Windows", DeviceKind::Desktop),
			),
			(
				"Mozilla/5.0 (X11; Linux x86_64; rv:133.0) Gecko/20100101 Firefox/133.0",
				agent("Firefox", "133.0", "Linux", DeviceKind::Desktop),
			),
			(
				"Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 \
				 (KHTML, like Gecko) Version/18.1 Mobile/15E148 Safari/604.1",
				agent("Safari", "18.1", "iOS", DeviceKind::Phone),
			),
			(
				"Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 \
				 (KHTML, like Gecko) CriOS/131.0.6778.73 Mobile/15E148 Safari/604.1",
				agent("Chrome", "131.0.6778.73", "iOS", DeviceKind::Phone),
			),
			(
				"Mozilla/5.0 (iPad; CPU OS 17_7 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like \
				 Gecko) Version/17.7 Mobile/15E148 Safari/604.1",
				agent("Safari", "17.7", "iPadOS", DeviceKind::Tablet),
			),
			(
				"Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) \
				 Chrome/131.0.0.0 Mobile Safari/537.36",
				agent("Chrome", "131.0.0.0", "Android", DeviceKind::Phone),
			),
			(
				"Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) \
				 Chrome/131.0.0.0 Safari/537.36",
				agent("Chrome", "131.0.0.0", "Android", DeviceKind::Tablet),
			),
			(
				"Mozilla/5.0 (Linux; Android 14; SAMSUNG SM-S918B) AppleWebKit/537.36 (KHTML, like \
				 Gecko) SamsungBrowser/26.0 Chrome/122.0.0.0 Mobile Safari/537.36",
				agent("Samsung Internet", "26.0", "Android", DeviceKind::Phone),
			),
			(
				"Mozilla/5.0 (X11; CrOS x86_64 14541.0.0) AppleWebKit/537.36 (KHTML, like Gecko) \
				 Chrome/131.0.0.0 Safari/537.36",
				agent("Chrome", "131.0.0.0", "ChromeOS", DeviceKind::Desktop),
			),
			(
				"Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like \
				 Gecko) Notes/1.2.0 Chrome/130.0.6723.137 Electron/33.2.1 Safari/537.36",
				agent("Electron", "33.2.1", "macOS", DeviceKind::Desktop),
			),
			("curl/8.0", Agent::default()),
			("", Agent::default()),
		] {
			assert_eq!(Agent::parse(header), expected, "{header}");
		}
	}

	#[test]
	fn versions_are_bounded() {
		let long = format!("Firefox/{}", "9".repeat(100));
		assert_eq!(Agent::parse(&long).version.unwrap().len(), VERSION_LENGTH);
		assert_eq!(Agent::parse("Firefox/").version, None);
		assert_eq!(
			Agent::parse("Firefox/1.0<script>").version.as_deref(),
			Some("1.0")
		);
	}
}
