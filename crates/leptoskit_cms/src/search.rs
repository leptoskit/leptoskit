//! Deterministic in-process full-text search index for published CMS content.
//!
//! Indexes plain text extracted from `SlotValue::Text`, `SlotValue::RichText`,
//! `SlotValue::Json`, and `SlotValue::Image` alt text with prefix matching,
//! locale & collection filtering, and TF-IDF style relevance ranking.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde::Serialize;

use crate::ContentEntry;
use crate::SlotValue;

/// One ranked search hit returned by [`CmsSearchIndex::search`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchHit {
	pub key: String,
	pub locale: String,
	pub revision: u64,
	/// Deterministic integer score (higher is more relevant).
	pub score: u32,
	pub excerpt: String,
}

#[derive(Debug, Clone)]
struct IndexedDoc {
	key: String,
	locale: String,
	revision: u64,
	plain_text: String,
	term_counts: BTreeMap<String, u32>,
}

/// Fast full-text index built from published [`ContentEntry`] snapshots.
#[derive(Debug, Default, Clone)]
pub struct CmsSearchIndex {
	docs: BTreeMap<(String, String), IndexedDoc>,
}

impl CmsSearchIndex {
	/// Creates an empty search index.
	#[must_use]
	pub fn new() -> Self {
		Self::default()
	}

	/// Rebuilds the index from a slice of published entries.
	#[must_use]
	pub fn from_entries(entries: &[ContentEntry]) -> Self {
		let mut index = Self::new();
		for entry in entries {
			index.upsert_entry(entry);
		}
		index
	}

	/// Indexes or updates one published [`ContentEntry`].
	pub fn upsert_entry(&mut self, entry: &ContentEntry) {
		let plain_text = extract_searchable_text(&entry.key, &entry.value);
		let mut term_counts = BTreeMap::new();
		for token in tokenize(&plain_text) {
			*term_counts.entry(token).or_insert(0) += 1;
		}
		self.docs.insert(
			(entry.key.clone(), entry.locale.clone()),
			IndexedDoc {
				key: entry.key.clone(),
				locale: entry.locale.clone(),
				revision: entry.revision,
				plain_text,
				term_counts,
			},
		);
	}

	/// Removes an unpublished entry from the index.
	pub fn remove(&mut self, key: &str, locale: &str) {
		self.docs.remove(&(key.to_owned(), locale.to_owned()));
	}

	/// Searches indexed entries matching `query`, optionally scoped to `locale`
	/// and/or `key_prefix` (e.g. `"posts:"`), returning up to `limit` hits.
	#[must_use]
	pub fn search(
		&self,
		query: &str,
		locale: Option<&str>,
		key_prefix: Option<&str>,
		limit: usize,
	) -> Vec<SearchHit> {
		let query_tokens = tokenize(query);
		if query_tokens.is_empty() || limit == 0 {
			return Vec::new();
		}

		let mut hits = Vec::new();
		for doc in self.docs.values() {
			if let Some(loc) = locale
				&& doc.locale != loc
			{
				continue;
			}
			if let Some(prefix) = key_prefix
				&& !doc.key.starts_with(prefix)
			{
				continue;
			}

			let mut score = 0u32;
			let mut matched_terms = 0usize;
			for qt in &query_tokens {
				let exact = doc.term_counts.get(qt).copied().unwrap_or(0);
				if exact > 0 {
					matched_terms += 1;
					score = score.saturating_add(10 + exact.min(10) * 3);
					if doc.key.to_ascii_lowercase().contains(qt) {
						score = score.saturating_add(15);
					}
					continue;
				}
				let prefix_hits: u32 = doc
					.term_counts
					.iter()
					.filter(|(term, _)| term.starts_with(qt))
					.map(|(_, &c)| c)
					.sum();
				if prefix_hits > 0 {
					matched_terms += 1;
					score = score.saturating_add(5 + prefix_hits.min(5));
				}
			}

			if matched_terms > 0 {
				if matched_terms == query_tokens.len() {
					score = score.saturating_add(20);
				}
				hits.push(SearchHit {
					key: doc.key.clone(),
					locale: doc.locale.clone(),
					revision: doc.revision,
					score,
					excerpt: build_excerpt(&doc.plain_text, &query_tokens[0]),
				});
			}
		}

		hits.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.key.cmp(&b.key)));
		hits.truncate(limit);
		hits
	}
}

fn extract_searchable_text(key: &str, value: &SlotValue) -> String {
	let body = match value {
		SlotValue::Text(s) => s.clone(),
		SlotValue::RichText(rt) => rt.to_plain_text(),
		SlotValue::Image(img) => img.alt.clone(),
		SlotValue::Json(raw) => raw.clone(),
		SlotValue::Canvas(scene) => scene
			.layers
			.iter()
			.filter_map(|layer| match layer {
				crate::CanvasLayer::Text { content, .. } => Some(content.as_str()),
				crate::CanvasLayer::Image { media, .. } => Some(media.alt.as_str()),
				crate::CanvasLayer::Rect { .. } => None,
			})
			.collect::<Vec<_>>()
			.join(" "),
	};
	format!("{key} {body}")
}

fn tokenize(input: &str) -> Vec<String> {
	input
		.split(|c: char| !c.is_alphanumeric())
		.map(str::to_ascii_lowercase)
		.filter(|tok| tok.len() >= 2)
		.collect()
}

fn build_excerpt(plain: &str, first_token: &str) -> String {
	let lower = plain.to_ascii_lowercase();
	let start = lower
		.find(first_token)
		.map_or(0, |pos| pos.saturating_sub(40));
	let sliced: String = plain.chars().skip(start).take(140).collect();
	sliced.trim().to_owned()
}
