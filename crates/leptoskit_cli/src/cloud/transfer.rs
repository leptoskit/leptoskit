//! `lk cloud project transfer`: moves a project to another organization,
//! and the link in `leptoskit.toml` with it.

use anyhow::Result;
use leptoskit_cloud::account;
use leptoskit_cloud::projects;
use serde_json::Value;

use super::CloudArgs;
use super::Context;
use super::client::Client;
use super::printable;
use super::value;
use super::write_link;

/// What `lk cloud project transfer` was asked for.
pub(super) struct Transfer<'a> {
	pub(super) project: &'a str,
	pub(super) to: &'a str,
	pub(super) slug: Option<&'a str>,
	pub(super) confirm: &'a str,
}

/// Moves the project, then links the folder to where it went when it was
/// linked to where it was. The answer is the cloud's, with `linked`:
/// whether the folder's `leptoskit.toml` was changed.
pub(super) fn run(asked: &Transfer<'_>, args: &CloudArgs, context: &Context) -> Result<Value> {
	super::confirm(
		&asked.project,
		asked.confirm,
		"transfer the project",
		"its slug",
	)?;
	let organization = context.organization(args)?;
	let linked = context
		.file
		.as_deref()
		.filter(|_| {
			context
				.config
				.project
				.as_ref()
				.is_some_and(|project| project.as_str() == asked.project)
		})
		.map(|file| {
			// Asked before the project moves, so nothing after it can fail on
			// the cloud's side.
			let same = context.linked_organization()? == organization;
			anyhow::Ok(if same {
				Some((file, is_personal(&context.client, asked.to)?))
			} else {
				None
			})
		})
		.transpose()?
		.flatten();
	let moved = context.client.transfer_project(projects::TransferProject {
		organization,
		project: asked.project.to_owned(),
		to: asked.to.to_owned(),
		slug: asked.slug.map(ToOwned::to_owned),
		confirm: asked.confirm.to_owned(),
	})?;

	let relinked = match linked {
		Some((file, personal)) => {
			let written = write_link(
				file,
				&moved.organization,
				&moved.project.slug,
				&context.url,
				personal,
				true,
			);

			if let Err(error) = &written {
				crate::ui::warning(format!(
					"The project moved, but leptoskit.toml still names where it was: {error:#}"
				));
			}

			written.is_ok()
		}
		None => false,
	};

	let mut answer = value(moved)?;
	answer["linked"] = Value::Bool(relinked);
	Ok(answer)
}

fn is_personal(client: &Client, organization: &str) -> Result<bool> {
	Ok(client
		.organizations(account::Organizations {})?
		.iter()
		.any(|org| org.personal && org.slug == organization))
}

/// What it says: where the project is now, what stopped on the way, and
/// where the old name is still written down.
pub(super) fn text(from: &str, result: &Value) -> String {
	let word = |value: &Value| printable(value.as_str().unwrap_or("?"));
	let (from, organization, slug) = (
		printable(from),
		word(&result["organization"]),
		word(&result["project"]["slug"]),
	);
	let mut said = vec![format!(
		"`{from}` is now `{slug}` in `{organization}`. What it runs keeps running, at the same \
		 addresses."
	)];

	let another = format!(
		"`lk cloud token create <name> --scope deploy --org {organization} --project {slug}` makes \
		 one for it there."
	);

	match result["revoked_tokens"].as_u64().unwrap_or_default() {
		0 => {}
		1 => said.push(format!("The API token bound to it was revoked. {another}")),
		many => said.push(format!(
			"The {many} API tokens bound to it were revoked. {another}"
		)),
	}

	match result["removed_roles"].as_u64().unwrap_or_default() {
		0 => {}
		1 => said.push("The role one person had been given on it was taken back.".to_owned()),
		many => said.push(format!(
			"The {many} roles people had been given on it were taken back."
		)),
	}

	said.push(if result["linked"] == true {
		"leptoskit.toml links to it there now: commit that for everyone else.".to_owned()
	} else {
		format!(
			"Where a leptoskit.toml links to it, run `lk cloud link --org {organization} \
			 --project {slug} --force` in its folder."
		)
	});

	said.join("\n")
}
