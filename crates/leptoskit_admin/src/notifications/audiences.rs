//! The Audiences page: what a send can be addressed to. The registry of
//! everyone the service knows, the topics people are subscribed to, the
//! attributes the app set and the values most people hold, and the
//! categories people opted out of.
//!
//! Every count is the service's capped count, so the page costs the same
//! however large the tables grow. The service lists values in value
//! order, not by how many hold them, so an attribute's top values are the
//! most held among the first [`VALUES_READ`] values.

use chrono::DateTime;
use chrono::Utc;
use leptoskit_admin_pages::model::notifications::AttributeRow;
use leptoskit_admin_pages::model::notifications::Catalogue;
use leptoskit_admin_pages::model::notifications::CategoryRow;
use leptoskit_admin_pages::model::notifications::Listing;
use leptoskit_admin_pages::model::notifications::TopicRow;
use leptoskit_rpc::Page;
use leptoskit_rpc::PageArgs;

use super::Connection;
use super::Failure;
use crate::BASE;

/// Topics, and categories, on one page.
const LIST_ROWS: u32 = 50;

/// Attribute keys on one page: each costs a read of its values.
const KEY_ROWS: u32 = 20;

/// The values read for each key, the most held of which are shown.
const VALUES_READ: u32 = 10;

/// The values shown for each key.
const TOP_VALUES: usize = 3;

/// Where each list's next page starts, from the page's address.
#[derive(Clone, Debug, Default, serde::Deserialize)]
pub(crate) struct Cursors {
	#[serde(default)]
	pub topics: Option<String>,
	#[serde(default)]
	pub attributes: Option<String>,
	#[serde(default)]
	pub categories: Option<String>,
}

/// The page's address with one list moved to the page after `end`.
fn href(list: &str, end: Option<&str>) -> String {
	match end {
		Some(end) => {
			format!(
				"{BASE}/notifications/audiences?{list}={}",
				super::encode(end)
			)
		}
		None => format!("{BASE}/notifications/audiences"),
	}
}

/// The rows of `page`, made with `row`, with the next page's address and
/// the first's when this isn't it.
fn listing<T, R>(
	list: &str,
	page: &Page<T>,
	after: Option<&String>,
	row: impl Fn(&T) -> R,
) -> Listing<R> {
	Listing {
		rows: page.items.iter().map(row).collect(),
		more: page
			.has_more
			.then(|| page.end.as_deref().map(|end| href(list, Some(end))))
			.flatten(),
		first: after.map(|_| href(list, None)),
	}
}

/// What an audience can be built from, read from the service.
pub(crate) async fn catalogue(
	connection: &Connection,
	cursors: &Cursors,
	now: DateTime<Utc>,
	compose: bool,
) -> Result<Catalogue, Failure> {
	let (overview, topics, keys, categories) = futures::try_join!(
		connection.overview(),
		connection.topics(PageArgs::after(cursors.topics.clone(), LIST_ROWS)),
		connection.attribute_keys(PageArgs::after(cursors.attributes.clone(), KEY_ROWS)),
		connection.categories(PageArgs::after(cursors.categories.clone(), LIST_ROWS)),
	)?;
	let values = futures::future::try_join_all(
		keys.items
			.iter()
			.map(|key| connection.attribute_values(key.key.clone(), PageArgs::first(VALUES_READ))),
	)
	.await?;

	let topics = listing("topics", &topics, cursors.topics.as_ref(), |topic| {
		TopicRow {
			topic: topic.topic.clone(),
			subscribers: super::count(topic.subscribers),
			open: topic.open,
		}
	});
	let mut attributes = listing("attributes", &keys, cursors.attributes.as_ref(), |key| {
		AttributeRow {
			key: key.key.clone(),
			people: super::count(key.people),
			values: Vec::new(),
			values_note: None,
		}
	});

	for (row, values) in attributes.rows.iter_mut().zip(&values) {
		let mut held: Vec<_> = values.items.iter().collect();
		held.sort_by(|left, right| {
			right
				.people
				.count
				.cmp(&left.people.count)
				.then_with(|| left.value.cmp(&right.value))
		});
		row.values = held
			.iter()
			.take(TOP_VALUES)
			.map(|value| (value.value.clone(), super::count(value.people)))
			.collect();
		row.values_note = values
			.has_more
			.then(|| format!("the most held of the first {VALUES_READ} values"));
	}

	let categories = listing(
		"categories",
		&categories,
		cursors.categories.as_ref(),
		|category| {
			CategoryRow {
				category: category.category.clone(),
				opted_out: super::count(category.opted_out),
				last_sent: category.last_sent.map_or_else(
					|| "nothing sent in it that's still remembered".to_owned(),
					|at| format!("last sent {}", super::ago(at, now)),
				),
			}
		},
	);

	Ok(Catalogue {
		people: super::count(overview.people_known),
		open_topics: overview.open_topics,
		topics,
		attributes,
		categories,
		compose,
	})
}
