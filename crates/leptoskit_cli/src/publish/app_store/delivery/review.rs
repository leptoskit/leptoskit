//! Reconcile Apple's version and review queue before performing each transition.

use anyhow::Context as _;
use anyhow::Result;
use anyhow::ensure;
use serde_json::Value;
use serde_json::json;

use super::AppStore;
use super::Delivery;
use super::Metadata;
use super::filter;
use super::id;
use super::single;
use crate::publish::app_store_text;

struct Draft {
	id: String,
	has_version: bool,
}

impl Delivery {
	pub(super) fn review(
		&self,
		client: &AppStore<'_>,
		build: &str,
		metadata: &Metadata,
	) -> Result<String> {
		let versions = client.json(
			"GET",
			&format!(
				"/v1/apps/{}/appStoreVersions?{}={}&{}={}&include=build&limit=2",
				self.app_id,
				filter("filter[platform]"),
				self.platform.api(),
				filter("filter[versionString]"),
				self.marketing_version
			),
			None,
			"checking the App Store version",
		)?;
		let existing = single(&versions, "App Store version")?;

		if let Some(version) = existing {
			let state = self.version_state(version, build, false)?;
			if matches!(
				state,
				"WAITING_FOR_REVIEW" | "IN_REVIEW" | "ACCEPTED" | "PENDING_DEVELOPER_RELEASE"
			) {
				self.version_state(version, build, true)?;

				return Ok(state.to_owned());
			}
			ensure!(
				matches!(state, "PREPARE_FOR_SUBMISSION" | "READY_FOR_REVIEW"),
				"cannot safely submit a version in state {state}"
			);
		}

		let draft = self.draft(client, existing.map(id).transpose()?)?;
		let version = if let Some(version) = existing {
			let key = id(version)?;

			if version["attributes"]["releaseType"] != "MANUAL" {
				client
					.send(
						"PATCH",
						&format!("/v1/appStoreVersions/{key}"),
						Some(&json!({"data":{"type":"appStoreVersions","id":key,
							"attributes":{"releaseType":"MANUAL"}}})),
					)?
					.ok("requiring manual release")?;
			}

			key.to_owned()
		} else {
			let created = client.json(
				"POST",
				"/v1/appStoreVersions",
				Some(&json!({"data":{
					"type":"appStoreVersions","attributes":{"versionString":self.marketing_version,
						"platform":self.platform.api(),"releaseType":"MANUAL","reviewType":"APP_STORE"},
					"relationships":{"app":{"data":{"type":"apps","id":self.app_id}}}
				}})),
				"creating a manual-release version",
			)?;
			id(&created["data"])?.to_owned()
		};

		let policy = metadata
			.store
			.listing
			.privacy_policy
			.as_deref()
			.context("missing privacy policy")?;
		self.privacy(client, policy)?;
		// An item can only have been added after the listing and attachment.
		// Never overwrite an existing review item, even after a lost response.
		if !draft.as_ref().is_some_and(|d| d.has_version) {
			self.listing(client, &version, metadata)?;

			if existing.is_none_or(|v| v["relationships"]["build"]["data"]["id"] != build) {
				client.attach(&version, build)?;
			}
		}
		let draft = if let Some(draft) = draft {
			draft
		} else {
			let created = client.json(
				"POST",
				"/v1/reviewSubmissions",
				Some(&json!({"data":{
					"type":"reviewSubmissions","attributes":{"platform":self.platform.api()},
					"relationships":{"app":{"data":{"type":"apps","id":self.app_id}}}
				}})),
				"creating the review submission",
			)?;
			Draft {
				id: id(&created["data"])?.to_owned(),
				has_version: false,
			}
		};

		if !draft.has_version {
			client
				.send(
					"POST",
					"/v1/reviewSubmissionItems",
					Some(&json!({"data":{
						"type":"reviewSubmissionItems","relationships":{
							"reviewSubmission":{"data":{"type":"reviewSubmissions","id":draft.id}},
							"appStoreVersion":{"data":{"type":"appStoreVersions","id":version}}
						}
					}})),
				)?
				.ok("adding the exact version to review")?;
		}

		// Re-read both resources immediately before the one irreversible call.
		let ready = self
			.draft(client, Some(&version))?
			.context("review draft disappeared")?;
		ensure!(
			ready.id == draft.id && ready.has_version,
			"review submission changed"
		);
		let check = client.json(
			"GET",
			&format!("/v1/appStoreVersions/{version}?include=build,app"),
			None,
			"verifying the manual release and attached build",
		)?;
		let checked = &check["data"];
		ensure!(
			id(checked)? == version && checked["relationships"]["app"]["data"]["id"] == self.app_id,
			"App Store version changed"
		);
		ensure!(
			self.version_state(checked, build, true)? == "READY_FOR_REVIEW",
			"version is not ready for review"
		);
		let submitted = client.json(
			"PATCH",
			&format!("/v1/reviewSubmissions/{}", draft.id),
			Some(
				&json!({"data":{"type":"reviewSubmissions","id":draft.id,"attributes":{"submitted":true}}}),
			),
			"submitting for review (check App Store Connect before retrying)",
		)?;
		let result = &submitted["data"];
		ensure!(
			id(result)? == draft.id && result["attributes"]["platform"] == self.platform.api(),
			"review submission identity mismatch"
		);

		match result["attributes"]["state"].as_str() {
			Some(state @ ("WAITING_FOR_REVIEW" | "IN_REVIEW")) => Ok(state.to_owned()),
			_ => anyhow::bail!("unconfirmed review submission, check App Store Connect"),
		}
	}

	fn version_state<'a>(
		&self,
		version: &'a Value,
		build: &str,
		require_attached: bool,
	) -> Result<&'a str> {
		id(version)?;
		let attrs = &version["attributes"];
		ensure!(
			attrs["platform"] == self.platform.api()
				&& attrs["versionString"] == self.marketing_version
				&& attrs["reviewType"] == "APP_STORE",
			"App Store version identity mismatch"
		);
		let attached = version
			.pointer("/relationships/build/data")
			.context("missing version build relationship")?;
		ensure!(
			(!require_attached && attached.is_null()) || attached["id"] == build,
			"version is missing the exact build or has another build"
		);
		ensure!(
			!require_attached || attrs["releaseType"] == "MANUAL",
			"version does not require MANUAL release"
		);
		attrs["appVersionState"]
			.as_str()
			.context("missing App Store version state")
	}

	fn draft(&self, client: &AppStore<'_>, version: Option<&str>) -> Result<Option<Draft>> {
		let open = client.json("GET", &format!(
			"/v1/reviewSubmissions?{}={}&{}={}&{}=READY_FOR_REVIEW,WAITING_FOR_REVIEW,IN_REVIEW,UNRESOLVED_ISSUES,CANCELING,COMPLETING&limit=2",
			filter("filter[app]"), self.app_id, filter("filter[platform]"), self.platform.api(), filter("filter[state]")),
			None, "checking active App Review submissions")?;
		let Some(submission) = single(&open, "active review submission")? else {
			return Ok(None);
		};
		ensure!(
			submission["attributes"]["platform"] == self.platform.api()
				&& submission["attributes"]["state"] == "READY_FOR_REVIEW",
			"another review is active, check App Store Connect"
		);
		let key = id(submission)?;
		let items = client.json(
			"GET",
			&format!("/v1/reviewSubmissions/{key}/items?include=appStoreVersion&limit=2"),
			None,
			"checking the contents of the review submission",
		)?;
		let item = single(&items, "review item")?;

		if let Some(item) = item {
			ensure!(
				item["attributes"]["state"] == "READY_FOR_REVIEW"
					&& version.is_some_and(
						|v| item["relationships"]["appStoreVersion"]["data"]["id"] == v
					),
				"review contains another item"
			);
		}

		Ok(Some(Draft {
			id: key.to_owned(),
			has_version: item.is_some(),
		}))
	}

	fn listing(&self, client: &AppStore<'_>, version: &str, metadata: &Metadata) -> Result<()> {
		let versions = client.json(
			"GET",
			&format!(
				"/v1/apps/{}/appStoreVersions?{}={}&limit=2",
				self.app_id,
				filter("filter[platform]"),
				self.platform.api()
			),
			None,
			"checking for an earlier version",
		)?;
		let versions = versions["data"]
			.as_array()
			.context("missing version list")?;
		ensure!(!versions.is_empty(), "missing App Store version");
		let mut text = app_store_text(&metadata.store);

		if versions.len() > 1 || id(&versions[0])? != version {
			text.insert("whatsNew".into(), json!(metadata.store.release_notes));
		}

		let localization = client.localize(version, "en-US", &Value::Object(text))?;

		for set in &metadata.screenshots {
			client.replace_screenshots(&localization, set.target.kind, &set.images)?;
		}

		Ok(())
	}

	// App Information is shared across versions and platforms. Never fall
	// back to writing the live localization when a draft is unavailable.
	pub(super) fn privacy(&self, client: &AppStore<'_>, policy: &str) -> Result<()> {
		let infos = client.json(
			"GET",
			&format!("/v1/apps/{}/appInfos?limit=200", self.app_id),
			None,
			"checking editable App Information",
		)?;
		ensure!(
			infos["links"]["next"].is_null(),
			"incomplete App Information list"
		);
		let records = infos["data"]
			.as_array()
			.context("missing App Information")?;
		let mut draft = None;
		let mut live = None;

		for record in records {
			let attrs = &record["attributes"];
			let state = attrs
				.get("state")
				.unwrap_or(&attrs["appStoreState"])
				.as_str();

			match state {
				Some(state) if super::super::EDITABLE.contains(&state) => {
					ensure!(
						draft.replace(id(record)?).is_none(),
						"multiple editable App Information records"
					);
				}

				Some("READY_FOR_DISTRIBUTION" | "READY_FOR_SALE") => {
					ensure!(
						live.replace(id(record)?).is_none(),
						"multiple live App Information records"
					);
				}
				Some("REPLACED_WITH_NEW_INFO" | "REPLACED_WITH_NEW_VERSION") => {}
				_ => anyhow::bail!("cannot safely select App Information for this release"),
			}
		}

		let info = draft
			.or(live)
			.context("no editable or live App Information")?;
		let locales = client.json(
			"GET",
			&format!(
				"/v1/appInfos/{info}/appInfoLocalizations?{}=en-US&limit=2",
				filter("filter[locale]")
			),
			None,
			"checking the en-US privacy policy",
		)?;
		let locale = single(&locales, "privacy localization")?
			.context("missing en-US privacy localization")?;
		ensure!(
			locale["attributes"]["locale"] == "en-US",
			"wrong privacy localization"
		);

		if locale["attributes"]["privacyPolicyUrl"] == policy {
			return Ok(());
		}

		ensure!(
			draft.is_some(),
			"live privacy policy differs and there is no editable App Information"
		);
		client.set_privacy_policy(id(locale)?, policy)
	}
}
