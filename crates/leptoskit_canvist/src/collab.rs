//! Collaborative CRDT draft room (`canvist-sync` v1 wire-compatible envelopes)
//! enabling concurrent human Studio editing and AI-agent MCP/CLI draft patches
//! without last-write-wins clobbering.
//!
//! Works identically on native servers, desktop/mobile hosts, and `wasm32`.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::fmt;

use serde::Deserialize;
use serde::Serialize;

/// Wire tag identifying an incremental CRDT delta envelope (`CVDL`).
pub const DELTA_MAGIC: &str = "CVDL";
/// Wire tag identifying a compacted columnar snapshot envelope (`CVSN`).
pub const SNAPSHOT_MAGIC: &str = "CVSN";

/// Safety bounds enforced when decoding untrusted CRDT deltas from peers or
/// WebSocket clients (mirrors `canvist_crdt::DecodeLimits::relay_default()`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DecodeLimits {
	/// Maximum encoded JSON/wire byte size of a single delta envelope.
	pub max_delta_bytes: usize,
	/// Maximum number of operations in a single delta envelope.
	pub max_ops_per_delta: usize,
	/// Maximum UTF-8 bytes allowed in any single block's content.
	pub max_block_bytes: usize,
	/// Maximum number of blocks in one document room.
	pub max_blocks: usize,
}

impl DecodeLimits {
	/// Conservative relay defaults protecting shared multi-tenant CMS Hubs.
	#[must_use]
	pub const fn relay_default() -> Self {
		Self {
			max_delta_bytes: 256 * 1024,
			max_ops_per_delta: 256,
			max_block_bytes: 64 * 1024,
			max_blocks: 4_096,
		}
	}
}

impl Default for DecodeLimits {
	fn default() -> Self {
		Self::relay_default()
	}
}

/// Failure decoding or applying a collaborative delta.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CollabError {
	/// Encoded envelope exceeded [`DecodeLimits::max_delta_bytes`].
	DeltaTooLarge { bytes: usize, limit: usize },
	/// Delta contained more operations than [`DecodeLimits::max_ops_per_delta`].
	TooManyOps { ops: usize, limit: usize },
	/// A block payload exceeded [`DecodeLimits::max_block_bytes`].
	BlockTooLarge { bytes: usize, limit: usize },
	/// Document reached [`DecodeLimits::max_blocks`].
	DocumentBlockLimit { blocks: usize, limit: usize },
	/// Envelope magic header did not match [`DELTA_MAGIC`] or [`SNAPSHOT_MAGIC`].
	InvalidMagic(String),
	/// Malformed JSON envelope.
	Codec(String),
}

impl fmt::Display for CollabError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::DeltaTooLarge { bytes, limit } => {
				write!(f, "CRDT delta size {bytes} B exceeds relay limit {limit} B")
			}
			Self::TooManyOps { ops, limit } => {
				write!(f, "CRDT delta contains {ops} ops, exceeding limit {limit}")
			}
			Self::BlockTooLarge { bytes, limit } => {
				write!(f, "CRDT block payload {bytes} B exceeds limit {limit} B")
			}
			Self::DocumentBlockLimit { blocks, limit } => {
				write!(f, "CRDT room block count {blocks} exceeds limit {limit}")
			}
			Self::InvalidMagic(found) => write!(f, "unexpected CRDT envelope magic `{found}`"),
			Self::Codec(msg) => write!(f, "CRDT codec error: {msg}"),
		}
	}
}

impl std::error::Error for CollabError {}

/// Unique peer identifier in a collaborative session (`person:<id>` or `token:<prefix>`).
pub type PeerId = String;

/// Whether a collaborative peer is a human editor, an AI agent, or system job.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CollabActorKind {
	Human,
	Agent,
	System,
}

/// Live cursor and selection presence for a connected editor or AI agent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollabPresence {
	pub peer_id: PeerId,
	pub display_name: String,
	pub color: String,
	pub actor_kind: CollabActorKind,
	pub focused_block: Option<String>,
	pub cursor_offset: usize,
	pub selection_end: Option<usize>,
}

/// Logical Lamport timestamp `(clock, peer_id)` providing total deterministic
/// tie-breaking across concurrent peers.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct OpStamp {
	pub clock: u64,
	pub peer_id: PeerId,
}

/// One structural block in a collaborative draft document.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollabBlock {
	pub id: String,
	pub kind: String,
	pub text: String,
	#[serde(default)]
	pub attrs: BTreeMap<String, String>,
	pub order_key: u64,
	pub deleted: bool,
	pub updated_at: OpStamp,
}

/// Inline comment thread anchored to a block and UTF-8 character range.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnchoredComment {
	pub id: String,
	pub block_id: String,
	pub start_offset: usize,
	pub end_offset: usize,
	pub author: PeerId,
	pub body: String,
	pub resolved: bool,
	pub stamp: OpStamp,
}

/// Atomic CRDT operation applied to a [`CollabRoom`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum CollabOp {
	/// Inserts or updates a block using deterministic LWW-per-block resolution.
	UpsertBlock {
		block_id: String,
		kind: String,
		text: String,
		#[serde(default)]
		attrs: BTreeMap<String, String>,
		order_key: u64,
		stamp: OpStamp,
	},
	/// Tombstones a block (preserving causality so late older updates cannot resurrect it).
	DeleteBlock { block_id: String, stamp: OpStamp },
	/// Moves an existing block to a new deterministic `order_key`.
	MoveBlock {
		block_id: String,
		order_key: u64,
		stamp: OpStamp,
	},
	/// Anchors a review comment thread to a range within a block.
	AddComment { comment: AnchoredComment },
	/// Marks an anchored comment thread resolved.
	ResolveComment { comment_id: String, stamp: OpStamp },
}

/// Incremental CRDT delta envelope (`CVDL`) sent over WebSocket or MCP draft tools.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollabDelta {
	pub magic: String,
	pub room_id: String,
	pub sender: PeerId,
	pub ops: Vec<CollabOp>,
}

impl CollabDelta {
	/// Encodes this delta envelope to JSON bytes while enforcing `limits`.
	///
	/// # Errors
	///
	/// Returns [`CollabError`] if the encoded envelope exceeds `limits`.
	pub fn to_bytes(&self, limits: DecodeLimits) -> Result<Vec<u8>, CollabError> {
		if self.ops.len() > limits.max_ops_per_delta {
			return Err(CollabError::TooManyOps {
				ops: self.ops.len(),
				limit: limits.max_ops_per_delta,
			});
		}
		let bytes = serde_json::to_vec(self).map_err(|e| CollabError::Codec(e.to_string()))?;
		if bytes.len() > limits.max_delta_bytes {
			return Err(CollabError::DeltaTooLarge {
				bytes: bytes.len(),
				limit: limits.max_delta_bytes,
			});
		}
		Ok(bytes)
	}

	/// Decodes and validates a `CVDL` envelope against `limits`.
	///
	/// # Errors
	///
	/// Returns [`CollabError`] on oversize, invalid magic, or malformed JSON.
	pub fn from_bytes(bytes: &[u8], limits: DecodeLimits) -> Result<Self, CollabError> {
		if bytes.len() > limits.max_delta_bytes {
			return Err(CollabError::DeltaTooLarge {
				bytes: bytes.len(),
				limit: limits.max_delta_bytes,
			});
		}
		let delta: Self =
			serde_json::from_slice(bytes).map_err(|e| CollabError::Codec(e.to_string()))?;
		if delta.magic != DELTA_MAGIC {
			return Err(CollabError::InvalidMagic(delta.magic));
		}
		if delta.ops.len() > limits.max_ops_per_delta {
			return Err(CollabError::TooManyOps {
				ops: delta.ops.len(),
				limit: limits.max_ops_per_delta,
			});
		}
		Ok(delta)
	}
}

/// Compacted CRDT room snapshot (`CVSN`) persisted alongside published revisions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollabSnapshot {
	pub magic: String,
	pub room_id: String,
	pub state_vector: BTreeMap<PeerId, u64>,
	pub blocks: Vec<CollabBlock>,
	pub comments: Vec<AnchoredComment>,
}

/// Deterministic collaborative draft room supporting concurrent humans and AI agents.
#[derive(Clone, Debug)]
pub struct CollabRoom {
	room_id: String,
	limits: DecodeLimits,
	lamport: u64,
	state_vector: BTreeMap<PeerId, u64>,
	blocks: BTreeMap<String, CollabBlock>,
	comments: BTreeMap<String, AnchoredComment>,
	presence: BTreeMap<PeerId, CollabPresence>,
	seen_stamps: BTreeSet<OpStamp>,
}

impl CollabRoom {
	/// Creates a new empty collaborative draft room.
	#[must_use]
	pub fn new(room_id: impl Into<String>) -> Self {
		Self::with_limits(room_id, DecodeLimits::relay_default())
	}

	/// Creates a collaborative room enforcing custom `DecodeLimits`.
	#[must_use]
	pub fn with_limits(room_id: impl Into<String>, limits: DecodeLimits) -> Self {
		Self {
			room_id: room_id.into(),
			limits,
			lamport: 0,
			state_vector: BTreeMap::new(),
			blocks: BTreeMap::new(),
			comments: BTreeMap::new(),
			presence: BTreeMap::new(),
			seen_stamps: BTreeSet::new(),
		}
	}

	/// Restores a room from a compacted `CVSN` snapshot.
	///
	/// # Errors
	///
	/// Returns [`CollabError::InvalidMagic`] if the snapshot header is invalid.
	pub fn from_snapshot(snapshot: CollabSnapshot) -> Result<Self, CollabError> {
		if snapshot.magic != SNAPSHOT_MAGIC {
			return Err(CollabError::InvalidMagic(snapshot.magic));
		}
		let mut room = Self::new(snapshot.room_id);
		room.lamport = snapshot.state_vector.values().copied().max().unwrap_or(0);
		room.state_vector = snapshot.state_vector;
		for block in snapshot.blocks {
			room.seen_stamps.insert(block.updated_at.clone());
			room.blocks.insert(block.id.clone(), block);
		}
		for comment in snapshot.comments {
			room.seen_stamps.insert(comment.stamp.clone());
			room.comments.insert(comment.id.clone(), comment);
		}
		Ok(room)
	}

	/// Returns the stable room identifier.
	#[must_use]
	pub fn room_id(&self) -> &str {
		&self.room_id
	}

	/// Returns the current vector clock mapping `peer_id -> highest clock`.
	#[must_use]
	pub const fn state_vector(&self) -> &BTreeMap<PeerId, u64> {
		&self.state_vector
	}

	/// Updates or inserts presence for a connected editor or AI agent.
	pub fn set_presence(&mut self, presence: CollabPresence) {
		self.presence.insert(presence.peer_id.clone(), presence);
	}

	/// Removes a disconnected peer from live presence.
	pub fn remove_presence(&mut self, peer_id: &str) {
		self.presence.remove(peer_id);
	}

	/// Lists currently active peers in the room.
	#[must_use]
	pub fn active_peers(&self) -> Vec<CollabPresence> {
		self.presence.values().cloned().collect()
	}

	/// Mints the next monotonic Lamport stamp for `peer_id`.
	pub fn next_stamp(&mut self, peer_id: impl Into<PeerId>) -> OpStamp {
		let peer_id = peer_id.into();
		self.lamport += 1;
		let entry = self.state_vector.entry(peer_id.clone()).or_insert(0);
		if self.lamport > *entry {
			*entry = self.lamport;
		}
		OpStamp {
			clock: self.lamport,
			peer_id,
		}
	}

	/// Convenience helper creating and applying a local block upsert delta.
	///
	/// # Errors
	///
	/// Returns [`CollabError`] if limits are exceeded.
	pub fn upsert_block(
		&mut self,
		peer_id: impl Into<PeerId>,
		block_id: impl Into<String>,
		kind: impl Into<String>,
		text: impl Into<String>,
		order_key: u64,
	) -> Result<CollabDelta, CollabError> {
		let sender = peer_id.into();
		let stamp = self.next_stamp(sender.clone());
		let delta = CollabDelta {
			magic: DELTA_MAGIC.to_owned(),
			room_id: self.room_id.clone(),
			sender,
			ops: vec![CollabOp::UpsertBlock {
				block_id: block_id.into(),
				kind: kind.into(),
				text: text.into(),
				attrs: BTreeMap::new(),
				order_key,
				stamp,
			}],
		};
		self.apply_delta(&delta)?;
		Ok(delta)
	}

	/// Applies a remote or local `CVDL` delta idempotently and commutatively.
	///
	/// Returns how many operations mutated room state.
	///
	/// # Errors
	///
	/// Returns [`CollabError`] if any operation violates [`DecodeLimits`].
	pub fn apply_delta(&mut self, delta: &CollabDelta) -> Result<usize, CollabError> {
		if delta.magic != DELTA_MAGIC {
			return Err(CollabError::InvalidMagic(delta.magic.clone()));
		}
		if delta.ops.len() > self.limits.max_ops_per_delta {
			return Err(CollabError::TooManyOps {
				ops: delta.ops.len(),
				limit: self.limits.max_ops_per_delta,
			});
		}

		let mut applied = 0usize;
		for op in &delta.ops {
			if self.apply_op(op)? {
				applied += 1;
			}
		}
		Ok(applied)
	}

	fn observe_stamp(&mut self, stamp: &OpStamp) {
		if stamp.clock > self.lamport {
			self.lamport = stamp.clock;
		}
		let entry = self.state_vector.entry(stamp.peer_id.clone()).or_insert(0);
		if stamp.clock > *entry {
			*entry = stamp.clock;
		}
	}

	fn apply_op(&mut self, op: &CollabOp) -> Result<bool, CollabError> {
		match op {
			CollabOp::UpsertBlock {
				block_id,
				kind,
				text,
				attrs,
				order_key,
				stamp,
			} => {
				if text.len() > self.limits.max_block_bytes {
					return Err(CollabError::BlockTooLarge {
						bytes: text.len(),
						limit: self.limits.max_block_bytes,
					});
				}
				if !self.blocks.contains_key(block_id)
					&& self.blocks.len() >= self.limits.max_blocks
				{
					return Err(CollabError::DocumentBlockLimit {
						blocks: self.blocks.len() + 1,
						limit: self.limits.max_blocks,
					});
				}
				self.observe_stamp(stamp);
				if !self.seen_stamps.insert(stamp.clone()) {
					return Ok(false);
				}
				let should_replace = self
					.blocks
					.get(block_id)
					.is_none_or(|existing| stamp > &existing.updated_at);
				if should_replace {
					self.blocks.insert(
						block_id.clone(),
						CollabBlock {
							id: block_id.clone(),
							kind: kind.clone(),
							text: text.clone(),
							attrs: attrs.clone(),
							order_key: *order_key,
							deleted: false,
							updated_at: stamp.clone(),
						},
					);
					return Ok(true);
				}
				Ok(false)
			}
			CollabOp::DeleteBlock { block_id, stamp } => {
				self.observe_stamp(stamp);
				if !self.seen_stamps.insert(stamp.clone()) {
					return Ok(false);
				}
				if let Some(block) = self.blocks.get_mut(block_id)
					&& stamp > &block.updated_at
				{
					block.deleted = true;
					block.updated_at = stamp.clone();
					return Ok(true);
				}
				Ok(false)
			}
			CollabOp::MoveBlock {
				block_id,
				order_key,
				stamp,
			} => {
				self.observe_stamp(stamp);
				if !self.seen_stamps.insert(stamp.clone()) {
					return Ok(false);
				}
				if let Some(block) = self.blocks.get_mut(block_id)
					&& stamp > &block.updated_at
				{
					block.order_key = *order_key;
					block.updated_at = stamp.clone();
					return Ok(true);
				}
				Ok(false)
			}
			CollabOp::AddComment { comment } => {
				self.observe_stamp(&comment.stamp);
				if !self.seen_stamps.insert(comment.stamp.clone()) {
					return Ok(false);
				}
				let should_replace = self
					.comments
					.get(&comment.id)
					.is_none_or(|existing| comment.stamp > existing.stamp);
				if should_replace {
					self.comments.insert(comment.id.clone(), comment.clone());
					return Ok(true);
				}
				Ok(false)
			}
			CollabOp::ResolveComment { comment_id, stamp } => {
				self.observe_stamp(stamp);
				if !self.seen_stamps.insert(stamp.clone()) {
					return Ok(false);
				}
				if let Some(comment) = self.comments.get_mut(comment_id)
					&& stamp > &comment.stamp
				{
					comment.resolved = true;
					comment.stamp = stamp.clone();
					return Ok(true);
				}
				Ok(false)
			}
		}
	}

	/// Returns all non-deleted blocks in deterministic `(order_key, id)` order.
	#[must_use]
	pub fn live_blocks(&self) -> Vec<CollabBlock> {
		let mut live: Vec<CollabBlock> = self
			.blocks
			.values()
			.filter(|b| !b.deleted)
			.cloned()
			.collect();
		live.sort_by(|a, b| (a.order_key, &a.id).cmp(&(b.order_key, &b.id)));
		live
	}

	/// Lists anchored comment threads (optionally excluding resolved threads).
	#[must_use]
	pub fn comments(&self, include_resolved: bool) -> Vec<AnchoredComment> {
		self.comments
			.values()
			.filter(|c| include_resolved || !c.resolved)
			.cloned()
			.collect()
	}

	/// Exports the live blocks as clean Markdown.
	#[must_use]
	pub fn to_markdown(&self) -> String {
		self.live_blocks()
			.into_iter()
			.map(|b| match b.kind.as_str() {
				"heading" => {
					let level = b
						.attrs
						.get("level")
						.and_then(|v| v.parse::<usize>().ok())
						.unwrap_or(2)
						.clamp(1, 6);
					format!("{} {}", "#".repeat(level), b.text)
				}
				"list_item" => format!("- {}", b.text),
				"blockquote" => format!("> {}", b.text),
				_ => b.text,
			})
			.collect::<Vec<_>>()
			.join("\n\n")
	}

	/// Compacts the room into a portable `CVSN` snapshot envelope.
	#[must_use]
	pub fn snapshot(&self) -> CollabSnapshot {
		CollabSnapshot {
			magic: SNAPSHOT_MAGIC.to_owned(),
			room_id: self.room_id.clone(),
			state_vector: self.state_vector.clone(),
			blocks: self.blocks.values().cloned().collect(),
			comments: self.comments.values().cloned().collect(),
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn concurrent_human_and_agent_edits_merge_commutatively_without_clobbering() {
		let mut room_a = CollabRoom::new("doc:privacy-policy");
		let mut room_b = CollabRoom::new("doc:privacy-policy");

		let human_delta = room_a
			.upsert_block("person:alice", "b1", "heading", "Privacy Policy", 10)
			.unwrap();
		let agent_delta = room_b
			.upsert_block(
				"token:lkc_agent01",
				"b2",
				"paragraph",
				"We never sell personal data.",
				20,
			)
			.unwrap();

		// Deliver in opposite orders to verify commutativity + idempotency.
		room_a.apply_delta(&agent_delta).unwrap();
		room_b.apply_delta(&human_delta).unwrap();
		assert_eq!(room_a.apply_delta(&agent_delta).unwrap(), 0);

		assert_eq!(room_a.live_blocks(), room_b.live_blocks());
		assert_eq!(room_a.live_blocks().len(), 2);
		assert!(room_a.to_markdown().contains("Privacy Policy"));
		assert!(
			room_a
				.to_markdown()
				.contains("We never sell personal data.")
		);

		let snap = room_a.snapshot();
		let restored = CollabRoom::from_snapshot(snap).unwrap();
		assert_eq!(restored.live_blocks(), room_a.live_blocks());
	}

	#[test]
	fn relay_decode_limits_reject_oversized_deltas_and_bad_magic() {
		let limits = DecodeLimits {
			max_delta_bytes: 128,
			max_ops_per_delta: 2,
			max_block_bytes: 16,
			max_blocks: 4,
		};
		let oversized = vec![b' '; 256];
		assert!(matches!(
			CollabDelta::from_bytes(&oversized, limits),
			Err(CollabError::DeltaTooLarge { .. })
		));

		let bad_magic = br#"{"magic":"NOPE","room_id":"r","sender":"p","ops":[]}"#;
		assert!(matches!(
			CollabDelta::from_bytes(bad_magic, limits),
			Err(CollabError::InvalidMagic(_))
		));

		let mut room = CollabRoom::with_limits("doc:capped", limits);
		assert!(matches!(
			room.upsert_block("p", "b1", "paragraph", "0123456789abcdef_overflow", 1),
			Err(CollabError::BlockTooLarge { .. })
		));
	}
}
