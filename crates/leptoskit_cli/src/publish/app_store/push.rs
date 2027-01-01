//! Push for an iPhone app at Apple: the Push Notifications capability of
//! its bundle ID, and the provisioning profile that replaces the one Apple
//! makes invalid when the capability is turned on.
//!
//! Without `--apply` the command only reads, and lists what it would
//! change. With it, it adds the capability and creates one profile. It
//! deletes nothing: the old profile stays at Apple, invalid, until someone
//! removes it there.

#[cfg(test)]
mod tests;

use std::io::Write;
use std::path::Path;
use std::path::PathBuf;

use anyhow::Context as _;
use anyhow::Result;
use anyhow::bail;
use anyhow::ensure;
use base64::Engine as _;
use leptoskit_config::LeptoskitConfig;
use serde_json::Value;
use serde_json::json;

use super::API;
use super::AppStore;
use super::Key;
use super::filter;
use crate::native::signing::IOS_PROVISIONING_PROFILE;
use crate::native::signing::outside_repository;
use crate::native::signing::write_private;
use crate::publish::Credentials;
use crate::publish::http::Http;

/// What Apple calls the capability.
const PUSH: &str = "PUSH_NOTIFICATIONS";

/// The most Apple lists in one answer.
const PAGE: usize = 200;

/// The state of a profile that signs.
const ACTIVE: &str = "ACTIVE";

/// The state of a profile whose bundle ID changed after it was made.
const INVALID: &str = "INVALID";

/// The kind of provisioning profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum ProfileKind {
	/// For the App Store and TestFlight.
	AppStore,
	/// For the devices registered with the team, to hand a build round.
	AdHoc,
	/// For a developer's own devices.
	Development,
}

impl ProfileKind {
	const fn api(self) -> &'static str {
		match self {
			Self::AppStore => "IOS_APP_STORE",
			Self::AdHoc => "IOS_APP_ADHOC",
			Self::Development => "IOS_APP_DEVELOPMENT",
		}
	}

	/// Whether the profile lists the devices it runs on.
	const fn lists_devices(self) -> bool {
		!matches!(self, Self::AppStore)
	}
}

/// How a profile's kind reads in a sentence.
fn kind_name(api: &str) -> &str {
	match api {
		"IOS_APP_STORE" => "App Store",
		"IOS_APP_ADHOC" => "ad hoc",
		"IOS_APP_DEVELOPMENT" => "development",
		other => other,
	}
}

/// Turns on push for the app's bundle ID at Apple and makes the
/// provisioning profile that replaces the one this makes invalid. Lists the
/// changes and makes none, unless `--apply` is given.
#[derive(Debug, clap::Args)]
pub struct PushSetup {
	/// The app's bundle ID. Defaults to `native.package_id`.
	#[arg(long)]
	bundle_id: Option<String>,
	/// The kind of provisioning profile to replace.
	#[arg(long, value_enum, default_value = "app-store")]
	profile_type: ProfileKind,
	/// The name or UUID of the profile to replace, when the bundle ID has
	/// more than one of this kind.
	#[arg(long)]
	profile: Option<String>,
	/// What to call the new profile. Defaults to the old one's name
	/// followed by ` (push)`.
	#[arg(long)]
	new_profile_name: Option<String>,
	/// Where to write the new profile's `.mobileprovision` file, outside the
	/// repository. A file that is there already is never overwritten.
	#[arg(long)]
	out: Option<PathBuf>,
	/// Make the changes at Apple. Without it they are only listed.
	#[arg(long)]
	apply: bool,
	/// Existing publish credentials file, as an alternative to the environment.
	#[arg(long)]
	credentials: Option<PathBuf>,
}

/// A bundle ID, as Apple has it.
#[derive(Debug)]
struct BundleId {
	id: String,
	identifier: String,
}

/// A provisioning profile, as Apple lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Profile {
	id: String,
	name: String,
	uuid: String,
	kind: String,
	state: String,
	/// The day it expires, when Apple says.
	expires: Option<String>,
}

impl Profile {
	fn read(data: &Value) -> Result<Self> {
		let attributes = &data["attributes"];
		let text = |name: &str| {
			attributes[name]
				.as_str()
				.map(str::to_owned)
				.with_context(|| format!("Apple listed a provisioning profile without its {name}"))
		};

		Ok(Self {
			id: data["id"]
				.as_str()
				.context("Apple listed a provisioning profile without an ID")?
				.to_owned(),
			name: text("name")?,
			uuid: text("uuid")?,
			kind: text("profileType")?,
			state: text("profileState")?,
			expires: attributes["expirationDate"]
				.as_str()
				.map(|date| date.split('T').next().unwrap_or(date).to_owned()),
		})
	}

	fn is(&self, state: &str) -> bool {
		self.state == state
	}

	fn describe(&self) -> String {
		let expires = self
			.expires
			.as_ref()
			.map_or_else(String::new, |day| format!(", expires {day}"));

		format!(
			"\"{}\" ({}, {}{expires})",
			self.name,
			kind_name(&self.kind),
			self.uuid
		)
	}
}

/// The profile to create.
#[derive(Debug)]
struct Replacement {
	old: Profile,
	name: String,
	certificates: Vec<String>,
	devices: Vec<String>,
}

/// What a run found, and so what it would change.
#[derive(Debug)]
struct Plan {
	bundle: BundleId,
	/// Whether push has to be turned on.
	enable: bool,
	/// The profiles that turning push on makes invalid.
	invalidated: Vec<Profile>,
	/// The profile to create, when one is needed.
	replacement: Option<Replacement>,
	/// The profile that already signs with push, when nothing is needed.
	ready: Option<Profile>,
}

impl Plan {
	fn changes(&self) -> usize {
		usize::from(self.enable) + usize::from(self.replacement.is_some())
	}
}

impl AppStore<'_> {
	/// Every item of a list, following Apple's pages.
	fn all(&self, path: &str, action: &str) -> Result<Vec<Value>> {
		let mut items = Vec::new();
		let mut next = Some(path.to_owned());

		while let Some(path) = next {
			let page = self.json("GET", &path, None, action)?;

			items.extend(page["data"].as_array().into_iter().flatten().cloned());

			next = match page["links"]["next"].as_str() {
				// The key is sent to Apple's own address and no other.
				Some(link) => Some(
					link.strip_prefix(&self.api)
						.filter(|path| path.starts_with('/'))
						.with_context(|| {
							format!("{action}: Apple's next page is at another address")
						})?
						.to_owned(),
				),
				None => None,
			};
		}

		Ok(items)
	}

	/// The iPhone bundle ID that is exactly `identifier`.
	fn bundle_id(&self, identifier: &str) -> Result<BundleId> {
		let found = self.all(
			&format!(
				"/v1/bundleIds?{}={identifier}&{}=identifier,platform&limit={PAGE}",
				filter("filter[identifier]"),
				filter("fields[bundleIds]")
			),
			"reading the bundle ID",
		)?;

		// Apple's filter also answers the IDs that only start with it.
		let id = found
			.iter()
			.find(|bundle| {
				bundle["attributes"]["identifier"].as_str() == Some(identifier)
					&& bundle["attributes"]["platform"].as_str() != Some("MAC_OS")
			})
			.and_then(|bundle| bundle["id"].as_str())
			.with_context(|| {
				format!(
					"the Apple team of this API key has no iPhone bundle ID `{identifier}`: \
					 register it at developer.apple.com under Identifiers, or check --bundle-id"
				)
			})?;

		Ok(BundleId {
			id: id.to_owned(),
			identifier: identifier.to_owned(),
		})
	}

	/// Whether `bundle` has the Push Notifications capability.
	fn has_push(&self, bundle: &BundleId) -> Result<bool> {
		let capabilities = self.all(
			&format!(
				"/v1/bundleIds/{}/bundleIdCapabilities?limit={PAGE}",
				bundle.id
			),
			"reading the bundle ID's capabilities",
		)?;

		Ok(capabilities
			.iter()
			.any(|capability| capability["attributes"]["capabilityType"].as_str() == Some(PUSH)))
	}

	/// The provisioning profiles of `bundle`, without their contents.
	fn profiles(&self, bundle: &BundleId) -> Result<Vec<Profile>> {
		self.all(
			&format!(
				"/v1/bundleIds/{}/profiles?{}=name,uuid,profileType,profileState,expirationDate&\
				 limit={PAGE}",
				bundle.id,
				filter("fields[profiles]")
			),
			"reading the bundle ID's provisioning profiles",
		)?
		.iter()
		.map(Profile::read)
		.collect()
	}

	/// The IDs of what `profile` is related to: its `certificates` or its
	/// `devices`.
	fn related(&self, profile: &Profile, what: &str) -> Result<Vec<String>> {
		self.all(
			&format!(
				"/v1/profiles/{}/{what}?{}=name&limit={PAGE}",
				profile.id,
				filter(&format!("fields[{what}]"))
			),
			&format!("reading the profile's {what}"),
		)?
		.iter()
		.map(|item| {
			item["id"]
				.as_str()
				.map(str::to_owned)
				.with_context(|| format!("Apple listed one of the profile's {what} without an ID"))
		})
		.collect()
	}

	/// Turns on Push Notifications for `bundle`.
	fn enable_push(&self, bundle: &BundleId) -> Result<()> {
		self.json(
			"POST",
			"/v1/bundleIdCapabilities",
			Some(&json!({ "data": {
				"type": "bundleIdCapabilities",
				"attributes": { "capabilityType": PUSH },
				"relationships": {
					"bundleId": { "data": { "type": "bundleIds", "id": bundle.id } },
				},
			}})),
			"turning on Push Notifications",
		)?;
		Ok(())
	}

	/// Creates the profile `replacement` describes, and answers it with its
	/// file's contents.
	fn create_profile(
		&self,
		bundle: &BundleId,
		replacement: &Replacement,
	) -> Result<(Profile, Vec<u8>)> {
		let ids = |kind: &str, ids: &[String]| -> Vec<Value> {
			ids.iter()
				.map(|id| json!({ "type": kind, "id": id }))
				.collect()
		};
		let mut relationships = json!({
			"bundleId": { "data": { "type": "bundleIds", "id": bundle.id } },
			"certificates": { "data": ids("certificates", &replacement.certificates) },
		});

		if !replacement.devices.is_empty() {
			relationships["devices"] = json!({ "data": ids("devices", &replacement.devices) });
		}

		let created = self.json(
			"POST",
			"/v1/profiles",
			Some(&json!({ "data": {
				"type": "profiles",
				"attributes": {
					"name": replacement.name,
					"profileType": replacement.old.kind,
				},
				"relationships": relationships,
			}})),
			"creating the provisioning profile",
		)?;

		Ok((Profile::read(&created["data"])?, contents(&created)?))
	}

	/// The contents of `profile`'s file.
	fn download(&self, profile: &Profile) -> Result<Vec<u8>> {
		let found = self.json(
			"GET",
			&format!(
				"/v1/profiles/{}?{}=profileContent",
				profile.id,
				filter("fields[profiles]")
			),
			None,
			"downloading the provisioning profile",
		)?;

		contents(&found)
	}
}

/// The `.mobileprovision` file inside Apple's answer about one profile.
fn contents(answer: &Value) -> Result<Vec<u8>> {
	let encoded = answer["data"]["attributes"]["profileContent"]
		.as_str()
		.context("Apple answered a provisioning profile without its contents")?;

	base64::engine::general_purpose::STANDARD
		.decode(encoded)
		.context("Apple answered a provisioning profile whose contents aren't base64")
}

/// The one profile among `profiles` in `state`, or why there isn't one.
fn only<'a>(
	profiles: &[&'a Profile],
	state: &str,
	kind: ProfileKind,
	bundle: &str,
) -> Result<&'a Profile> {
	let matching: Vec<&Profile> = profiles
		.iter()
		.copied()
		.filter(|profile| profile.is(state))
		.collect();

	match matching.as_slice() {
		[profile] => Ok(*profile),

		[] => bail!(
			"`{bundle}` has no {} provisioning profile that is {}, so there is none to replace. \
			 Manual signing needs one: create it at developer.apple.com under Profiles, or use \
			 automatic signing, which makes its own",
			kind_name(kind.api()),
			state.to_lowercase()
		),

		several => bail!(
			"`{bundle}` has {} {} {} provisioning profiles; say which one you mean with \
			 --profile and its name or UUID:\n{}",
			several.len(),
			state.to_lowercase(),
			kind_name(kind.api()),
			several
				.iter()
				.map(|profile| format!("  - {}", profile.describe()))
				.collect::<Vec<_>>()
				.join("\n")
		),
	}
}

impl PushSetup {
	pub(crate) fn run(&self) -> Result<()> {
		let (config, root) = LeptoskitConfig::load()?;
		let bundle_id = self
			.bundle_id
			.clone()
			.unwrap_or_else(|| config.native.package_id.clone());
		let credentials = Credentials::load(self.credentials.as_deref(), &root)?;
		let key = Key::from_credentials(&credentials)?;
		// Straight to Apple: no proxy from the environment, no redirect.
		let http = Http::direct();
		let client = AppStore::new(&http, API, &key);

		self.execute(&client, &root, &bundle_id, &mut std::io::stdout().lock())
	}

	/// Reads what Apple has, prints the changes, and makes them when
	/// `--apply` was given.
	fn execute(
		&self,
		client: &AppStore<'_>,
		root: &Path,
		bundle_id: &str,
		out: &mut impl Write,
	) -> Result<()> {
		let file = self
			.out
			.as_deref()
			.map(std::path::absolute)
			.transpose()
			.context("--out doesn't name a file")?;

		if let Some(path) = &file {
			outside_repository(
				root,
				&real_place(path)?,
				"--out",
				"leave out --out and download the profile at developer.apple.com",
			)?;
			ensure!(
				!path.exists(),
				"--out names {}, which is there already; a file is never overwritten",
				path.display()
			);
		}

		let plan = self.plan(client, bundle_id)?;

		self.describe(&plan, file.as_deref(), out)?;

		if !self.apply {
			return Ok(());
		}

		if plan.enable {
			client.enable_push(&plan.bundle)?;
			writeln!(
				out,
				"Turned on Push Notifications for {}.",
				plan.bundle.identifier
			)?;
		}

		let signing = match (&plan.replacement, &plan.ready) {
			(Some(replacement), _) => {
				let (profile, contents) = client.create_profile(&plan.bundle, replacement)?;

				writeln!(out, "Created {}.", profile.describe())?;
				Some((profile, contents))
			}

			(None, Some(ready)) if file.is_some() => Some((ready.clone(), client.download(ready)?)),

			_ => None,
		};

		let Some((profile, contents)) = signing else {
			return Ok(());
		};

		match &file {
			Some(path) => {
				write_private(path, &contents)
					.with_context(|| format!("writing the profile to {}", path.display()))?;
				writeln!(out, "Wrote its file to {}.", path.display())?;
			}

			None => writeln!(
				out,
				"Its file stays at Apple. Run this again with --out to save it."
			)?,
		}

		writeln!(
			out,
			"\nManual signing names it with {IOS_PROVISIONING_PROFILE}={}.",
			profile.uuid
		)?;
		Ok(())
	}

	/// What Apple has for `bundle_id`, and what this run would change.
	fn plan(&self, client: &AppStore<'_>, bundle_id: &str) -> Result<Plan> {
		let bundle = client.bundle_id(bundle_id)?;
		let has_push = client.has_push(&bundle)?;
		let profiles = client.profiles(&bundle)?;
		let kind = self.profile_type;
		let pool: Vec<&Profile> = profiles
			.iter()
			.filter(|profile| profile.kind == kind.api())
			.filter(|profile| {
				self.profile
					.as_ref()
					.is_none_or(|named| &profile.name == named || &profile.uuid == named)
			})
			.collect();

		if let Some(named) = &self.profile {
			ensure!(
				!pool.is_empty(),
				"`{bundle_id}` has no {} provisioning profile with the name or UUID `{named}`",
				kind_name(kind.api())
			);
		}

		// A profile that is active while push is on was made with it.
		let active = pool.iter().filter(|profile| profile.is(ACTIVE)).count();

		if has_push && active > 0 {
			let ready = only(&pool, ACTIVE, kind, bundle_id)?.clone();

			return Ok(Plan {
				bundle,
				enable: false,
				invalidated: Vec::new(),
				replacement: None,
				ready: Some(ready),
			});
		}

		let old = only(
			&pool,
			if has_push { INVALID } else { ACTIVE },
			kind,
			bundle_id,
		)?
		.clone();
		let name = self
			.new_profile_name
			.clone()
			.unwrap_or_else(|| format!("{} (push)", old.name));

		ensure!(
			!profiles.iter().any(|profile| profile.name == name),
			"`{bundle_id}` already has a provisioning profile called \"{name}\"; choose another \
			 name with --new-profile-name"
		);

		let certificates = client.related(&old, "certificates")?;

		ensure!(
			!certificates.is_empty(),
			"\"{}\" has no certificate left, so there is none to make its replacement with: \
			 create the profile at developer.apple.com under Profiles, with a current certificate",
			old.name
		);

		let devices = if kind.lists_devices() {
			client.related(&old, "devices")?
		} else {
			Vec::new()
		};
		let invalidated = if has_push {
			Vec::new()
		} else {
			profiles
				.iter()
				.filter(|profile| profile.is(ACTIVE))
				.cloned()
				.collect()
		};

		Ok(Plan {
			bundle,
			enable: !has_push,
			invalidated,
			replacement: Some(Replacement {
				old,
				name,
				certificates,
				devices,
			}),
			ready: None,
		})
	}

	/// Prints `plan`: what Apple has, and each change in the order it is
	/// made. `file` is where the profile's file goes.
	fn describe(&self, plan: &Plan, file: Option<&Path>, out: &mut impl Write) -> Result<()> {
		let bundle = &plan.bundle;

		writeln!(
			out,
			"{} at Apple (bundle ID {}):\n",
			bundle.identifier, bundle.id
		)?;

		if let Some(ready) = &plan.ready {
			writeln!(
				out,
				"Push Notifications is on, and {} is active.\nNothing to change at Apple.",
				ready.describe()
			)?;

			if file.is_some() && !self.apply {
				writeln!(
					out,
					"Run this again with --apply to save the profile's file."
				)?;
			}

			return Ok(());
		}

		let mut step = 0;

		if plan.enable {
			step += 1;
			writeln!(out, "{step}. Turn on Push Notifications. It is off.")?;
			writeln!(
				out,
				"   Apple then marks every provisioning profile of this bundle ID invalid:"
			)?;

			for profile in &plan.invalidated {
				writeln!(out, "     - {}", profile.describe())?;
			}
		} else {
			writeln!(out, "Push Notifications is on already.")?;
		}

		if let Some(replacement) = &plan.replacement {
			step += 1;
			writeln!(
				out,
				"{step}. Create the {} profile \"{}\" in place of \"{}\", with its {}{}.",
				kind_name(&replacement.old.kind),
				replacement.name,
				replacement.old.name,
				count(replacement.certificates.len(), "certificate"),
				if replacement.devices.is_empty() {
					String::new()
				} else {
					format!(" and {}", count(replacement.devices.len(), "device"))
				}
			)?;

			match file {
				Some(path) => writeln!(out, "   Its file is written to {}.", path.display())?,
				None => writeln!(out, "   Its file stays at Apple; pass --out to save it.")?,
			}
		}

		writeln!(
			out,
			"\nNothing is deleted. A profile made invalid stays at Apple until you remove it there."
		)?;

		if self.apply {
			writeln!(out)?;
		} else {
			writeln!(
				out,
				"Nothing was changed. Run this again with --apply to make {}.",
				match plan.changes() {
					1 => "this change".to_owned(),
					changes => format!("these {changes} changes"),
				}
			)?;
		}

		Ok(())
	}
}

/// Where `path` really is, through its folder: a file that isn't there yet
/// has no real place of its own, and a path that only looks outside the
/// repository must not pass for one. Messages name `path` itself, because
/// on Windows a real place starts with `\\?\`.
fn real_place(path: &Path) -> Result<PathBuf> {
	let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
		bail!("--out names {}, which isn't a file", path.display());
	};
	let folder = std::fs::canonicalize(folder).with_context(|| {
		format!(
			"--out names a file in {}, which isn't a folder that is there",
			folder.display()
		)
	})?;

	Ok(folder.join(name))
}

/// `1 certificate`, `2 certificates`.
fn count(number: usize, noun: &str) -> String {
	if number == 1 {
		format!("1 {noun}")
	} else {
		format!("{number} {noun}s")
	}
}
