//! Rendering imports preserve the versioned guest ABI and tree invariants.

use std::collections::hash_map::Entry;

use leptoskit_log::Excerpt;
use leptoskit_native::NativeKind;

use super::Access;
use super::HostNode;
use super::HostState;
use super::HostTrap;
use super::MAX_NODE_PROPERTY_BYTES;
use super::MAX_RENDER_PROPERTY_BYTES;
use super::MAX_TREE_DEPTH;
use super::host_trap;

/// `node_create(id, kind)`: makes node `id` a widget of `kind`.
pub(crate) fn node_create(state: &mut HostState, id: i64, kind: i32) -> Result<(), HostTrap> {
	state.budget.charge(256)?;
	state.check_nodes(usize::from(!state.nodes.contains_key(&id)))?;
	let kind = leptoskit_native::wire::kind(kind).unwrap_or(NativeKind::View);
	state.preserve(id);
	let node = state.ensure_node(id);

	// A different widget kind replaces the node and everything below it.
	if node
		.kind
		.replace(kind)
		.is_some_and(|previous| previous != kind)
	{
		state.mark_dirty_structure(id);
	}

	Ok(())
}

/// `node_set_props(id, ptr, len)`: replaces node `id`'s props with the
/// `len` wire bytes at `ptr` in the guest's memory.
pub(crate) fn node_set_props(
	access: &mut impl Access,
	id: i64,
	ptr: i32,
	len: i32,
) -> Result<(), HostTrap> {
	let len = len as u32 as usize;
	let start = ptr as u32 as usize;
	let (memory, state) = access.split();
	let bytes: &[u8] = if len == 0 {
		&[]
	} else {
		memory
			.ok_or_else(|| host_trap("the module does not export memory"))?
			.get(start..start.saturating_add(len))
			.ok_or_else(|| host_trap(format!("props range {start}+{len} is out of bounds")))?
	};

	if len > MAX_NODE_PROPERTY_BYTES {
		return Err(state
			.budget
			.reject("render property limit exceeded; reload the guest"));
	}

	state.budget.charge(256 + len)?;
	let (is_new, old_bytes) = match state.nodes.get(&id) {
		Some(node) => (false, node.property_bytes),
		None => (true, 0),
	};
	state.check_nodes(usize::from(is_new))?;
	let property_bytes = state.budget.property_bytes - old_bytes + len;

	if property_bytes > MAX_RENDER_PROPERTY_BYTES {
		return Err(state
			.budget
			.reject("render retained property limit exceeded; reload the guest"));
	}

	// Decoded in place into the host's spare node, then swapped into the
	// tree: a node is large, and decoding one by value moved it several
	// times on its way there.
	state.decoded.read_wire(bytes).map_err(|error| {
		props_error(
			id,
			state.nodes.get(&id).and_then(|node| node.kind),
			bytes,
			&error,
		)
	})?;
	let wire = &mut state.decoded;
	let mut rive_bytes = if wire.props.rive.is_some() { len } else { 0 };
	let mut retained_bytes = len;

	if let Some(inputs) = wire.rive_inputs.take() {
		let previous_kind = state.nodes.get(&id).and_then(|node| node.kind);

		if wire.props.rive.is_some() || previous_kind != Some(NativeKind::Rive) {
			return Err(host_trap(
				"rive_inputs requires an existing Rive node and no replacement asset",
			));
		}

		let previous = state.nodes.get(&id).ok_or_else(|| {
			host_trap("rive_inputs has no previously installed asset on this node")
		})?;
		rive_bytes = previous.rive_bytes;
		retained_bytes += rive_bytes;

		if retained_bytes > MAX_NODE_PROPERTY_BYTES {
			return Err(state.budget.reject(
				"render property limit exceeded by retained Rive scene; reload the guest",
			));
		}

		if property_bytes + rive_bytes > MAX_RENDER_PROPERTY_BYTES {
			return Err(state
				.budget
				.reject("render retained property limit exceeded; reload the guest"));
		}

		let mut content = previous.wire.props.rive.clone().ok_or_else(|| {
			host_trap("rive_inputs has no previously installed asset on this node")
		})?;
		content
			.replace_inputs(inputs)
			.map_err(|error| host_trap(error.to_string()))?;
		wire.props.rive = Some(content);
	}

	// Not `HostState::preserve`: the decoded node borrows the state.
	if state.requested.is_some()
		&& let Entry::Vacant(entry) = state.uncommitted.entry(id)
	{
		entry.insert(state.nodes.get(&id).cloned().map(Box::new));
	}

	let node = match state.nodes.entry(id) {
		Entry::Occupied(entry) => entry.into_mut(),
		Entry::Vacant(entry) => {
			state.roots.insert(id);
			entry.insert(HostNode::default())
		}
	};
	// A `DevTools` guest names where a node was created only when it renders
	// the node in full; a bound value changing in place sends no source, so
	// the node keeps the one it had.
	if wire.source.is_none() {
		wire.source = node.wire.source.take();
		wire.component = node.wire.component.take();
	}

	// The spare keeps the node's old props until the next decode replaces
	// them.
	std::mem::swap(&mut node.wire, wire);
	node.property_bytes = retained_bytes;
	node.rive_bytes = rive_bytes;

	if !node.dirty_props {
		node.dirty_props = true;
		state.dirty_props.push(id);
	}

	state.budget.property_bytes = property_bytes + retained_bytes - len;
	Ok(())
}

/// `node_insert(parent, child, index)`: moves `child` under `parent` at
/// `index`.
pub(crate) fn node_insert(
	state: &mut HostState,
	parent: i64,
	child: i64,
	index: i32,
) -> Result<(), HostTrap> {
	let target_index = index as u32 as usize;
	let (child_exists, old_parent) = match state.nodes.get(&child) {
		Some(node) => (true, node.parent),
		None => (false, None),
	};
	let sibling_count = old_parent
		.and_then(|old| state.nodes.get(&old))
		.map_or(0, |old| old.children.len());
	let (parent_exists, parent_len, already_there, parent_parent) = match state.nodes.get(&parent) {
		Some(node) => (
			true,
			node.children.len(),
			node.children.get(target_index) == Some(&child),
			node.parent,
		),
		None => (false, 0, false, None),
	};

	// A parent whose children changed may list unchanged siblings; one already
	// at `index` under `parent` stays as it is.
	if already_there {
		return state.budget.charge(256);
	}

	let shifted = parent_len.saturating_sub(target_index);
	state
		.budget
		.charge(256 + moved_entries(sibling_count + shifted))?;

	// Walk up from the parent: finding the child means the insert would close
	// a cycle. The walk is bounded, so a hostile chain cannot stall the host.
	if parent == child {
		return Err(host_trap(format!(
			"node_insert({parent}, {child}) would make node {child} its own ancestor"
		)));
	}

	let mut ancestor = parent_parent;
	let mut depth = 1usize;

	while let Some(id) = ancestor {
		if id == child {
			return Err(host_trap(format!(
				"node_insert({parent}, {child}) would make node {child} its own ancestor"
			)));
		}

		depth += 1;

		if depth >= MAX_TREE_DEPTH {
			return Err(host_trap(format!(
				"node_insert({parent}, {child}) would nest deeper than {MAX_TREE_DEPTH} levels"
			)));
		}

		ancestor = state.nodes.get(&id).and_then(|node| node.parent);
	}

	let additional = usize::from(!parent_exists) + usize::from(!child_exists);

	if additional > 0 {
		state.check_nodes(additional)?;
	}

	state.preserve(parent);
	state.preserve(child);

	if old_parent.is_some() {
		state.detach(child);
	}

	let parent_node = if parent_exists {
		state.nodes.get_mut(&parent).expect("parent exists")
	} else {
		state.ensure_node(parent)
	};
	let clamped = target_index.min(parent_node.children.len());
	parent_node.children.insert(clamped, child);

	if !parent_node.dirty_structure {
		parent_node.dirty_structure = true;
		state.dirty_structure.push(parent);
	}

	let child_node = if child_exists {
		state.nodes.get_mut(&child).expect("child exists")
	} else {
		state.ensure_node(child)
	};
	child_node.parent = Some(parent);
	state.roots.remove(&child);
	Ok(())
}

/// `node_remove(parent, child)`: detaches `child` from `parent`.
pub(crate) fn node_remove(state: &mut HostState, parent: i64, child: i64) -> Result<(), HostTrap> {
	state
		.budget
		.charge(256 + moved_entries(state.sibling_count(child)))?;

	if state.nodes.get(&child).and_then(|node| node.parent) == Some(parent) {
		state.detach(child);
	}

	Ok(())
}

/// `node_delete(id)`: forgets node `id`, leaving its children parentless.
pub(crate) fn node_delete(state: &mut HostState, id: i64) -> Result<(), HostTrap> {
	let child_count = state.nodes.get(&id).map_or(0, |node| node.children.len());
	state
		.budget
		.charge(256 + moved_entries(state.sibling_count(id)) + 64 * child_count)?;
	state.preserve(id);
	state.detach(id);
	state.roots.remove(&id);

	if let Some(node) = state.nodes.remove(&id) {
		state.budget.property_bytes -= node.property_bytes;

		for child in node.children {
			state.preserve(child);

			if let Some(child_node) = state.nodes.get_mut(&child) {
				child_node.parent = None;
			}

			state.roots.insert(child);
		}
	}

	Ok(())
}

/// `commit()`: asks the host to render the tree under the only root, as it is
/// now, when the guest returns.
pub(crate) fn commit(state: &mut HostState) -> Result<(), HostTrap> {
	state.budget.charge(256)?;

	let root = match state.roots.len() {
		0 => return Ok(()),
		1 => *state.roots.iter().next().expect("one root"),
		_ => {
			let mut many: Vec<i64> = state.roots.iter().copied().collect();
			many.sort_unstable();
			many.truncate(9);
			return Err(excess_roots(&many, state.roots.len()));
		}
	};

	state.requested = Some(root);
	state.uncommitted.clear();
	state.commits = state.commits.saturating_add(1);
	crate::trace::on_commit(state, root)
}

/// The work of moving or scanning past `entries` of a child list. They are
/// eight bytes each and sit side by side, so the host passes several in the
/// time it reads one byte of props.
const fn moved_entries(entries: usize) -> usize {
	entries / 4
}

/// Why a node's props did not decode, as the trap's message and an error
/// record: the node and its kind, the field, the decoder's error, and the
/// bytes around where it stopped, at most [`leptoskit_log::MAX_EXCERPT_BYTES`]
/// of them.
fn props_error(
	id: i64,
	kind: Option<NativeKind>,
	bytes: &[u8],
	error: &serde_json::Error,
) -> HostTrap {
	let field = failing_field(bytes);
	let excerpt = if error.line() > 0 {
		Excerpt::at_line_column(bytes, error.line(), error.column())
	} else {
		// An error with no position: find its field's key instead.
		let at = field
			.as_deref()
			.and_then(|field| field_offset(bytes, field))
			.unwrap_or(0);
		Excerpt::around(bytes, at)
	};
	let kind = kind.map_or_else(|| "not yet created".to_owned(), |kind| kind.to_string());
	let field = field.map_or_else(String::new, |field| format!(" at `{field}`"));
	let message =
		format!("node {id} ({kind}) sent props that do not decode{field}: {error}; {excerpt}");
	log::error!(target: leptoskit_log::target::RENDER, "node_set_props: {message}");
	host_trap(message)
}

/// The path of the field `bytes` fail to decode at, such as `style.flex_grow`,
/// found by repeating the two passes of [`WireNode::from_json`]: the widget
/// props, then the keys beside them.
#[cfg(feature = "detailed-errors")]
fn failing_field(bytes: &[u8]) -> Option<String> {
	fn path<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Option<String> {
		let mut decoder = serde_json::Deserializer::from_slice(bytes);
		let path = serde_path_to_error::deserialize::<_, T>(&mut decoder)
			.err()?
			.path()
			.to_string();
		(path != "." && path != "?").then_some(path)
	}

	path::<leptoskit_native::NativeProps>(bytes)
		.or_else(|| path::<leptoskit_native::wire::Envelope>(bytes))
}

#[cfg(not(feature = "detailed-errors"))]
const fn failing_field(_bytes: &[u8]) -> Option<String> {
	None
}

/// Where the key of the last segment of `field` appears in `bytes`.
fn field_offset(bytes: &[u8], field: &str) -> Option<usize> {
	let name = field.rsplit('.').next()?.split('[').next()?;
	let key = format!("\"{name}\"");
	bytes
		.windows(key.len())
		.position(|window| window == key.as_bytes())
		.map(|at| at + key.len())
}

fn excess_roots(roots: &[i64], count: usize) -> HostTrap {
	let shown: Vec<String> = roots.iter().take(8).map(i64::to_string).collect();
	let more = if count > shown.len() { ", …" } else { "" };

	host_trap(format!(
		"commit found {} parentless nodes ({}{more}); exactly one root may be committed, so \
		 attach or delete the others first",
		count,
		shown.join(", ")
	))
}
