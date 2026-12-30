//! The commands the console prints, written so they run as printed: on a
//! cloud other than the hosted one they name it with `--url`, and a deploy
//! first links the app's folder to the project the page is about, so
//! nothing depends on what the folder's `leptoskit.toml` already says.

use std::fmt::Write as _;

/// The hosted cloud, which `lk` talks to when no `--url` names another.
pub const HOSTED: &str = "cloud.leptoskit.dev";

/// ` --url <origin>` for the cloud at `host`, or nothing for the hosted
/// one. A loopback host is served over plain HTTP, as `serve --dev` does.
#[must_use]
pub fn url_flag(host: &str) -> String {
	if host.is_empty() || host == HOSTED {
		return String::new();
	}

	let local =
		host.starts_with("127.") || host.starts_with("localhost") || host.starts_with("[::1]");
	let scheme = if local { "http" } else { "https" };

	format!(" --url {scheme}://{host}")
}

/// Signs the terminal in to the cloud at `host`.
#[must_use]
pub fn login(host: &str) -> String {
	format!("lk cloud login{}", url_flag(host))
}

/// Makes a project in `organization` from the app in the folder and ships
/// it. `None` is the person's own organisation, `lk`'s default.
#[must_use]
pub fn launch(host: &str, organization: Option<&str>) -> String {
	let organization = organization.map_or_else(String::new, |slug| format!(" --org {slug}"));

	format!("lk cloud launch{organization}{}", url_flag(host))
}

/// Signs this terminal in, ties the app's folder to
/// `organization`/`project`, then ships it to `environment` (production
/// when `None`): the first ship from a computer, so a page that may be the
/// first thing someone reads never leads them to "You're not signed in".
#[must_use]
pub fn first_ship(
	host: &str,
	organization: &str,
	project: &str,
	environment: Option<&str>,
) -> Vec<String> {
	std::iter::once(login(host))
		.chain(deploy(host, organization, project, environment))
		.collect()
}

/// Ties the app's folder to `organization`/`project`, then ships it to
/// `environment` (production when `None`).
#[must_use]
pub fn deploy(
	host: &str,
	organization: &str,
	project: &str,
	environment: Option<&str>,
) -> Vec<String> {
	let environment = environment.map_or_else(String::new, |name| format!(" --environment {name}"));

	vec![
		format!(
			"lk cloud link --org {organization} --project {project}{}",
			url_flag(host)
		),
		format!("lk cloud deploy{environment}"),
	]
}

/// Where a command acts: this cloud, and the organisation, project and
/// environment a page is about. Its flags make a command run as printed
/// from any folder, whatever a `leptoskit.toml` there links to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Scope<'a> {
	/// The cloud's host, as the browser reached it.
	pub host: &'a str,
	/// The organisation's slug.
	pub organization: Option<&'a str>,
	/// The project's slug.
	pub project: Option<&'a str>,
	/// The environment's name; `None` is production, `lk`'s default.
	pub environment: Option<&'a str>,
}

impl Scope<'_> {
	/// The flags that name the scope: ` --org a --project b --environment c
	/// --url d`, each only where it's needed.
	#[must_use]
	pub fn flags(&self) -> String {
		let mut flags = String::new();

		if let Some(organization) = self.organization {
			let _ = write!(flags, " --org {organization}");
		}

		if let Some(project) = self.project {
			let _ = write!(flags, " --project {project}");
		}

		if let Some(environment) = self.environment {
			let _ = write!(flags, " --environment {environment}");
		}

		flags.push_str(&url_flag(self.host));

		flags
	}

	/// `command` with the scope's flags after it.
	#[must_use]
	pub fn command(&self, command: &str) -> String {
		format!("{command}{}", self.flags())
	}
}

/// A command cut where a line may break: between words, never inside a
/// flag and its value or a quoted phrase, so `--org acme` stays together
/// when a narrow screen wraps it.
#[must_use]
pub fn tokens(command: &str) -> Vec<String> {
	let mut words: Vec<String> = Vec::new();
	let mut quoted: Option<String> = None;

	for word in command.split(' ').filter(|word| !word.is_empty()) {
		if let Some(phrase) = quoted.as_mut() {
			phrase.push(' ');
			phrase.push_str(word);

			if word.ends_with('"') {
				words.push(quoted.take().unwrap_or_default());
			}

			continue;
		}

		if word.starts_with('"') && !(word.len() > 1 && word.ends_with('"')) {
			quoted = Some(word.to_owned());
			continue;
		}

		words.push(word.to_owned());
	}

	words.extend(quoted);

	let mut tokens: Vec<String> = Vec::new();

	for word in words {
		match tokens.last_mut() {
			Some(flag)
				if flag.starts_with('-') && !flag.contains(' ') && !word.starts_with('-') =>
			{
				flag.push(' ');
				flag.push_str(&word);
			}
			_ => tokens.push(word),
		}
	}

	tokens
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_hosted_cloud_needs_no_url() {
		assert_eq!(login("cloud.leptoskit.dev"), "lk cloud login");
		assert_eq!(launch(HOSTED, None), "lk cloud launch");
	}

	#[test]
	fn a_scope_names_only_what_it_needs() {
		let scope = Scope {
			host: HOSTED,
			organization: Some("acme"),
			project: Some("notes"),
			environment: None,
		};
		assert_eq!(
			scope.command("lk cloud status"),
			"lk cloud status --org acme --project notes"
		);

		let scope = Scope {
			host: "127.0.0.1:8080",
			environment: Some("staging"),
			..scope
		};
		assert_eq!(
			scope.command("lk cloud logs --follow"),
			"lk cloud logs --follow --org acme --project notes --environment staging --url \
			 http://127.0.0.1:8080"
		);
	}

	#[test]
	fn a_flag_keeps_its_value() {
		assert_eq!(
			tokens("lk cloud logs --follow --org acme --url https://x.dev"),
			[
				"lk",
				"cloud",
				"logs",
				"--follow",
				"--org acme",
				"--url https://x.dev"
			]
		);
		assert_eq!(
			tokens("lk cloud operator invite issue --note \"Beta group\" --url http://h"),
			[
				"lk",
				"cloud",
				"operator",
				"invite",
				"issue",
				"--note \"Beta group\"",
				"--url http://h"
			]
		);
		assert_eq!(
			tokens("lk cloud rollback <number>"),
			["lk", "cloud", "rollback", "<number>"]
		);
	}

	#[test]
	fn another_cloud_is_named() {
		assert_eq!(
			login("127.0.0.1:8080"),
			"lk cloud login --url http://127.0.0.1:8080"
		);
		assert_eq!(
			launch("cloud.example.com", Some("acme")),
			"lk cloud launch --org acme --url https://cloud.example.com"
		);
		assert_eq!(
			deploy("cloud.example.com", "ana", "notes", Some("staging")),
			[
				"lk cloud link --org ana --project notes --url https://cloud.example.com",
				"lk cloud deploy --environment staging",
			]
		);
	}
}
