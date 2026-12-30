//! RFC 6962 / C2SP Merkle transparency log proofs, signed checkpoints, and an
//! explicit anti-equivocation monitor state machine.
//!
//! Anchoring deployment policies and LeptosKit Cloud attestations in a public
//! append-only log prevents targeted split-view attacks (serving an honest
//! policy to scanners and a backdoored policy to one victim).

use ed25519_dalek::Signature;
use ed25519_dalek::Signer as _;
use ed25519_dalek::SigningKey;
use ed25519_dalek::VerifyingKey;
use serde::Deserialize;
use serde::Serialize;
use sha2::Digest as _;
use sha2::Sha256;

/// Domain prefix prepended to every signed checkpoint statement.
const CHECKPOINT_CONTEXT: &[u8] = b"leptoskit-transparency-checkpoint-v1:";

/// RFC 6962 leaf hash prefix (`0x00 || data`).
const LEAF_PREFIX: u8 = 0x00;
/// RFC 6962 interior node hash prefix (`0x01 || left || right`).
const NODE_PREFIX: u8 = 0x01;

/// Errors raised when constructing or verifying transparency proofs.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TransparencyError {
	/// A hex digest or signature had the wrong length or characters.
	#[error("invalid hex encoding for {0}")]
	InvalidHex(&'static str),
	/// Leaf index or tree size bounds were violated.
	#[error("invalid Merkle tree bounds: {0}")]
	InvalidBounds(String),
	/// Checkpoint Ed25519 signature did not verify against the pinned log key.
	#[error("transparency checkpoint signature did not verify")]
	BadSignature,
	/// Inclusion proof root did not match the signed checkpoint root.
	#[error("Merkle inclusion proof does not match signed checkpoint root")]
	InclusionMismatch,
	/// Consistency proof did not prove an append-only extension of the prior root.
	#[error("Merkle consistency proof failed: log history was rewritten")]
	ConsistencyMismatch,
	/// Checkpoint origin differed from the pinned log origin.
	#[error("checkpoint origin `{actual}` does not match pinned `{expected}`")]
	WrongOrigin {
		/// Pinned log origin.
		expected: String,
		/// Origin inside checkpoint.
		actual: String,
	},
	/// A newer checkpoint had a smaller tree size than a previously seen one.
	#[error("transparency log rollback: tree size shrank from {previous} to {current}")]
	Rollback {
		/// Previously pinned tree size.
		previous: u64,
		/// Smaller tree size received later.
		current: u64,
	},
	/// Two checkpoints claimed the same tree size with different root hashes.
	#[error("transparency log equivocation at tree size {tree_size}: conflicting roots")]
	Equivocation {
		/// Tree size with conflicting roots.
		tree_size: u64,
	},
}

/// Signed Merkle tree head (C2SP-style checkpoint).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignedCheckpoint {
	/// Canonical origin identifying the transparency log.
	pub origin: String,
	/// Number of entries in the append-only log.
	pub tree_size: u64,
	/// Lowercase hex SHA-256 Merkle root hash over the `tree_size` leaves.
	pub root_hash: String,
	/// Unix timestamp (seconds) when the log signed this checkpoint.
	pub timestamp_unix: u64,
	/// Lowercase hex Ed25519 public key of the log signer.
	pub public_key: String,
	/// Lowercase hex 64-byte Ed25519 signature over the canonical checkpoint body.
	pub signature: String,
}

impl SignedCheckpoint {
	/// Signs a new checkpoint for `origin`, `tree_size`, and `root_hash`.
	#[must_use]
	pub fn sign(
		origin: &str,
		tree_size: u64,
		root_hash: [u8; 32],
		timestamp_unix: u64,
		key: &SigningKey,
	) -> Self {
		let root_hex = hex::encode(root_hash);
		let sig = with_checkpoint_message(origin, tree_size, &root_hex, timestamp_unix, |msg| {
			key.sign(msg)
		});
		Self {
			origin: origin.to_owned(),
			tree_size,
			root_hash: root_hex,
			timestamp_unix,
			public_key: hex::encode(key.verifying_key().as_bytes()),
			signature: hex::encode(sig.to_bytes()),
		}
	}

	/// Verifies this checkpoint's origin and strict Ed25519 signature against `key`.
	pub fn verify(
		&self,
		expected_origin: &str,
		key: &VerifyingKey,
	) -> Result<[u8; 32], TransparencyError> {
		if self.origin != expected_origin {
			return Err(TransparencyError::WrongOrigin {
				expected: expected_origin.to_owned(),
				actual: self.origin.clone(),
			});
		}

		let root = decode_hash(&self.root_hash)?;
		let sig_bytes = decode_signature(&self.signature)?;
		let sig = Signature::from_bytes(&sig_bytes);
		with_checkpoint_message(
			&self.origin,
			self.tree_size,
			&self.root_hash,
			self.timestamp_unix,
			|msg| key.verify_strict(msg, &sig),
		)
		.map_err(|_| TransparencyError::BadSignature)?;
		Ok(root)
	}
}

/// Merkle inclusion proof showing `leaf_index` is committed in `tree_size`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InclusionProof {
	/// Zero-based leaf position in the log.
	pub leaf_index: u64,
	/// Tree size against which this proof was generated.
	pub tree_size: u64,
	/// Ordered sibling hashes (lowercase hex SHA-256) from leaf to root.
	pub hashes: Vec<String>,
}

/// Merkle consistency proof showing `old_size` is an append-only prefix of `new_size`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConsistencyProof {
	/// Earlier pinned tree size.
	pub old_size: u64,
	/// Newer tree size (`>= old_size`).
	pub new_size: u64,
	/// Ordered audit hashes (lowercase hex SHA-256).
	pub hashes: Vec<String>,
}

/// Precomputed `SHA-256("")` used as the RFC 6962 empty tree root hash.
const EMPTY_TREE_HASH: [u8; 32] = [
	0xe3, 0xb0, 0xc4, 0x42, 0x98, 0xfc, 0x1c, 0x14, 0x9a, 0xfb, 0xf4, 0xc8, 0x99, 0x6f, 0xb9, 0x24,
	0x27, 0xae, 0x41, 0xe4, 0x64, 0x9b, 0x93, 0x4c, 0xa4, 0x95, 0x99, 0x1b, 0x78, 0x52, 0xb8, 0x55,
];

/// Append-only RFC 6962 Merkle log with amortized O(1) appends and O(log N)
/// root hashes, inclusion proofs, and consistency proofs.
///
/// Internally caches every complete aligned power-of-two subtree hash in
/// `levels[k]` (where `levels[0]` holds leaf hashes and `levels[k][i]` holds
/// the root of leaves `[i * 2^k .. (i + 1) * 2^k)`). Wire serialization stores
/// only `leaves` so persisted logs remain byte-for-byte compatible.
#[derive(Debug, Clone, Default)]
pub struct MerkleLog {
	levels: Vec<Vec<[u8; 32]>>,
}

#[derive(Deserialize)]
struct MerkleLogWire {
	leaves: Vec<[u8; 32]>,
}

impl Serialize for MerkleLog {
	fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
	where
		S: serde::Serializer,
	{
		use serde::ser::SerializeStruct as _;

		let mut state = serializer.serialize_struct("MerkleLog", 1)?;
		state.serialize_field("leaves", self.leaves())?;
		state.end()
	}
}

impl<'de> Deserialize<'de> for MerkleLog {
	fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
	where
		D: serde::Deserializer<'de>,
	{
		let wire = MerkleLogWire::deserialize(deserializer)?;
		Ok(Self::from_leaves(wire.leaves))
	}
}

impl MerkleLog {
	/// Creates an empty append-only Merkle log.
	#[must_use]
	pub fn new() -> Self {
		Self::default()
	}

	/// Rebuilds the cached interior levels from an ordered list of leaf hashes.
	#[must_use]
	fn from_leaves(leaves: Vec<[u8; 32]>) -> Self {
		if leaves.is_empty() {
			return Self::default();
		}

		let height = (usize::BITS - leaves.len().leading_zeros()) as usize + 1;
		let mut levels = Vec::with_capacity(height);
		levels.push(leaves);

		while levels.last().is_some_and(|level| level.len() >= 2) {
			let prev = levels.last().expect("non-empty levels");
			let mut next = Vec::with_capacity(prev.len() / 2);

			for [left, right] in prev.as_chunks::<2>().0 {
				next.push(hash_children(left, right));
			}

			levels.push(next);
		}

		Self { levels }
	}

	#[inline]
	fn leaves(&self) -> &[[u8; 32]] {
		self.levels.first().map_or(&[], Vec::as_slice)
	}

	/// Number of committed leaves.
	#[must_use]
	pub fn len(&self) -> u64 {
		self.leaves().len() as u64
	}

	/// Whether the log has no entries yet.
	#[must_use]
	pub fn is_empty(&self) -> bool {
		self.leaves().is_empty()
	}

	/// Appends `entry` and returns its zero-based leaf index.
	pub fn append(&mut self, entry: &[u8]) -> u64 {
		if self.levels.is_empty() {
			self.levels.push(Vec::new());
		}

		let index = self.levels[0].len() as u64;
		self.levels[0].push(hash_leaf(entry));

		// Whenever a level reaches an even count, its newest aligned pair forms
		// a complete power-of-two subtree at the next level up.
		let mut level = 0;

		while self.levels[level].len() & 1 == 0 {
			let count = self.levels[level].len();
			let parent = hash_children(
				&self.levels[level][count - 2],
				&self.levels[level][count - 1],
			);
			level += 1;

			if level == self.levels.len() {
				self.levels.push(Vec::new());
			}

			self.levels[level].push(parent);
		}

		index
	}

	/// Returns the RFC 6962 Merkle tree hash of the entire log in O(log N) time.
	#[must_use]
	pub fn root_hash(&self) -> [u8; 32] {
		self.subtree_hash_range(0, self.leaves().len())
	}

	/// Returns a signed checkpoint committing to the current log head.
	#[must_use]
	pub fn checkpoint(
		&self,
		origin: &str,
		timestamp_unix: u64,
		key: &SigningKey,
	) -> SignedCheckpoint {
		SignedCheckpoint::sign(origin, self.len(), self.root_hash(), timestamp_unix, key)
	}

	/// Generates an [`InclusionProof`] for `leaf_index` against `tree_size` in
	/// O(log N) time.
	pub fn inclusion_proof(
		&self,
		leaf_index: u64,
		tree_size: u64,
	) -> Result<InclusionProof, TransparencyError> {
		if tree_size == 0 || tree_size > self.len() || leaf_index >= tree_size {
			return Err(TransparencyError::InvalidBounds(format!(
				"leaf {leaf_index} out of range for tree size {tree_size} (log len {})",
				self.len()
			)));
		}

		let capacity = (u64::BITS - tree_size.leading_zeros()) as usize;
		let mut path = Vec::with_capacity(capacity);
		self.build_inclusion_path(0, tree_size as usize, leaf_index as usize, &mut path);
		Ok(InclusionProof {
			leaf_index,
			tree_size,
			hashes: path.into_iter().map(hex::encode).collect(),
		})
	}

	/// Generates a [`ConsistencyProof`] proving `old_size` is a prefix of
	/// `new_size` in O(log N) time.
	pub fn consistency_proof(
		&self,
		old_size: u64,
		new_size: u64,
	) -> Result<ConsistencyProof, TransparencyError> {
		if old_size == 0 || old_size > new_size || new_size > self.len() {
			return Err(TransparencyError::InvalidBounds(format!(
				"cannot prove consistency from {old_size} to {new_size} (log len {})",
				self.len()
			)));
		}

		let capacity = (u64::BITS - new_size.leading_zeros()) as usize + 1;
		let mut hashes = Vec::with_capacity(capacity);
		self.build_consistency_path(0, new_size as usize, old_size as usize, true, &mut hashes);
		Ok(ConsistencyProof {
			old_size,
			new_size,
			hashes: hashes.into_iter().map(hex::encode).collect(),
		})
	}

	/// Computes `MTH(leaves[start .. start + len])` in O(popcount(len)) time.
	///
	/// Precondition: `start` is aligned to the smallest power of two `>= len`,
	/// which holds for the root and every recursive RFC 6962 split.
	fn subtree_hash_range(&self, start: usize, len: usize) -> [u8; 32] {
		if len == 0 {
			return EMPTY_TREE_HASH;
		}

		// Fold set bits of `len` from LSB to MSB so chunks associate on the
		// right, matching RFC 6962's `hash(left_pow2, right_remainder)`.
		let mut remaining = len;
		let mut pos = start + len;
		let first_level = remaining.trailing_zeros() as usize;
		let first_span = 1_usize << first_level;
		pos -= first_span;
		let mut acc = self.levels[first_level][pos >> first_level];
		remaining &= remaining - 1;

		while remaining != 0 {
			let level = remaining.trailing_zeros() as usize;
			let span = 1_usize << level;
			pos -= span;
			let left = &self.levels[level][pos >> level];
			acc = hash_children(left, &acc);
			remaining &= remaining - 1;
		}

		acc
	}

	fn build_inclusion_path(
		&self,
		start: usize,
		len: usize,
		index: usize,
		out: &mut Vec<[u8; 32]>,
	) {
		if len <= 1 {
			return;
		}

		let k = largest_power_of_two_less_than(len);

		if index < k {
			self.build_inclusion_path(start, k, index, out);
			out.push(self.subtree_hash_range(start + k, len - k));
		} else {
			self.build_inclusion_path(start + k, len - k, index - k, out);
			out.push(self.levels[k.trailing_zeros() as usize][start >> k.trailing_zeros()]);
		}
	}

	fn build_consistency_path(
		&self,
		start: usize,
		len: usize,
		old_size: usize,
		complete: bool,
		out: &mut Vec<[u8; 32]>,
	) {
		if old_size == len {
			if !complete {
				out.push(self.subtree_hash_range(start, len));
			}

			return;
		}

		let k = largest_power_of_two_less_than(len);

		if old_size <= k {
			self.build_consistency_path(start, k, old_size, complete, out);
			out.push(self.subtree_hash_range(start + k, len - k));
		} else {
			self.build_consistency_path(start + k, len - k, old_size - k, false, out);
			out.push(self.levels[k.trailing_zeros() as usize][start >> k.trailing_zeros()]);
		}
	}
}

/// Computes the RFC 6962 leaf hash `SHA256(0x00 || entry)`.
#[must_use]
pub fn hash_leaf(entry: &[u8]) -> [u8; 32] {
	let mut hasher = Sha256::new();
	hasher.update([LEAF_PREFIX]);
	hasher.update(entry);
	hasher.finalize().into()
}

/// Computes the RFC 6962 interior node hash `SHA256(0x01 || left || right)`.
#[must_use]
pub fn hash_children(left: &[u8; 32], right: &[u8; 32]) -> [u8; 32] {
	let mut buf = [0u8; 65];
	buf[0] = NODE_PREFIX;
	buf[1..33].copy_from_slice(left);
	buf[33..65].copy_from_slice(right);
	Sha256::digest(buf).into()
}

/// Verifies that `entry` is included at `proof.leaf_index` under `expected_root`.
pub fn verify_inclusion(
	entry: &[u8],
	proof: &InclusionProof,
	expected_root: &[u8; 32],
) -> Result<(), TransparencyError> {
	if proof.tree_size == 0 || proof.leaf_index >= proof.tree_size {
		return Err(TransparencyError::InvalidBounds(
			"leaf_index must be strictly less than non-zero tree_size".to_owned(),
		));
	}

	let mut hash = hash_leaf(entry);
	let mut idx = proof.leaf_index;
	let mut last = proof.tree_size - 1;

	for hex_sibling in &proof.hashes {
		let sibling = decode_hash(hex_sibling)?;

		if last == 0 {
			return Err(TransparencyError::InclusionMismatch);
		}

		if idx & 1 == 1 || idx == last {
			hash = hash_children(&sibling, &hash);

			while idx != 0 && idx & 1 == 0 {
				idx >>= 1;
				last >>= 1;
			}
		} else {
			hash = hash_children(&hash, &sibling);
		}

		idx >>= 1;
		last >>= 1;
	}

	if last != 0 || &hash != expected_root {
		return Err(TransparencyError::InclusionMismatch);
	}

	Ok(())
}

/// Verifies RFC 6962 consistency between `(old_size, old_root)` and `(new_size, new_root)`.
pub fn verify_consistency(
	old_root: &[u8; 32],
	new_root: &[u8; 32],
	proof: &ConsistencyProof,
) -> Result<(), TransparencyError> {
	if proof.old_size == 0 || proof.old_size > proof.new_size {
		return Err(TransparencyError::InvalidBounds(
			"old_size must be positive and <= new_size".to_owned(),
		));
	}

	if proof.old_size == proof.new_size {
		return if proof.hashes.is_empty() && old_root == new_root {
			Ok(())
		} else {
			Err(TransparencyError::ConsistencyMismatch)
		};
	}

	if proof.hashes.is_empty() {
		return Err(TransparencyError::ConsistencyMismatch);
	}

	verify_consistency_nodes(
		old_root,
		new_root,
		proof.old_size,
		proof.new_size,
		&proof.hashes,
	)
}

/// Explicit state of a client-side transparency log monitor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum TransparencyState {
	/// No checkpoint observed yet.
	Empty,
	/// A verified checkpoint is pinned.
	Pinned {
		/// Pinned tree size.
		tree_size: u64,
		/// Pinned hex root hash.
		root_hash: String,
	},
	/// Terminal equivocation state: the log presented conflicting or rolled-back history.
	EquivocationDetected {
		/// Previously pinned tree size.
		previous_size: u64,
		/// Previously pinned root hash.
		previous_root: String,
		/// Conflicting reason.
		reason: String,
	},
}

/// Stateful monitor verifying monotonic checkpoints and append-only consistency.
#[derive(Debug, Clone)]
pub struct TransparencyMonitor {
	origin: String,
	key: VerifyingKey,
	state: TransparencyState,
}

impl TransparencyMonitor {
	/// Creates a new monitor pinned to `origin` and `key`.
	#[must_use]
	pub fn new(origin: impl Into<String>, key: VerifyingKey) -> Self {
		Self {
			origin: origin.into(),
			key,
			state: TransparencyState::Empty,
		}
	}

	/// Current monitor state.
	#[must_use]
	pub const fn state(&self) -> &TransparencyState {
		&self.state
	}

	/// Advances the monitor with a new [`SignedCheckpoint`] and optional
	/// [`ConsistencyProof`] from the previously pinned tree size.
	pub fn observe(
		&mut self,
		checkpoint: &SignedCheckpoint,
		consistency: Option<&ConsistencyProof>,
	) -> Result<(), TransparencyError> {
		let new_root = checkpoint.verify(&self.origin, &self.key)?;

		match self.state.clone() {
			TransparencyState::Empty => {
				self.state = TransparencyState::Pinned {
					tree_size: checkpoint.tree_size,
					root_hash: checkpoint.root_hash.clone(),
				};
				Ok(())
			}
			TransparencyState::Pinned {
				tree_size,
				root_hash,
			} => self.advance_pinned(tree_size, &root_hash, checkpoint, &new_root, consistency),
			TransparencyState::EquivocationDetected { previous_size, .. } => {
				Err(TransparencyError::Equivocation {
					tree_size: previous_size,
				})
			}
		}
	}

	fn advance_pinned(
		&mut self,
		prev_size: u64,
		prev_root_hex: &str,
		checkpoint: &SignedCheckpoint,
		new_root: &[u8; 32],
		consistency: Option<&ConsistencyProof>,
	) -> Result<(), TransparencyError> {
		if checkpoint.tree_size < prev_size {
			self.mark_equivocation(prev_size, prev_root_hex, "tree size rolled back");
			return Err(TransparencyError::Rollback {
				previous: prev_size,
				current: checkpoint.tree_size,
			});
		}

		if checkpoint.tree_size == prev_size {
			if checkpoint.root_hash != prev_root_hex {
				self.mark_equivocation(prev_size, prev_root_hex, "conflicting roots at same size");
				return Err(TransparencyError::Equivocation {
					tree_size: prev_size,
				});
			}

			return Ok(());
		}

		let prev_root = decode_hash(prev_root_hex)?;
		let Some(proof) = consistency else {
			return Err(TransparencyError::ConsistencyMismatch);
		};

		if proof.old_size != prev_size || proof.new_size != checkpoint.tree_size {
			return Err(TransparencyError::ConsistencyMismatch);
		}

		if verify_consistency(&prev_root, new_root, proof).is_err() {
			self.mark_equivocation(prev_size, prev_root_hex, "consistency proof failed");

			return Err(TransparencyError::ConsistencyMismatch);
		}

		self.state = TransparencyState::Pinned {
			tree_size: checkpoint.tree_size,
			root_hash: checkpoint.root_hash.clone(),
		};
		Ok(())
	}

	fn mark_equivocation(&mut self, previous_size: u64, previous_root: &str, reason: &str) {
		self.state = TransparencyState::EquivocationDetected {
			previous_size,
			previous_root: previous_root.to_owned(),
			reason: reason.to_owned(),
		};
	}
}

const STACK_CHECKPOINT_MSG_BYTES: usize = 256;

fn with_checkpoint_message<R>(
	origin: &str,
	tree_size: u64,
	root_hex: &str,
	timestamp_unix: u64,
	f: impl FnOnce(&[u8]) -> R,
) -> R {
	let est = CHECKPOINT_CONTEXT.len() + origin.len() + root_hex.len() + 48;

	if est <= STACK_CHECKPOINT_MSG_BYTES {
		let mut stack = [0u8; STACK_CHECKPOINT_MSG_BYTES];

		if let Some(len) =
			write_checkpoint_msg_slice(&mut stack, origin, tree_size, root_hex, timestamp_unix)
		{
			return f(&stack[..len]);
		}
	}

	let mut heap = Vec::with_capacity(est);
	let _ = write_checkpoint_msg_io(&mut heap, origin, tree_size, root_hex, timestamp_unix);
	f(&heap)
}

fn write_checkpoint_msg_slice(
	buf: &mut [u8],
	origin: &str,
	tree_size: u64,
	root_hex: &str,
	timestamp_unix: u64,
) -> Option<usize> {
	let total = buf.len();
	let mut cursor = buf;
	write_checkpoint_msg_io(&mut cursor, origin, tree_size, root_hex, timestamp_unix).ok()?;
	Some(total - cursor.len())
}

fn write_checkpoint_msg_io(
	out: &mut impl std::io::Write,
	origin: &str,
	tree_size: u64,
	root_hex: &str,
	timestamp_unix: u64,
) -> std::io::Result<()> {
	out.write_all(CHECKPOINT_CONTEXT)?;
	write!(out, "{origin}\n{tree_size}\n{root_hex}\n{timestamp_unix}\n")
}

const fn largest_power_of_two_less_than(n: usize) -> usize {
	debug_assert!(n > 1);
	1_usize << (usize::BITS - 1 - (n - 1).leading_zeros())
}

/// Evaluates RFC 6962 §2.1.4 consistency verification by tracking the old-tree
/// (`fr`) and new-tree (`sr`) running hashes as proof nodes are decoded in one
/// pass without allocating a decoded vector.
fn verify_consistency_nodes(
	old_root: &[u8; 32],
	new_root: &[u8; 32],
	old_size: u64,
	new_size: u64,
	hashes: &[String],
) -> Result<(), TransparencyError> {
	let shift = old_size.trailing_zeros();
	let mut fn_idx = (old_size - 1) >> shift;
	let mut sn_idx = (new_size - 1) >> shift;

	let (mut fr, mut sr, rest) = if old_size.is_power_of_two() {
		(*old_root, *old_root, hashes)
	} else {
		let first = decode_hash(&hashes[0])?;
		(first, first, &hashes[1..])
	};

	for hex_node in rest {
		let node = decode_hash(hex_node)?;

		if sn_idx == 0 {
			return Err(TransparencyError::ConsistencyMismatch);
		}

		if fn_idx & 1 == 1 || fn_idx == sn_idx {
			fr = hash_children(&node, &fr);
			sr = hash_children(&node, &sr);

			while fn_idx != 0 && fn_idx & 1 == 0 {
				fn_idx >>= 1;
				sn_idx >>= 1;
			}
		} else {
			sr = hash_children(&sr, &node);
		}

		fn_idx >>= 1;
		sn_idx >>= 1;
	}

	if sn_idx != 0 || &fr != old_root || &sr != new_root {
		return Err(TransparencyError::ConsistencyMismatch);
	}

	Ok(())
}

fn decode_hash(value: &str) -> Result<[u8; 32], TransparencyError> {
	let mut out = [0u8; 32];
	hex::decode_to_slice(value, &mut out).map_err(|_| TransparencyError::InvalidHex("hash"))?;
	Ok(out)
}

fn decode_signature(value: &str) -> Result<[u8; 64], TransparencyError> {
	let mut out = [0u8; 64];
	hex::decode_to_slice(value, &mut out)
		.map_err(|_| TransparencyError::InvalidHex("signature"))?;
	Ok(out)
}

#[cfg(test)]
mod tests {
	use super::*;

	/// Naive recursive RFC 6962 reference implementation used to verify the
	/// O(log N) level-cached [`MerkleLog`] produces byte-identical hashes.
	fn naive_subtree_hash(leaves: &[[u8; 32]]) -> [u8; 32] {
		match leaves.len() {
			0 => Sha256::digest([]).into(),
			1 => leaves[0],
			n => {
				let k = largest_power_of_two_less_than(n);
				let left = naive_subtree_hash(&leaves[..k]);
				let right = naive_subtree_hash(&leaves[k..]);
				hash_children(&left, &right)
			}
		}
	}

	#[test]
	fn cached_merkle_root_and_serde_match_naive_reference() {
		assert_eq!(EMPTY_TREE_HASH.as_slice(), Sha256::digest([]).as_slice());

		let mut log = MerkleLog::new();
		let mut raw_leaves = Vec::new();
		assert_eq!(log.root_hash(), naive_subtree_hash(&raw_leaves));

		for i in 0..130_u32 {
			let entry = format!("entry-{i}");
			assert_eq!(log.append(entry.as_bytes()), u64::from(i));
			raw_leaves.push(hash_leaf(entry.as_bytes()));
			assert_eq!(log.root_hash(), naive_subtree_hash(&raw_leaves));
		}

		// Verify wire format remains `{"leaves":[...]}` and round-trips cleanly.
		let json = serde_json::to_string(&log).expect("serialize MerkleLog");
		assert!(json.starts_with(r#"{"leaves":["#));
		let restored: MerkleLog = serde_json::from_str(&json).expect("deserialize MerkleLog");
		assert_eq!(restored.len(), log.len());
		assert_eq!(restored.root_hash(), log.root_hash());

		let proof = restored.inclusion_proof(73, restored.len()).unwrap();
		verify_inclusion(b"entry-73", &proof, &restored.root_hash()).unwrap();
		let consistency = restored.consistency_proof(37, restored.len()).unwrap();
		let old_root = naive_subtree_hash(&raw_leaves[..37]);
		verify_consistency(&old_root, &restored.root_hash(), &consistency).unwrap();
	}

	#[test]
	fn merkle_log_scales_to_thousands_of_entries() {
		let mut log = MerkleLog::new();
		let mut checkpoints = Vec::with_capacity(64);

		for i in 0..4096_u32 {
			let entry = format!("release-{i}");
			log.append(entry.as_bytes());

			if i == 0 || i == 127 || i == 1000 || i == 4095 {
				checkpoints.push((log.len(), log.root_hash()));
			}
		}

		let final_root = log.root_hash();

		for idx in [0_u64, 1, 127, 1024, 3000, 4095] {
			let proof = log.inclusion_proof(idx, log.len()).unwrap();
			verify_inclusion(format!("release-{idx}").as_bytes(), &proof, &final_root).unwrap();
		}

		for (old_size, old_root) in &checkpoints {
			let proof = log.consistency_proof(*old_size, log.len()).unwrap();
			verify_consistency(old_root, &final_root, &proof).unwrap();
		}
	}

	#[test]
	fn merkle_inclusion_and_consistency_hold_across_all_tree_sizes() {
		let key = SigningKey::from_bytes(&[42; 32]);
		let mut log = MerkleLog::new();
		let mut checkpoints = Vec::new();
		let mut entries = Vec::new();

		for i in 0..17_u32 {
			let entry = format!("release-entry-{i}").into_bytes();
			log.append(&entry);
			entries.push(entry);
			checkpoints.push(log.checkpoint(
				"https://tlog.example",
				1_800_000_000 + u64::from(i),
				&key,
			));
		}

		// Verify inclusion for every leaf at the final tree size.
		let final_root = checkpoints
			.last()
			.unwrap()
			.verify("https://tlog.example", &key.verifying_key())
			.unwrap();

		for (idx, entry) in entries.iter().enumerate() {
			let proof = log.inclusion_proof(idx as u64, log.len()).unwrap();
			verify_inclusion(entry, &proof, &final_root).unwrap();
			assert!(verify_inclusion(b"tampered", &proof, &final_root).is_err());
		}

		// Verify consistency between every pair (old_size <= new_size).
		for old_size in 1..=entries.len() {
			let old_root = decode_hash(&checkpoints[old_size - 1].root_hash).unwrap();

			for new_size in old_size..=entries.len() {
				let new_root = decode_hash(&checkpoints[new_size - 1].root_hash).unwrap();
				let proof = log
					.consistency_proof(old_size as u64, new_size as u64)
					.unwrap();
				verify_consistency(&old_root, &new_root, &proof).unwrap();
			}
		}
	}

	#[test]
	fn monitor_detects_rollback_and_split_view_equivocation() {
		let key = SigningKey::from_bytes(&[5; 32]);
		let mut log = MerkleLog::new();
		log.append(b"entry-0");
		let cp1 = log.checkpoint("https://tlog.example", 100, &key);
		log.append(b"entry-1");
		let cp2 = log.checkpoint("https://tlog.example", 101, &key);
		let proof_1_2 = log.consistency_proof(1, 2).unwrap();

		let mut monitor = TransparencyMonitor::new("https://tlog.example", key.verifying_key());
		monitor.observe(&cp1, None).unwrap();
		monitor.observe(&cp2, Some(&proof_1_2)).unwrap();
		assert!(matches!(
			monitor.state(),
			TransparencyState::Pinned { tree_size: 2, .. }
		));

		// Conflicting checkpoint at the same tree size triggers equivocation.
		let mut fork_log = MerkleLog::new();
		fork_log.append(b"entry-0");
		fork_log.append(b"evil-entry-1");
		let cp2_fork = fork_log.checkpoint("https://tlog.example", 102, &key);
		let err = monitor.observe(&cp2_fork, None).unwrap_err();
		assert!(matches!(
			err,
			TransparencyError::Equivocation { tree_size: 2 }
		));
		assert!(matches!(
			monitor.state(),
			TransparencyState::EquivocationDetected { .. }
		));
	}
}
