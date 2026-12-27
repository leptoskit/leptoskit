//! What `lk cloud project access` and an invitation's projects read like.

use serde_json::Value;

use super::deploy::when;
use super::printable;

/// What `lk cloud project access` says: a line each for everyone who can
/// see the project, their role on it first and then why they have it, and
/// for everyone invited to it.
pub(super) fn people_text(result: &Value) -> String {
	let mut rows: Vec<[String; 3]> = Vec::new();

	for person in result["people"].as_array().into_iter().flatten() {
		let in_the_organization =
			format!("{} in the organization", word(person, "organization_role"));
		// A role given here that the organization's outdoes changes nothing.
		let why = if person["given"].is_string() && person["given"] == person["role"] {
			format!("given on this project; {in_the_organization}")
		} else {
			in_the_organization
		};

		let who = person["email"]
			.as_str()
			.or_else(|| person["account"].as_str())
			.unwrap_or("?");

		rows.push([word(person, "role"), printable(who), why]);
	}

	for invited in result["invited"].as_array().into_iter().flatten() {
		rows.push([
			word(invited, "role"),
			word(invited, "email"),
			format!("invited, until {}", when(&word(invited, "expires_at"))),
		]);
	}

	let width = |column: usize| {
		rows.iter()
			.map(|row| row[column].chars().count())
			.max()
			.unwrap_or_default()
	};
	let (role, who) = (width(0), width(1));
	rows.iter()
		.map(|[on_it, person, why]| format!("{on_it:role$}  {person:who$}  {why}"))
		.collect::<Vec<_>>()
		.join("\n")
}

fn word(of: &Value, field: &str) -> String {
	printable(of[field].as_str().unwrap_or("?"))
}

/// An invitation, or a list of them, with the projects each comes with as
/// the command names them: `web:developer, docs:viewer`.
pub(super) fn with_projects_on_one_line(result: &Value) -> Value {
	let mut result = result.clone();

	let invitations = match &mut result {
		Value::Array(invitations) => invitations.as_mut_slice(),
		one => std::slice::from_mut(one),
	};

	for invitation in invitations {
		let Some(projects) = invitation.get_mut("projects") else {
			continue;
		};
		let named: Vec<String> = projects
			.as_array()
			.into_iter()
			.flatten()
			.map(|grant| format!("{}:{}", word(grant, "project"), word(grant, "role")))
			.collect();
		*projects = Value::String(named.join(", "));
	}

	result
}
