//! An unfinished transition keeps its remaining updates while the transport
//! is full. Only the final frame advances the complete resume cursor.

use std::collections::VecDeque;

use super::*;

pub(super) struct PendingTransition {
	from: u64,
	pub(super) to: u64,
	full: bool,
	updates: VecDeque<SubscriptionUpdate>,
}

impl PendingTransition {
	pub(super) fn new(from: u64, updates: Vec<SubscriptionUpdate>, to: u64, full: bool) -> Self {
		Self {
			from,
			to,
			full,
			updates: updates.into(),
		}
	}

	/// A replaced or removed subscription must not receive an older queued
	/// result.
	pub(super) fn remove(&mut self, id: u32) {
		self.updates.retain(|update| update.id != id);
	}

	/// Called only after a transport slot has been reserved. No frame is lost
	/// between constructing it and handing it to that slot.
	pub(super) fn frame(&mut self) -> Option<(Outbound, bool)> {
		// Envelope overhead for `{"type":"transition","from":<u64>,"to":<u64>,"updates":[...],"full":true}`.
		const ENVELOPE_OVERHEAD: usize = 96;
		let mut chunk = Vec::new();
		let mut estimated_bytes = ENVELOPE_OVERHEAD;

		while let Some(update) = self.updates.pop_front() {
			let update_bytes = crate::live::json_encoded_len(&update).ok()?;
			let sep = usize::from(!chunk.is_empty());

			if !chunk.is_empty() && estimated_bytes + sep + update_bytes > MAX_FRAME_BYTES {
				self.updates.push_front(update);
				break;
			}

			estimated_bytes += sep + update_bytes;
			chunk.push(update);
		}

		let complete = self.updates.is_empty();
		let to = if complete { self.to } else { self.from };
		let frame = Outbound::from_frame(
			ServerFrame::Transition(Transition {
				from: self.from,
				to,
				updates: chunk,
				full: self.full,
			}),
			Some(to),
		);
		Some((frame, complete))
	}
}
