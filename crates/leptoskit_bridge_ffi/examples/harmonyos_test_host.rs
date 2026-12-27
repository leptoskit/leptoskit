//! The app behind `setup/scripts/harmonyos_bridge_test.sh`: a Rust service
//! that answers from a thread of its own, linked with the HarmonyOS bridge and
//! loaded by Node, whose Node-API HarmonyOS shares.
#![allow(
	unsafe_code,
	reason = "exports the constructor a generated app exports"
)]

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::PoisonError;
use std::sync::mpsc;
use std::task::Context;
use std::task::Poll;
use std::task::Waker;
use std::time::Duration;

use leptoskit_bridge::Bytes;
use leptoskit_bridge::CallId;
use leptoskit_bridge::Error;
use leptoskit_bridge::MethodId;
use leptoskit_bridge::PluginId;
use leptoskit_bridge_ffi::Buffer;
use leptoskit_bridge_ffi::app::App;
use leptoskit_bridge_ffi::app::AppService;
use leptoskit_bridge_ffi::app::NativeAppContext;
use leptoskit_bridge_ffi::app::ServiceClose;
use leptoskit_bridge_ffi::app::ServiceWork;
use leptoskit_bridge_ffi::app::create_with_context;
use leptoskit_native::HeadlessBackend;
use leptoskit_wasm::WasmHost;

const METHOD: MethodId = MethodId(7);
/// Longer than a UI turn, so an answer always needs a wake of its own.
const DELAY: Duration = Duration::from_millis(40);

#[derive(Default)]
struct Shared {
	answers: Vec<(CallId, Bytes)>,
	finished: bool,
	waker: Option<Waker>,
}

struct Echo {
	plugin: PluginId,
	shared: Arc<Mutex<Shared>>,
	jobs: mpsc::Sender<(CallId, Bytes)>,
}

impl Echo {
	fn start(host: &mut WasmHost<HeadlessBackend>, joined: PathBuf) -> Result<Self, Error> {
		let bridge = host.plugins();
		let plugin = bridge.register("echo", [METHOD])?;
		bridge.grant(plugin, METHOD, true)?;
		let shared = Arc::new(Mutex::new(Shared::default()));
		let (jobs, queue) = mpsc::channel::<(CallId, Bytes)>();
		let state = Arc::clone(&shared);
		std::thread::spawn(move || {
			for job in queue {
				std::thread::sleep(DELAY);
				update(&state, |state| state.answers.push(job));
			}

			// Work that outlives the page, as a last upload does.
			std::thread::sleep(DELAY);
			std::fs::write(joined, "joined").expect("the data directory is writable");
			update(&state, |state| state.finished = true);
		});

		Ok(Self {
			plugin,
			shared,
			jobs,
		})
	}
}

fn update(shared: &Mutex<Shared>, change: impl FnOnce(&mut Shared)) {
	let waker = {
		let mut state = shared.lock().unwrap_or_else(PoisonError::into_inner);
		change(&mut state);
		state.waker.take()
	};

	if let Some(waker) = waker {
		waker.wake();
	}
}

impl AppService for Echo {
	fn poll(
		&mut self,
		host: &mut WasmHost<HeadlessBackend>,
		context: &mut Context<'_>,
	) -> Result<ServiceWork, Error> {
		let answers = {
			let mut state = self.shared.lock().unwrap_or_else(PoisonError::into_inner);
			state.waker = Some(context.waker().clone());
			std::mem::take(&mut state.answers)
		};

		if !answers.is_empty() {
			for (call, reply) in answers {
				host.plugins().complete(call, Ok(reply))?;
			}

			host.wake_plugins().map_err(|_| Error::Native)?;
		}

		let bridge = host.plugins();
		let mut work = ServiceWork::default();

		while let Some(request) = bridge.next_request() {
			if request.plugin == self.plugin {
				self.jobs
					.send((request.id, request.payload))
					.map_err(|_| Error::Native)?;
			} else {
				work.requests.push(request);
			}
		}

		while let Some(call) = bridge.next_cancelled() {
			work.cancelled.push(call);
		}

		Ok(work)
	}

	fn close(self: Box<Self>) -> ServiceClose {
		let shared = Arc::clone(&self.shared);
		// Dropping the sender ends the thread's queue.
		drop(self);

		Box::pin(std::future::poll_fn(move |context| {
			let mut state = shared.lock().unwrap_or_else(PoisonError::into_inner);
			state.waker = Some(context.waker().clone());

			if state.finished {
				Poll::Ready(Ok(()))
			} else {
				Poll::Pending
			}
		}))
	}
}

/// Creates the app, as a generated registrant does.
///
/// # Safety
/// Inputs and output must satisfy [`create_with_context`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn leptoskit_app_create_with_context(
	wasm: *const u8,
	len: usize,
	context: *const NativeAppContext,
	error: *mut Buffer,
) -> *mut App {
	// SAFETY: The bridge owns these buffers for this call.
	unsafe {
		create_with_context(wasm, len, context, error, |app, context| {
			let joined = context.data_dir.join("joined");
			app.defer_service(Box::new(move |host| {
				Ok(Box::new(Echo::start(host, joined)?))
			}))
		})
	}
}
