//! Headless exact replay of recorded [`Trace`] files against a Wasm guest.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use leptoskit_native::HeadlessBackend;
use leptoskit_native::NativeSurface;
use leptoskit_trace::Input;
use leptoskit_trace::Outcome;
use leptoskit_trace::ReplayOutcome;
use leptoskit_trace::Trace;
use leptoskit_trace::TreeFrame;
use leptoskit_trace::TreeNode;
use leptoskit_trace::TreeSnapshot;
use leptoskit_trace::sha256_hex;
use leptoskit_yoga::NodeId;
use thiserror::Error;

use crate::ABI_VERSION;
use crate::WasmError;
use crate::WasmHost;
use crate::trace::Replayer;

/// Options controlling a [`replay_with_options`] run.
#[derive(Clone, Copy, Debug, Default)]
pub struct ReplayOptions {
	/// Stop before executing the first tape entry with `seq >= until_step` and
	/// return the committed element tree at that point.
	pub until_step: Option<u64>,
}

/// Errors raised before or while loading a replay session.
#[derive(Debug, Error)]
pub enum ReplayError {
	/// The supplied guest bytes do not match the digest recorded in the trace
	/// header; exact replay requires the identical guest binary.
	#[error("guest digest mismatch: trace recorded {expected}, but guest has {found}")]
	GuestDigestMismatch {
		/// Digest recorded in the trace header.
		expected: String,
		/// Digest of the supplied guest bytes.
		found: String,
	},
	/// The trace exceeded the recorder cap and dropped entries, so exact replay
	/// is not possible.
	#[error("trace is truncated and cannot be replayed exactly")]
	TruncatedTrace,
	/// The trace was recorded against a different ABI version than this host.
	#[error("trace ABI version {found} does not match host ABI version {expected}")]
	AbiMismatch {
		/// ABI version supported by this host.
		expected: u32,
		/// ABI version recorded in the trace.
		found: u32,
	},
	/// The guest module failed to compile or instantiate.
	#[error("failed to load guest for replay: {0}")]
	Load(#[from] WasmError),
}

/// Result of a completed or stopped replay run.
#[derive(Clone, Debug)]
pub struct ReplayReport {
	/// Whether the failure reproduced, diverged, or finished cleanly.
	pub outcome: ReplayOutcome,
	/// Last tape sequence number reached, if any entries executed.
	pub last_step: Option<u64>,
	/// Number of commits applied during replay.
	pub commits: u32,
	/// Plain snapshot of the committed element tree when replay stopped.
	pub tree: TreeSnapshot,
	/// Full `DevTools` protocol tree snapshot from `NativeSurface::devtools_tree`,
	/// available when `leptoskit_wasm` is built with the `devtools` feature.
	#[cfg(feature = "devtools")]
	pub devtools_tree: leptoskit_devtools_protocol::Tree,
}

/// Replays `trace` headlessly against `guest_wasm` from start to finish.
pub fn replay(trace: &Trace, guest_wasm: &[u8]) -> Result<ReplayReport, ReplayError> {
	replay_with_options(trace, guest_wasm, ReplayOptions::default())
}

/// Replays `trace` headlessly against `guest_wasm` with [`ReplayOptions`].
pub fn replay_with_options(
	trace: &Trace,
	guest_wasm: &[u8],
	options: ReplayOptions,
) -> Result<ReplayReport, ReplayError> {
	let (report, _) = replay_with_snapshots_inner(trace, guest_wasm, options, &BTreeSet::new())?;
	Ok(report)
}

/// Replays `trace` in a single pass and captures a [`TreeSnapshot`] right before
/// each tape sequence number in `snapshot_steps`.
pub fn replay_with_snapshots(
	trace: &Trace,
	guest_wasm: &[u8],
	snapshot_steps: &[u64],
) -> Result<(ReplayReport, BTreeMap<u64, TreeSnapshot>), ReplayError> {
	let wanted: BTreeSet<u64> = snapshot_steps.iter().copied().collect();
	replay_with_snapshots_inner(trace, guest_wasm, ReplayOptions::default(), &wanted)
}

fn replay_with_snapshots_inner(
	trace: &Trace,
	guest_wasm: &[u8],
	options: ReplayOptions,
	snapshot_steps: &BTreeSet<u64>,
) -> Result<(ReplayReport, BTreeMap<u64, TreeSnapshot>), ReplayError> {
	let found_digest = sha256_hex(guest_wasm);

	if found_digest != trace.header.guest_sha256 {
		return Err(ReplayError::GuestDigestMismatch {
			expected: trace.header.guest_sha256.clone(),
			found: found_digest,
		});
	}

	if trace.truncated {
		return Err(ReplayError::TruncatedTrace);
	}

	if trace.header.abi_version != ABI_VERSION {
		return Err(ReplayError::AbiMismatch {
			expected: ABI_VERSION,
			found: trace.header.abi_version,
		});
	}

	let replayer = Replayer::new(trace.tape.clone(), trace.observations.clone());
	let mut host = WasmHost::headless_for_replay(
		guest_wasm,
		trace.header.wire_features,
		trace.header.fuel_budget,
		replayer,
	)?;

	let mut last_step = None;
	let mut snapshots = BTreeMap::new();

	while let Some((seq, is_host, kind_name)) = host.peek_replay_entry().map(|entry| {
		(
			entry.seq,
			entry.input.is_host_entry(),
			entry.input.kind_name(),
		)
	}) {
		if snapshot_steps.contains(&seq) {
			snapshots.insert(seq, snapshot_tree(&host));
		}

		if let Some(until) = options.until_step
			&& seq >= until
		{
			return Ok((
				build_report(&host, ReplayOutcome::NotReproduced, last_step),
				snapshots,
			));
		}

		if !is_host {
			let outcome = ReplayOutcome::Diverged {
				step: seq,
				expected: format!("guest to consume {kind_name}"),
				found: "guest turn returned without consuming recorded input".to_owned(),
			};

			return Ok((build_report(&host, outcome, last_step), snapshots));
		}

		let entry = host.pop_replay_entry().expect("peeked entry exists");

		if let Some(outcome) = execute_step(&mut host, trace, entry.seq, entry.input) {
			let reached = Some(host.replay_last_step());

			return Ok((build_report(&host, outcome, reached), snapshots));
		}

		let turn_end = host.replay_last_step();
		last_step = Some(turn_end);

		if let Some(div) = host.check_missed_replay_observations(turn_end) {
			return Ok((
				build_report(
					&host,
					ReplayOutcome::Diverged {
						step: div.step,
						expected: div.expected,
						found: div.found,
					},
					last_step,
				),
				snapshots,
			));
		}
	}

	Ok((
		build_report(&host, ReplayOutcome::NotReproduced, last_step),
		snapshots,
	))
}

fn execute_step(
	host: &mut WasmHost<HeadlessBackend>,
	trace: &Trace,
	seq: u64,
	input: Input,
) -> Option<ReplayOutcome> {
	let result = match input {
		Input::WireFeatures { features } => {
			if features != trace.header.wire_features {
				return Some(ReplayOutcome::Diverged {
					step: seq,
					expected: format!("wire_features={}", trace.header.wire_features),
					found: format!("wire_features={features}"),
				});
			}

			Ok(())
		}
		Input::Viewport { width, height } => {
			host.set_viewport(width, height);
			host.take_deferred_error().map_or(Ok(()), Err)
		}
		Input::Start => host.run_main_for_replay(),
		Input::DarkMode { dark } => {
			host.set_dark_mode(dark);
			Ok(())
		}
		Input::TextScale { factor } => {
			host.set_text_scale(leptoskit_native::TextScale::new(factor));
			Ok(())
		}
		Input::Event {
			wire_id,
			event_kind,
			payload,
		} => host
			.dispatch_wire_raw(wire_id, event_kind, payload.as_deref())
			.map(|_| ()),
		Input::SystemBack => host.system_back().map(|_| ()),
		Input::WakePlugins => host.wake_plugins(),
		Input::ReplaceGuest { guest_sha256, .. } => {
			return Some(ReplayOutcome::Diverged {
				step: seq,
				expected: format!("replacement guest {guest_sha256}"),
				found: "single-guest exact replay cannot switch guest binaries".to_owned(),
			});
		}
		other => {
			return Some(ReplayOutcome::Diverged {
				step: seq,
				expected: "host entry".to_owned(),
				found: other.kind_name().to_owned(),
			});
		}
	};

	match result {
		Ok(()) => None,
		Err(error) => Some(classify_error(host, trace, error)),
	}
}

fn classify_error(
	host: &mut WasmHost<HeadlessBackend>,
	trace: &Trace,
	error: WasmError,
) -> ReplayOutcome {
	if let Some(div) = host.take_replay_divergence() {
		return ReplayOutcome::Diverged {
			step: div.step,
			expected: div.expected,
			found: div.found,
		};
	}

	let step = host.replay_last_step();

	let observed = match error {
		WasmError::Trap(message) => {
			let panic = host.read_panic_info();
			Outcome::Trap {
				step,
				message,
				panic,
			}
		}
		WasmError::OutOfFuel => Outcome::OutOfFuel { step },
		WasmError::ResourceLimitExceeded => Outcome::ResourceLimit { step },
		other => Outcome::Trap {
			step,
			message: other.to_string(),
			panic: None,
		},
	};

	if outcomes_match(&trace.outcome, &observed) {
		ReplayOutcome::Reproduced {
			step,
			outcome: observed,
		}
	} else {
		ReplayOutcome::Diverged {
			step,
			expected: format!("{:?}", trace.outcome),
			found: format!("{observed:?}"),
		}
	}
}

fn outcomes_match(expected: &Outcome, found: &Outcome) -> bool {
	match (expected, found) {
		(
			Outcome::Trap {
				step: exp_step,
				message: exp_msg,
				panic: exp_panic,
			},
			Outcome::Trap {
				step: got_step,
				message: got_msg,
				panic: got_panic,
			},
		) => {
			if exp_step != got_step || exp_panic != got_panic {
				return false;
			}

			exp_panic.is_some() || exp_msg == got_msg
		}
		(Outcome::OutOfFuel { step: a }, Outcome::OutOfFuel { step: b })
		| (Outcome::ResourceLimit { step: a }, Outcome::ResourceLimit { step: b }) => a == b,
		_ => false,
	}
}

fn build_report(
	host: &WasmHost<HeadlessBackend>,
	outcome: ReplayOutcome,
	last_step: Option<u64>,
) -> ReplayReport {
	ReplayReport {
		outcome,
		last_step,
		commits: host.commits(),
		tree: snapshot_tree(host),
		#[cfg(feature = "devtools")]
		devtools_tree: host.surface().devtools_tree(),
	}
}

fn snapshot_tree(host: &WasmHost<HeadlessBackend>) -> TreeSnapshot {
	let surface = host.surface();
	let root = surface.root().map(|id| build_tree_node(host, surface, id));
	TreeSnapshot { root }
}

fn build_tree_node(
	host: &WasmHost<HeadlessBackend>,
	surface: &NativeSurface<HeadlessBackend>,
	id: NodeId,
) -> TreeNode {
	let props = surface.props(id);
	let frame = surface.frame(id).map(|rect| TreeFrame {
		x: rect.x,
		y: rect.y,
		width: rect.width,
		height: rect.height,
	});
	let wire_node = host.wire_node(id);
	let classes = wire_node
		.map(|wire| {
			wire.class
				.split_whitespace()
				.map(str::to_owned)
				.collect::<Vec<_>>()
		})
		.unwrap_or_default();
	let label = props
		.accessibility_label
		.clone()
		.or_else(|| props.placeholder.clone());
	let source = wire_node.and_then(|wire| wire.source.clone());
	let component = wire_node.and_then(|wire| wire.component.clone());
	let wire_id = host.wire_id_for_node(id);
	let children = surface
		.children(id)
		.iter()
		.map(|&child| build_tree_node(host, surface, child))
		.collect();

	TreeNode {
		id: id.index() as u64,
		wire_id,
		kind: format!("{:?}", surface.kind(id)),
		classes,
		text: props.text.clone(),
		label,
		source,
		component,
		frame,
		children,
	}
}
