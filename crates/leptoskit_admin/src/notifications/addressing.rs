//! The audience card's side on the admin's server: what its pickers offer,
//! the audience meter, and who a sent audience will need to be.
//!
//! Every number is the service's, read as the app by an admin who may
//! write notifications. The meter's words are made here, so the page and
//! the composer's first drawing say the same thing.

use leptoskit_admin_pages::model::notifications::Choice;
use leptoskit_admin_pages::model::notifications::ChoicesOf;
use leptoskit_admin_pages::model::notifications::Estimate;
use leptoskit_admin_pages::model::notifications::Offered;
use leptoskit_admin_pages::model::notifications::Reach;
use leptoskit_notifications::SendTarget;
use leptoskit_notifications::catalogue::AudienceEstimate;
use leptoskit_notifications::catalogue::Count;
use leptoskit_notifications::push::PushPlatform;
use leptoskit_rpc as rpc;
use leptoskit_rpc::FnError;
use leptoskit_rpc::PageArgs;

use super::Connection;
use crate::NotificationRoles;

/// Who is asking, as far as broadcasting goes: how large an audience
/// needs the broadcast role, which roles those are, and whether the asker
/// holds one.
#[derive(Clone, Debug)]
pub(crate) struct Broadcasting {
	pub(crate) over: u64,
	pub(crate) roles: Vec<String>,
	pub(crate) may: bool,
}

impl Broadcasting {
	pub(crate) fn new(roles: &NotificationRoles, may: bool) -> Self {
		Self {
			over: roles.broadcast_over,
			roles: roles.broadcast.clone(),
			may,
		}
	}

	/// `the notifications.broadcast role`, `the owner or ops role`.
	pub(crate) fn role(&self) -> String {
		match self.roles.as_slice() {
			[] => "the broadcast role".to_owned(),
			[one] => format!("the {one} role"),
			[rest @ .., last] => format!("the {} or {last} role", rest.join(", ")),
		}
	}

	/// What the asker holds of it, said after the role.
	fn held(&self) -> &'static str {
		if self.roles.is_empty() {
			", which this admin gives nobody"
		} else if self.may {
			", which your account has"
		} else {
			", which your account doesn't have"
		}
	}

	/// What sending to `target`, an audience of `people` (all of them, or
	/// at least that many), will need, when it is a broadcast. A5 checks it
	/// again before anything is sent.
	fn note(&self, target: &SendTarget, people: u32, exact: bool) -> Option<String> {
		let (role, held) = (self.role(), self.held());
		let over = super::people(self.over);

		match target {
			SendTarget::Everyone => {
				return Some(format!(
					"Sending to everyone needs {role}{held}, whatever the count."
				));
			}
			SendTarget::EveryoneExcept(_) => {
				return Some(format!(
					"Sending to everyone except some people needs {role}{held}, whatever the \
					 count."
				));
			}
			_ => {}
		}

		if u64::from(people) > self.over {
			return Some(format!("Over {over}: sending it will need {role}{held}."));
		}

		(!exact).then(|| {
			format!(
				"The service counted only part of this audience, so it may be over {over}: if it \
				 is, sending it will need {role}{held}. The whole count comes before it's sent."
			)
		})
	}
}

/// A platform's push service as the people on it know it.
fn platform_words(platform: PushPlatform) -> &'static str {
	match platform {
		PushPlatform::Apns => "iOS and macOS",
		PushPlatform::Fcm => "Android",
		PushPlatform::WebPush => "Web",
	}
}

/// The audience meter for what the service estimated: `About 4 people`,
/// `3 after opt-outs from news`, `1 with a device` on iOS and macOS.
pub(crate) fn reach_of(
	estimate: &AudienceEstimate,
	target: &SendTarget,
	category: &str,
	broadcasting: &Broadcasting,
) -> Reach {
	let people = super::people(u64::from(estimate.targeted));
	let platforms: Vec<(String, String)> = estimate
		.reach
		.iter()
		.map(|reach| {
			(
				platform_words(reach.platform).to_owned(),
				super::thousands(u64::from(reach.people)),
			)
		})
		.collect();
	// Someone enrolled on two platforms counts on each, so only one
	// platform's count is a count of people.
	// An audience counted whole and empty is nobody, opted out or not.
	let nobody = estimate.exact && estimate.targeted == 0;

	let devices = match estimate.reach.as_slice() {
		_ if nobody => None,
		[] => Some("Nobody with a device".to_owned()),
		[one] => Some(format!(
			"{} with a device",
			super::thousands(u64::from(one.people))
		)),
		_ => None,
	};

	Reach {
		people: if nobody {
			"Nobody yet".to_owned()
		} else if estimate.exact {
			format!("About {people}")
		} else {
			format!("At least {people}")
		},

		matched: estimate.targeted,
		after_opt_outs: (!nobody && !category.trim().is_empty()).then(|| {
			format!(
				"{} after opt-outs from {}",
				super::thousands(u64::from(estimate.delivered)),
				category.trim()
			)
		}),
		devices,
		platforms,
		exact: estimate.exact,
		broadcast: broadcasting.note(target, estimate.targeted, estimate.exact),
	}
}

/// `3 subscribers`, `1 person`, `100,000+ people`.
fn counted(count: Count, one: &str, many: &str) -> String {
	let noun = if count.exact && count.count == 1 {
		one
	} else {
		many
	};

	format!("{} {noun}", super::count(count))
}

/// The first page of what the pickers offer: topics and attribute keys.
/// A list the service doesn't answer is offered empty; the card still
/// takes typing.
pub(crate) async fn offered(connection: &Connection) -> Offered {
	let page = || PageArgs::first(leptoskit_notifications::catalogue::MAX_CATALOGUE_PAGE);
	let topics = connection
		.topics(page())
		.await
		.map(|page| {
			page.items
				.into_iter()
				.map(|topic| Choice {
					targetable: leptoskit_notifications::check_topic(&topic.topic).is_ok(),
					detail: counted(topic.subscribers, "subscriber", "subscribers"),
					label: topic.topic,
				})
				.collect()
		})
		.unwrap_or_default();
	let keys = connection
		.attribute_keys(page())
		.await
		.map(|page| {
			page.items
				.into_iter()
				.map(|key| Choice {
					targetable: leptoskit_notifications::check_attribute_key(&key.key).is_ok(),
					detail: counted(key.people, "person", "people"),
					label: key.key,
				})
				.collect()
		})
		.unwrap_or_default();

	Offered { topics, keys }
}

/// What a picker offers for `prefix`: the topics, or one key's values.
pub(crate) async fn choices(
	connection: &Connection,
	of: ChoicesOf,
	prefix: String,
) -> rpc::Result<Vec<Choice>> {
	let page = PageArgs::first(leptoskit_notifications::catalogue::MAX_CATALOGUE_PAGE);
	let prefix = (!prefix.is_empty()).then_some(prefix);

	let failed = |error: FnError| match error {
		FnError::Invalid(message) => rpc::Error::invalid(message),
		error => rpc::Error::server(connection.explain(&error).0),
	};

	match of {
		ChoicesOf::Topics => {
			let page = connection
				.call(leptoskit_notifications::catalogue::Topics { page, prefix })
				.await
				.map_err(failed)?;

			Ok(page
				.items
				.into_iter()
				.map(|topic| Choice {
					targetable: leptoskit_notifications::check_topic(&topic.topic).is_ok(),
					detail: counted(topic.subscribers, "subscriber", "subscribers"),
					label: topic.topic,
				})
				.collect())
		}
		ChoicesOf::Values { key } => {
			leptoskit_notifications::check_attribute_key(&key).map_err(rpc::Error::invalid)?;
			let page = connection
				.call(leptoskit_notifications::catalogue::AttributeValues { key, page, prefix })
				.await
				.map_err(failed)?;

			Ok(page
				.items
				.into_iter()
				.map(|value| Choice {
					targetable: leptoskit_notifications::check_attribute_value(&value.value)
						.is_ok(),
					detail: counted(value.people, "person", "people"),
					label: value.value,
				})
				.collect())
		}
	}
}

/// The meter for `target`, with `category`'s opt-outs, as the service
/// counts it now.
///
/// # Errors
///
/// [`rpc::Error::Invalid`] for a target the service's checks refuse,
/// before the service is asked, and a server error when it didn't answer.
pub(crate) async fn estimate(
	connection: &Connection,
	target: SendTarget,
	category: &str,
	broadcasting: &Broadcasting,
) -> rpc::Result<Reach> {
	let refused =
		|problem: &str| rpc::Error::invalid(format!("This audience can't be counted: {problem}."));
	leptoskit_notifications::check_target(&target).map_err(|problem| refused(&problem))?;
	let category = category.trim();

	if !category.is_empty() {
		leptoskit_notifications::check_category(category).map_err(|problem| refused(&problem))?;
	}

	let estimate = connection
		.call(leptoskit_notifications::catalogue::EstimateAudience {
			target: target.clone(),
			category: (!category.is_empty()).then(|| category.to_owned()),
		})
		.await
		.map_err(|error| match error {
			FnError::Invalid(message) => refused(&message),
			error => rpc::Error::server(connection.explain(&error).0),
		})?;

	Ok(reach_of(&estimate, &target, category, broadcasting))
}

/// The meter as the composer is first drawn: counted for who may write,
/// and otherwise why not.
pub(crate) async fn first_estimate(
	connection: &Connection,
	target: Option<&SendTarget>,
	category: &str,
	broadcasting: Option<&Broadcasting>,
) -> Estimate {
	let Some(broadcasting) = broadcasting else {
		return Estimate::Uncounted(
			"Counting an audience needs the role that writes notifications.".to_owned(),
		);
	};
	let Some(target) = target else {
		return Estimate::Uncounted("Choose who it goes to, and it's counted here.".to_owned());
	};

	match estimate(connection, target.clone(), category, broadcasting).await {
		Ok(reach) => Estimate::Counted(reach),
		Err(error) => Estimate::Uncounted(error.message().to_owned()),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn broadcasting(may: bool) -> Broadcasting {
		Broadcasting::new(&NotificationRoles::default(), may)
	}

	#[test]
	fn the_meter_says_how_many_after_opt_outs_and_with_a_device() {
		let estimate: AudienceEstimate = serde_json::from_value(serde_json::json!({
			"targeted": 48_213,
			"skipped_opted_out": 1_313,
			"delivered": 46_900,
			"exact": true,
			"reach": [
				{ "platform": "apns", "people": 12_040 },
				{ "platform": "fcm", "people": 25_170 },
				{ "platform": "web_push", "people": 3_792 },
			],
		}))
		.unwrap();
		let topic = SendTarget::Topic("marketing".into());
		let reach = reach_of(&estimate, &topic, "marketing", &broadcasting(false));
		assert_eq!(reach.people, "About 48,213 people");
		assert_eq!(
			reach.after_opt_outs.as_deref(),
			Some("46,900 after opt-outs from marketing")
		);
		assert_eq!(reach.devices, None, "two platforms can be one person");
		assert_eq!(
			reach.platforms,
			[
				("iOS and macOS".to_owned(), "12,040".to_owned()),
				("Android".to_owned(), "25,170".to_owned()),
				("Web".to_owned(), "3,792".to_owned()),
			]
		);
		assert_eq!(
			reach.broadcast.as_deref(),
			Some(
				"Over 10,000 people: sending it will need the notifications.broadcast role, which \
				 your account doesn't have."
			)
		);

		let one: AudienceEstimate = serde_json::from_value(serde_json::json!({
			"targeted": 0,
			"skipped_opted_out": 0,
			"delivered": 0,
			"exact": false,
			"reach": [{ "platform": "apns", "people": 1 }],
		}))
		.unwrap();
		let small = reach_of(&one, &topic, " ", &broadcasting(true));
		assert_eq!(small.people, "At least 0 people");
		assert_eq!(small.after_opt_outs, None);
		assert_eq!(small.devices.as_deref(), Some("1 with a device"));
		assert!(
			small
				.broadcast
				.as_deref()
				.unwrap()
				.ends_with("which your account has. The whole count comes before it's sent."),
			"{small:?}"
		);
	}

	#[test]
	fn everyone_except_needs_the_broadcast_role_whatever_the_count() {
		let three: AudienceEstimate = serde_json::from_value(serde_json::json!({
			"targeted": 3,
			"skipped_opted_out": 0,
			"delivered": 3,
			"exact": true,
			"reach": [],
		}))
		.unwrap();
		let except = SendTarget::EveryoneExcept("user.plan == 'pro'".into());
		let reach = reach_of(&three, &except, "", &broadcasting(false));
		assert_eq!(reach.people, "About 3 people");
		assert_eq!(
			reach.broadcast.as_deref(),
			Some(
				"Sending to everyone except some people needs the notifications.broadcast role, \
				 which your account doesn't have, whatever the count."
			)
		);
		let topic = SendTarget::Topic("news".into());
		assert_eq!(
			reach_of(&three, &topic, "", &broadcasting(false)).broadcast,
			None
		);
	}

	#[test]
	fn an_audience_counted_whole_and_empty_is_nobody() {
		let none: AudienceEstimate = serde_json::from_value(serde_json::json!({
			"targeted": 0,
			"skipped_opted_out": 0,
			"delivered": 0,
			"exact": true,
			"reach": [],
		}))
		.unwrap();
		let reach = reach_of(
			&none,
			&SendTarget::Topic("news".into()),
			"news",
			&broadcasting(true),
		);
		assert_eq!(reach.people, "Nobody yet");
		assert_eq!(reach.after_opt_outs, None);
		assert_eq!(reach.devices, None);
		assert_eq!(reach.broadcast, None);
	}
}
