use super::*;

// MonoChange 0.26.0 generated these paths from the two applications'
// primary release targets. Keep them independent of the planner's hash.
const PACKAGE: Layout = Layout {
	owner: "quant_app",
	package: "quant_app",
	frontend: "crates/quant_app",
	records: ["7d741dc66e09f2d6", "7486ce77423aaac5"],
	changesets: ["whelmo-release-trigger", "repair-title"],
};
const GROUP: Layout = Layout {
	owner: "openbudget",
	package: "openbudget_kit",
	frontend: "openbudget_kit_app",
	records: ["d4e0cc7cd1ec4fc9", "f39490ec8abd2378"],
	changesets: ["1796386871-openbudget-app", "1796386884-openbudget-app"],
};

struct Layout {
	owner: &'static str,
	package: &'static str,
	frontend: &'static str,
	records: [&'static str; 2],
	changesets: [&'static str; 2],
}

impl Layout {
	fn record(&self, index: usize) -> String {
		format!(".monochange/releases/{}/release.json", self.records[index])
	}

	fn setup(&self, root: &Path) {
		git(root, &["init", "-q"]);
		write(root, ".gitignore", ".leptoskit/\n");
		write(root, "platforms/ios/Cargo.toml", "[package]\nname='host'");
		let package = self.package;
		let mut config = format!(
			"[package.{package}]\npath='{}'\n{}[package.{package}.values.build]\nfile='build.json'\nfield='build'\non_release='increment'\n",
			if self.owner == package {
				self.frontend
			} else {
				"."
			},
			if self.owner == package {
				"tag=true\nrelease=true\nversion_format='primary'\n"
			} else {
				""
			}
		);

		if self.owner != package {
			config.push_str("[group.openbudget]\npackages=['openbudget_kit']\ntag=true\nrelease=true\nversion_format='primary'\n");
		}

		write(root, "monochange.toml", &config);

		write(
			root,
			&format!("{}/Cargo.toml", self.frontend),
			&format!(
				"[package]\nname='{}'\n",
				self.frontend.rsplit('/').next().unwrap()
			),
		);

		for (name, kind) in self.changesets.iter().zip(["minor", "patch"]) {
			write(
				root,
				&format!(".changeset/{name}.md"),
				&format!("---\n{}: {kind}\n---\n\n# Change a title\n", self.owner),
			);
		}
	}

	fn release(&self, root: &Path, index: usize, version: &str, build: u64) {
		let name = format!(".changeset/{}.md", self.changesets[index]);
		fs::remove_file(root.join(&name)).unwrap();
		let mut notes = Vec::new();
		let kind = if self.package == self.owner {
			"package"
		} else {
			notes = vec![
				"CHANGELOG.md".to_owned(),
				"WHATS_NEW.md".to_owned(),
				format!("docs/release-notes/{version}.json"),
			];

			for path in &notes {
				write(root, path, version);
			}
			"group"
		};

		let bump = ["minor", "patch"][index];
		let record = json!({
			"kind":"monochange.releaseRecord","schema_version":"0.12","version":version,
			"versions":{(self.owner):version},"values":{(format!("{}.build",self.package)):build.to_string()},
			"release_targets":[{"id":self.owner,"kind":kind,"members":[self.package],"version":version,
				"version_format":"primary","tag":true,"release":true,"tag_name":format!("v{version}")}],
			"released_packages":[self.package],"updated_changelogs":notes,
			"deleted_changesets":[name],"changesets":[{"path":name,"targets":[{
				"id":self.owner,"kind":kind,"bump":bump,"change_type":bump
			}]}]
		});
		write(root, &self.record(index), &record.to_string());
	}

	fn history(&self, root: &Path) -> Value {
		self.setup(root);
		let mut input = request("", "");
		input["shipped"] = Value::Null;

		for (build, version) in [(1, "1.0.0"), (2, "1.1.0"), (3, "1.1.1")] {
			let product = self.frontend.rsplit('/').next().unwrap();
			let (section, native) = if self.owner == self.package {
				("workspace.package", "targets.ios.native")
			} else {
				("package", "native")
			};

			write(
				root,
				"leptoskit.toml",
				&format!(
					"[app]\nname='product'\nplatforms=['ios']\ndefault_platform='ios'\nversion='{version}'\n[targets.ios]\nplatform='ios'\nfrontend='app'\n[{native}]\npackage_id='example.app'\n[frontends.app]\npackage='{product}'\nrender='csr'\n[codepush]\nenabled=true\nserver='https://example.invalid'\npublic_keys=['{}']\n[codepush.native_track]\ndistribution='internal'",
					producer::public_key()
				),
			);
			write(
				root,
				"Cargo.toml",
				&format!("[{section}]\nversion='{version}'\n"),
			);
			write(
				root,
				"Cargo.lock",
				&format!(
					"[[package]]\nname='{}'\nversion='{version}'\n[[package]]\nname='unchanged'\nversion='1.0.0'\n",
					self.package
				),
			);
			write(root, "build.json", &json!({"build":build}).to_string());
			write(
				root,
				&format!("{}/src/lib.rs", self.frontend),
				&format!("const TITLE: &str = \"{version}\";"),
			);

			if build > 1 {
				self.release(root, build as usize - 2, version, build);
			}

			let parent = input["candidate"]["commit"]
				.as_str()
				.filter(|id| !id.is_empty());
			let commit = object(root, parent);

			match build {
				2 => input["shipped"] = input["candidate"].clone(),
				3 => input["previous"] = input["candidate"].clone(),
				_ => {}
			}

			input["intent"] = json!(["bootstrap", "minor", "patch"][build as usize - 1]);
			input["candidate"] = json!({"commit":commit,"version":version,"build":build});
			producer::pin(root, &mut input);
		}

		input
	}
}

#[test]
fn approved_package_and_group_trees_keep_the_shipped_and_previous_pins() -> Result<()> {
	for layout in [PACKAGE, GROUP] {
		let dir = tempfile::tempdir()?;
		let root = dir.path();
		let mut input = layout.history(root);
		for intent in ["patch", "minor"] {
			if intent == "minor" {
				input["candidate"] = input["previous"].take();
				input["intent"] = json!(intent);
			}
			let direct = decide(root, &input)?;
			let resolved = approved::from_tree(root, &input)?;
			assert_eq!(
				serde_json::to_value(&resolved)?,
				serde_json::to_value(direct)?
			);
			assert_eq!(resolved.route, Route::Ota);
		}
	}
	Ok(())
}

#[test]
fn consecutive_package_and_group_records_allow_a_patch_on_a_minor_guest() {
	for layout in [PACKAGE, GROUP] {
		let dir = tempfile::tempdir().unwrap();
		let root = dir.path();
		let mut input = layout.history(root);
		assert_eq!(decide(root, &input).unwrap().route, Route::Ota);
		input["candidate"] = input["previous"].take();
		input["intent"] = json!("minor");
		assert_eq!(decide(root, &input).unwrap().route, Route::Ota);
	}
}

fn amended(root: &Path, mut input: Value) -> Value {
	let id = object(root, input["previous"]["commit"].as_str());
	input["candidate"]["commit"] = json!(id);
	producer::pin(root, &mut input);
	input
}

#[test]
fn forged_and_replayed_release_metadata_cannot_authorize_ota() {
	let dir = tempfile::tempdir().unwrap();
	let root = dir.path();
	let input = GROUP.history(root);
	let path = GROUP.record(1);
	let original: Value = serde_json::from_slice(&fs::read(root.join(&path)).unwrap()).unwrap();
	for (pointer, value) in [
		("/versions/openbudget", json!("1.1.0")),
		("/values/openbudget_kit.build", json!("2")),
		("/release_targets/0/id", json!("another_app")),
		("/release_targets/0/version", json!("1.2.0")),
		("/release_targets/0/members/0", json!("other")),
		("/changesets/0/targets/0/change_type", json!("native")),
		("/deleted_changesets/0", json!(".changeset/extra.md")),
		("/updated_changelogs/0", json!("host.rs")),
	] {
		let mut record = original.clone();
		*record.pointer_mut(pointer).unwrap() = value;
		write(root, &path, &record.to_string());
		assert!(
			decide(root, &amended(root, input.clone())).is_err(),
			"{pointer}"
		);
	}
	write(root, &path, "{}");
	assert!(decide(root, &amended(root, input.clone())).is_err());

	fs::remove_file(root.join(&path)).unwrap();
	let replay = ".monochange/releases/0000000000000000/release.json";
	write(root, replay, &original.to_string());
	assert!(decide(root, &amended(root, input.clone())).is_err());
	fs::remove_file(root.join(replay)).unwrap();
	write(root, &path, &original.to_string());
	write(root, &GROUP.record(0), "{}");
	assert!(decide(root, &amended(root, input)).is_err());
}

#[test]
fn new_files_and_unrelated_changesets_still_need_review() {
	let dir = tempfile::tempdir().unwrap();
	let root = dir.path();
	let input = PACKAGE.history(root);
	for path in [
		".changeset/extra.md",
		".changeset/repair-title.md",
		"docs/release-notes/1.2.0.json",
		"unknown",
	] {
		write(root, path, "other");
		assert_eq!(
			decide(root, &amended(root, input.clone())).unwrap().route,
			Route::Store
		);
		fs::remove_file(root.join(path)).unwrap();
	}
	#[cfg(unix)]
	{
		std::os::unix::fs::symlink("build.json", root.join(".changeset/repair-title.md")).unwrap();
		assert_eq!(
			decide(root, &amended(root, input)).unwrap().route,
			Route::Reject
		);
	}
}

#[test]
fn previous_guest_cannot_hide_native_changes_or_replay_an_older_build() {
	let dir = repo();
	let root = dir.path();
	let base = commit(root, None, "1.0.0", 1, true);
	let other = commit(root, Some(&base), "1.1.0", 2, true);
	write(root, "platforms/ios/App.entitlements", "added");
	let previous = commit(root, Some(&base), "1.1.0", 2, true);
	let next = commit(root, Some(&previous), "1.1.1", 3, true);
	let mut input = request(&base, &next);

	input["previous"] = json!({"commit":previous,"version":"1.1.0","build":2});
	input["candidate"]["version"] = json!("1.1.1");
	input["candidate"]["build"] = json!(3);
	verified(&root.join(".git"), &mut input);
	assert!(
		decide(root, &input)
			.unwrap()
			.reasons
			.contains(&"major_required")
	);
	input["previous"]["commit"] = json!(other);
	assert!(decide(root, &input).is_err());
	input["previous"] = input["shipped"].clone();
	assert!(decide(root, &input).is_err());
	input["previous"] = input["candidate"].clone();
	assert_eq!(decide(root, &input).unwrap().route, Route::Reject);
}
