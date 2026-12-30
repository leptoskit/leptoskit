//! The guest's side of the app lifecycle: answers `leptoskit.lifecycle`, which
//! is served here rather than by the platform. See
//! [`leptoskit_bridge::lifecycle`].

use leptoskit_bridge::Bytes;
use leptoskit_bridge::CallId;
use leptoskit_bridge::Error;
use leptoskit_bridge::PluginId;
use leptoskit_bridge::Request;
use leptoskit_bridge::lifecycle::AppState;
use leptoskit_bridge::lifecycle::CHANGED;
use leptoskit_bridge::lifecycle::STATE;

/// What the guest knows of the lifecycle, and the calls waiting for it to
/// change.
pub(super) struct GuestLifecycle {
	pub(super) plugin: PluginId,
	/// The newest state delivered to the guest. The platform's own newest may
	/// already be ahead; its changes arrive here in order.
	state: AppState,
	waiters: Vec<(CallId, AppState)>,
}

impl GuestLifecycle {
	pub(super) fn new(plugin: PluginId, state: AppState) -> Self {
		Self {
			plugin,
			state,
			waiters: Vec::new(),
		}
	}

	/// The reply to a guest's call, or `None` when it waits for a change.
	pub(super) fn answer(&mut self, request: &Request) -> Option<Result<Bytes, Error>> {
		match request.method {
			STATE => Some(Ok(reply(self.state))),
			CHANGED => self.answer_changed(request),
			_ => Some(Err(Error::Unavailable)),
		}
	}

	fn answer_changed(&mut self, request: &Request) -> Option<Result<Bytes, Error>> {
		let Some(from) = AppState::decode(&request.payload) else {
			return Some(Err(Error::InvalidArgument));
		};

		if from != self.state {
			return Some(Ok(reply(self.state)));
		}

		self.waiters.push((request.id, from));

		None
	}

	/// Records a delivered state, returning the calls it answers.
	pub(super) fn deliver(&mut self, state: AppState) -> Vec<CallId> {
		self.state = state;

		self.waiters
			.extract_if(.., |(_, from)| *from != state)
			.map(|(id, _)| id)
			.collect()
	}

	/// Drops a call the guest stopped waiting for. False when it isn't one of
	/// these.
	pub(super) fn cancel(&mut self, id: CallId) -> bool {
		let before = self.waiters.len();
		self.waiters.retain(|(waiter, _)| *waiter != id);
		self.waiters.len() != before
	}

	/// Rebinds to a newly registered plugin ID after replacing the guest,
	/// dropping any waits that belonged to the replaced guest.
	pub(super) fn rebind(&mut self, plugin: PluginId) {
		self.plugin = plugin;
		self.waiters.clear();
	}
}

pub(super) fn reply(state: AppState) -> Bytes {
	Bytes::copy_from_slice(&[state.code()])
}
