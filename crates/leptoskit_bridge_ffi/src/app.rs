//! Thread-confined application runtime for UIKit and Android hosts.
//!
//! Platform adapters drain rendering transactions and native requests after
//! each guest entry point. No platform callback runs while Rust borrows the
//! interpreter. Plugin payloads retain the binary bridge's ownership contract.

use std::collections::BTreeMap;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::ptr;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

use leptoskit_bridge::Bridge;
use leptoskit_bridge::Bytes;
use leptoskit_bridge::CallId;
use leptoskit_bridge::Error;
use leptoskit_bridge::MethodId;
use leptoskit_bridge::Plugin;
use leptoskit_bridge::PluginId;
use leptoskit_bridge::Reply;
use leptoskit_bridge::lifecycle::AppLifecycle;
use leptoskit_bridge::lifecycle::AppState;
use leptoskit_log::target;
use leptoskit_native::EventOutcome;
use leptoskit_native::HeadlessBackend;
use leptoskit_native::Mutation;
use leptoskit_native::NativeEvent;
use leptoskit_native::flatten::Flattener;
use leptoskit_wasm::WasmHost;
use leptoskit_yoga::NodeId;

use crate::Buffer;
use crate::NativeRequest;

mod binary;
#[cfg(all(feature = "devtools", not(target_arch = "wasm32")))]
mod devtools;
mod fonts;
#[cfg(not(target_arch = "wasm32"))]
mod guest;
mod lifecycle;
mod render;

#[cfg(not(target_arch = "wasm32"))]
mod rive;

#[cfg(not(target_arch = "wasm32"))]
mod plugin_host;
mod services;
mod text;
mod theme;
pub use fonts::lk_fonts_install;
pub use fonts::lk_fonts_select;
#[cfg(not(target_arch = "wasm32"))]
pub use guest::*;
#[cfg(not(target_arch = "wasm32"))]
pub use plugin_host::PluginHost;
#[cfg(not(target_arch = "wasm32"))]
pub use plugin_host::desktop_context;

#[cfg(not(target_arch = "wasm32"))]
pub use rive::lk_app_has_rive;
#[cfg(not(target_arch = "wasm32"))]
pub use rive::lk_app_rive_tick;
pub use services::AppService;
pub use services::CloseScheduler;
pub use services::ClosingApp;
pub use services::NativeServiceCallbacks;
pub use services::ServiceClose;
pub use services::ServiceInstaller;
use services::ServiceState;
pub use services::ServiceWake;
pub use services::ServiceWakeReason;
pub use services::ServiceWork;
pub use services::lk_app_activate_service;
pub use services::lk_app_begin_close;
pub use services::lk_app_close_poll;
pub use services::lk_app_close_release;
pub use services::lk_app_next_cancelled;
pub use services::lk_app_poll_service;
pub use services::lk_app_set_service_wake_reason;
pub use text::NativeTextMeasurer;
pub use text::lk_app_set_text_measurer;
pub use theme::lk_theme_install;

#[cfg(feature = "async-runtime")]
mod async_jobs;
#[cfg(feature = "async-runtime")]
pub use async_jobs::*;
#[cfg(not(feature = "async-runtime"))]
mod async_stub;
#[cfg(not(feature = "async-runtime"))]
pub use async_stub::*;
pub use leptoskit_bridge::AppContext;
pub use leptoskit_bridge::AppleOwnerKind;
pub use leptoskit_bridge::AppleOwnerResolver;
pub use leptoskit_bridge::PlatformContext;
pub use leptoskit_bridge::ReleasePlatformContext;
/// One display frame, which [`PluginHost::frame`] hands the guest.
pub use leptoskit_bridge::frame::Frame;

/// Borrowed UTF-8 directory paths and optional platform host handles used
/// during app creation.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NativeAppContext {
	pub data_dir: *const u8,
	pub data_dir_len: usize,
	pub cache_dir: *const u8,
	pub cache_dir_len: usize,
	pub platform_vm: *mut std::ffi::c_void,
	pub platform_context: *mut std::ffi::c_void,
	pub release_platform_context: Option<ReleasePlatformContext>,
}

impl NativeAppContext {
	/// Creates a directory-only context with no platform handle.
	#[must_use]
	pub const fn from_dirs(
		data_dir: *const u8,
		data_dir_len: usize,
		cache_dir: *const u8,
		cache_dir_len: usize,
	) -> Self {
		Self {
			data_dir,
			data_dir_len,
			cache_dir,
			cache_dir_len,
			platform_vm: ptr::null_mut(),
			platform_context: ptr::null_mut(),
			release_platform_context: None,
		}
	}

	unsafe fn decode(&self) -> Result<AppContext, Error> {
		unsafe fn path(bytes: *const u8, len: usize) -> Result<PathBuf, Error> {
			if bytes.is_null() || len == 0 || len > 32 * 1024 {
				return Err(Error::InvalidArgument);
			}

			// SAFETY: The caller provides readable path bytes for this call.
			let bytes = unsafe { std::slice::from_raw_parts(bytes, len) };

			if bytes.contains(&0) {
				return Err(Error::InvalidArgument);
			}

			let path =
				PathBuf::from(std::str::from_utf8(bytes).map_err(|_| Error::InvalidArgument)?);

			if !path.is_absolute() || !path.is_dir() {
				return Err(Error::InvalidArgument);
			}

			Ok(path)
		}
		// Adopt any platform handle first so failed path validation or plugin
		// installation still invokes `release_platform_context`.
		// SAFETY: The host transfers ownership of any platform handle for this
		// call on every return path.
		let platform = unsafe {
			PlatformContext::from_raw(
				self.platform_vm,
				self.platform_context,
				self.release_platform_context,
			)
		};
		// SAFETY: The host lends both path buffers for app creation.
		unsafe {
			Ok(AppContext {
				data_dir: path(self.data_dir, self.data_dir_len)?,
				cache_dir: path(self.cache_dir, self.cache_dir_len)?,
				platform,
				lifecycle: AppLifecycle::default(),
			})
		}
	}
}

/// Creates an application with OS-owned storage directories and optional
/// platform host handles for plugin factories.
///
/// # Safety
/// `wasm` and `error` obey [`create`]'s contract. `context` points to a
/// readable structure whose path pointers remain readable for their declared
/// lengths until this function returns. Paths are borrowed and copied before
/// installation. When `release_platform_context` is `Some`, ownership of
/// `platform_context` is transferred on every return path.
pub unsafe fn create_with_context(
	wasm: *const u8,
	len: usize,
	context: *const NativeAppContext,
	error: *mut Buffer,
	install: impl FnOnce(&mut App, &AppContext) -> Result<(), Error>,
) -> *mut App {
	// SAFETY: The caller upholds the same contract, and no machine code is
	// given.
	unsafe { create_packaged_with_context(wasm, len, &[], context, error, install) }
}

/// [`create_with_context`] for an app whose release build packaged its
/// guest as machine code: `package`, which the registrant embeds. The guest
/// runs that code when this build has the `compiled` feature and `wasm` is
/// the guest it was compiled from. Otherwise, as for a guest code push
/// delivered after the store build, or an empty `package`, it interprets
/// `wasm`.
///
/// # Safety
/// As for [`create_with_context`]. `package` is empty or what
/// `leptoskit_wasm::package` produced for this app's build; see
/// [`WasmHost::packaged`].
pub unsafe fn create_packaged_with_context(
	wasm: *const u8,
	len: usize,
	package: &[u8],
	context: *const NativeAppContext,
	error: *mut Buffer,
	install: impl FnOnce(&mut App, &AppContext) -> Result<(), Error>,
) -> *mut App {
	// SAFETY: The caller provides the context pointer and path storage.
	let context = unsafe {
		context
			.as_ref()
			.ok_or(Error::InvalidArgument)
			.and_then(|context| context.decode())
	};
	let package = (!package.is_empty()).then_some(package);
	// SAFETY: Input/output buffers obey the same contract as create, and the
	// caller vouches for `package`.
	unsafe {
		create_reporting(wasm, len, package, error, |app| {
			let context = context.map_err(|error| format!("app context: {error:?}"))?;
			// The plugins read the state the host writes through the app.
			app.lifecycle = context.lifecycle.clone();
			install(app, &context).map_err(|error| app.registration_failure(error))
		})
	}
}

/// One loaded guest and its installed immediate and worker Rust plugins.
pub struct App {
	host: Option<WasmHost<HeadlessBackend>>,
	service: Option<ServiceState>,
	/// The reason for the next service poll, set by the host before it wakes
	/// the guest. Consumed by [`Self::poll_service`].
	service_wake_reason: ServiceWakeReason,
	close_scheduler: Option<CloseScheduler>,
	close_wake: Option<ServiceWake>,
	routed_requests: VecDeque<leptoskit_bridge::Request>,
	routed_cancelled: VecDeque<CallId>,
	plugins: BTreeMap<u32, Box<dyn Plugin>>,
	workers: BTreeMap<u32, WorkerPlugin>,
	/// The frame clock's reserved plugin, answered here rather than by the
	/// platform: see [`leptoskit_bridge::frame`]. Registered only by a host
	/// that delivers frames ([`Self::enable_frames`]); elsewhere the guest's
	/// frame request reports `Unavailable` instead of waiting forever.
	frame_plugin: Option<PluginId>,
	/// Guest calls waiting for the next display frame.
	frame_waiters: Vec<CallId>,
	/// The app's lifecycle as the platform reports it, shared with the Rust
	/// plugins.
	lifecycle: AppLifecycle,
	/// The lifecycle as the guest reads it, on a host that reports it
	/// ([`Self::enable_lifecycle`]); elsewhere the guest's calls report
	/// `Unavailable`.
	guest_lifecycle: Option<lifecycle::GuestLifecycle>,
	/// Leaves layout-only containers out of the platform's view tree.
	flattener: Flattener,
	nodes: BTreeMap<usize, NodeId>,
	error: String,
	/// The plugin whose [`Self::register`] failed, which app creation names
	/// in its error.
	failed_plugin: Option<&'static str>,
	started: bool,
	render_failed: bool,
	/// The root the last transaction named, so an unchanged one needs no
	/// transaction of its own.
	rendered_root: Option<usize>,
	#[cfg(feature = "async-runtime")]
	async_host: AsyncHost,
	/// The report to the `DevTools` hub, when this process sends one.
	#[cfg(all(feature = "devtools", not(target_arch = "wasm32")))]
	devtools: Option<devtools::Devtools>,
}

impl App {
	/// Loads a guest without running it. Install plugins before starting.
	pub fn new(wasm: &[u8]) -> Result<Self, leptoskit_wasm::WasmError> {
		// SAFETY: no machine code is given.
		unsafe { Self::packaged(wasm, None) }
	}

	/// Loads a guest like [`Self::new`], running the machine code in
	/// `package` when this build can and it was compiled from `wasm`; see
	/// [`WasmHost::packaged`].
	///
	/// # Safety
	/// `package`, when given, is what `leptoskit_wasm::package` produced and
	/// the app packaged; its header is checked, but its code runs as it is.
	pub unsafe fn packaged(
		wasm: &[u8],
		package: Option<&[u8]>,
	) -> Result<Self, leptoskit_wasm::WasmError> {
		leptoskit_log::install();
		let backend = HeadlessBackend::new();
		// Layout measures text with the platform's own fonts so the boxes it
		// gives labels and buttons match what the native views draw.
		#[cfg(target_os = "macos")]
		let backend = backend.with_text_measurer(Arc::new(leptoskit_appkit::AppKitTextMeasurer::new()));
		// The macOS, iOS and Android renderers present a `Modal` and a
		// `Popover` in windows of their own, so they are told the real
		// kinds. Every other host still draws them in place, as a `View`.
		#[cfg(any(target_os = "macos", target_os = "ios", target_os = "android"))]
		let backend = backend.presenting_overlays();
		#[cfg(target_os = "ios")]
		let backend = backend.with_text_measurer(Arc::new(leptoskit_uikit::UIKitTextMeasurer::new()));
		#[cfg_attr(
			not(all(feature = "devtools", not(target_arch = "wasm32"))),
			expect(unused_mut, reason = "only DevTools observes the host's commits")
		)]
		// SAFETY: The caller vouches for `package`.
		let mut host = unsafe { WasmHost::packaged(backend, wasm, package) }?;
		#[cfg(all(feature = "devtools", not(target_arch = "wasm32")))]
		let devtools = devtools::Devtools::attach(&mut host);

		#[cfg_attr(
			not(all(feature = "devtools", not(target_arch = "wasm32"))),
			expect(unused_mut, reason = "only DevTools installs a plugin of its own")
		)]
		let mut app = Self {
			flattener: Flattener::for_backend(host.surface().backend()),
			host: Some(host),
			service: None,
			service_wake_reason: ServiceWakeReason::App,
			close_scheduler: None,
			close_wake: None,
			routed_requests: VecDeque::new(),
			routed_cancelled: VecDeque::new(),
			plugins: BTreeMap::new(),
			workers: BTreeMap::new(),
			frame_plugin: None,
			frame_waiters: Vec::new(),
			lifecycle: AppLifecycle::default(),
			guest_lifecycle: None,
			nodes: BTreeMap::new(),
			error: String::new(),
			failed_plugin: None,
			started: false,
			render_failed: false,
			rendered_root: None,
			#[cfg(feature = "async-runtime")]
			async_host: AsyncHost::default(),
			#[cfg(all(feature = "devtools", not(target_arch = "wasm32")))]
			devtools,
		};

		// The guest reports its own values through the `DevTools` plugin. A
		// guest finds it only in an app that reports to a hub; one that
		// can't be installed leaves the tree reported without them.
		#[cfg(all(feature = "devtools", not(target_arch = "wasm32")))]
		if let Some(plugin) = app.devtools.as_ref().map(devtools::Devtools::plugin)
			&& let Err(error) = app.install_async(plugin)
		{
			log::warn!(
				target: target::BRIDGE,
				"DevTools can't report the guest's values: {error:?}"
			);
		}

		Ok(app)
	}

	/// Borrows the application's actual interpreter for one synchronous
	/// operation.
	///
	/// Finish the operation before returning to the platform event loop. Owned
	/// identity handles and work may escape; interpreter borrows may not. Keep
	/// interpreter and transport replacement coordinated with application
	/// state.
	///
	/// ```compile_fail
	/// use leptoskit_bridge_ffi::app::App;
	/// fn escape(app: &mut App) {
	///     let future = app.with_host(|host| async move { host.commits() });
	/// }
	/// ```
	///
	/// ```compile_fail
	/// use leptoskit_bridge_ffi::app::App;
	/// fn escape(app: &mut App) {
	///     let host = app.with_host(|host| host);
	/// }
	/// ```
	pub fn with_host<T>(
		&mut self,
		operation: impl FnOnce(&mut WasmHost<HeadlessBackend>) -> T,
	) -> T {
		operation(self.host_mut())
	}

	fn host_mut(&mut self) -> &mut WasmHost<HeadlessBackend> {
		self.host
			.as_mut()
			.expect("live applications own an interpreter")
	}

	/// Installs the plugin `name` with `install`, and remembers the name when
	/// that fails, so that app creation's error says which plugin stopped the
	/// app: ``register plugin `websocket`: InvalidArgument`` rather than
	/// `register plugin: InvalidArgument`. Generated registrants install
	/// every plugin through it.
	///
	/// # Errors
	/// Whatever `install` returns.
	pub fn register<T>(
		&mut self,
		name: &'static str,
		install: impl FnOnce(&mut Self) -> Result<T, Error>,
	) -> Result<T, Error> {
		let result = install(self);

		if result.is_err() {
			self.failed_plugin = Some(name);
		}

		result
	}

	/// What app creation reports when installing plugins failed with `error`.
	fn registration_failure(&self, error: Error) -> String {
		match self.failed_plugin {
			Some(name) => format!("register plugin `{name}`: {error:?}"),
			None => format!("register plugin: {error:?}"),
		}
	}

	/// Stores one inert installer. No service runs during synchronous creation.
	/// Installation and explicit capability grants occur during activation.
	pub fn defer_service(&mut self, installer: ServiceInstaller) -> Result<(), Error> {
		if self.started || self.service.is_some() {
			return Err(Error::Busy);
		}

		self.service = Some(ServiceState::Deferred(installer));
		Ok(())
	}

	/// Activates before guest start, after the platform owns notification and
	/// retained asynchronous cleanup. The scheduler must poll on this thread.
	pub fn activate_service(
		&mut self,
		wake: ServiceWake,
		close_scheduler: CloseScheduler,
	) -> Result<(), Error> {
		if self.started {
			return Err(Error::Busy);
		}

		let installer = match self.service.take() {
			Some(ServiceState::Deferred(installer)) => installer,
			other => {
				self.service = other;
				return Err(Error::Unavailable);
			}
		};

		self.close_scheduler = Some(close_scheduler);
		self.close_wake = Some(wake.fork());
		// Timer completions wake the same coalesced platform pump as service
		// work. The callback only schedules a UI turn; it never enters the
		// interpreter from the timer thread.
		let timer_wake = wake.clone();
		self.host_mut().set_timer_wake(move || timer_wake.notify());
		self.service = Some(ServiceState::Failed);
		let service = installer(self.host_mut())?;
		self.service = Some(ServiceState::Active { service, wake });
		Ok(())
	}

	/// Records the reason for the next service poll. A host that polls on its
	/// own thread (the Apple path) calls this before [`Self::poll_service`];
	/// the guest-thread host sets it through its wake command instead.
	pub fn set_service_wake_reason(&mut self, reason: ServiceWakeReason) {
		self.service_wake_reason = reason;
	}

	/// Polls on a guest entry or a real service wake, never on an idle timer.
	/// Unrelated work remains owned until the existing platform router takes
	/// it.
	pub fn poll_service(&mut self) -> Result<(), Error> {
		let Some(service) = self.service.as_mut() else {
			return Ok(());
		};
		let host = self
			.host
			.as_mut()
			.expect("live applications own an interpreter");

		let reason = self.service_wake_reason;
		self.service_wake_reason = ServiceWakeReason::App;

		let work = match service.poll(host, reason) {
			Ok(work) => work,
			Err(error) => {
				self.fail(format!("application service: {error:?}"));
				return Err(error);
			}
		};

		self.routed_requests.extend(work.requests);
		self.routed_cancelled.extend(work.cancelled);
		Ok(())
	}

	/// Stops delivery and admission before awaiting actual task joins.
	/// Dropping the returned future retains cleanup in the installed scheduler.
	pub fn close(mut self) -> ClosingApp {
		ClosingApp::new(
			self.host.take(),
			self.service.take(),
			self.close_scheduler.take(),
			self.close_wake.take(),
		)
	}

	/// The next request for the platform. Frame requests never reach it:
	/// they wait here for [`Self::frame`].
	fn next_request(&mut self) -> Option<leptoskit_bridge::Request> {
		loop {
			let request = self.next_routed_or_queued_request()?;

			if Some(request.plugin) != self.frame_plugin {
				return Some(request);
			}

			self.frame_waiters.push(request.id);
		}
	}

	/// The next request the service handed back or the guest queued. A
	/// service drains the bridge itself, so what it hands back has not been
	/// served yet: the interpreter's own plugins take theirs here, as
	/// [`WasmHost::next_host_request`] does for the queue.
	fn next_routed_or_queued_request(&mut self) -> Option<leptoskit_bridge::Request> {
		while let Some(request) = self.routed_requests.pop_front() {
			if matches!(self.host_mut().plugins().result(request.id), Ok(None))
				&& !self.host_mut().serve(&request)
			{
				return Some(request);
			}
		}

		self.host_mut().next_host_request()
	}

	/// Every plugin answered in Rust, whose calls never reach the platform's
	/// plugin router. The interpreter's own (its timer), the frame clock, the
	/// lifecycle, and each plugin [`Self::install`] took are answered in this
	/// app. Worker and
	/// async plugins reach the platform only as the Rust job [`lk_app_worker`]
	/// or `lk_app_async` makes of each call, for its executor to run.
	pub fn rust_plugins(&self) -> Vec<PluginId> {
		let host = self
			.host
			.as_ref()
			.expect("live applications own an interpreter");
		let plugins = host
			.served_plugins()
			.chain(self.frame_plugin)
			.chain(self.guest_lifecycle.as_ref().map(|guest| guest.plugin))
			.chain(self.plugins.keys().map(|id| PluginId(*id)))
			.chain(self.workers.keys().map(|id| PluginId(*id)));

		#[cfg(feature = "async-runtime")]
		let plugins = plugins.chain(self.async_host.plugins());

		plugins.collect()
	}

	/// Routes cancellation through the same service owner as native requests.
	/// A cancelled frame request, lifecycle wait, or timer is dropped here: the
	/// platform never saw it, and the host's timer stops before its deadline.
	pub fn next_cancelled(&mut self) -> Option<CallId> {
		loop {
			let id = self
				.routed_cancelled
				.pop_front()
				.or_else(|| self.host_mut().plugins().next_cancelled())?;

			if let Some(index) = self.frame_waiters.iter().position(|waiter| *waiter == id) {
				self.frame_waiters.swap_remove(index);
				continue;
			}

			if self
				.guest_lifecycle
				.as_mut()
				.is_some_and(|guest| guest.cancel(id))
			{
				continue;
			}

			if self.host_mut().cancel_timer(id) {
				continue;
			}

			return Some(id);
		}
	}

	/// Offers the guest real sleeps over the host's timer transport. Call it
	/// before starting the guest, and only from a host whose pump calls
	/// [`lk_app_poll_timers`] or whose timer thread can wake it.
	pub fn enable_timers(&mut self) -> Result<(), Error> {
		let result = self.host_mut().enable_timers();

		match result {
			Ok(()) => Ok(()),
			Err(error) => {
				self.fail(format!("enable timers: {error}"));
				Err(Error::Native)
			}
		}
	}

	/// Completes every timer whose deadline passed, then lets the guest run.
	/// Called on the application's owner thread.
	pub fn poll_timers(&mut self) -> i32 {
		let result = self.host_mut().poll_due_timers().map(|_| ());
		self.record(result)
	}

	/// Offers the guest the display frame clock. Call it before starting the
	/// guest, and only from a host that runs a display link: it promises
	/// [`Self::frame`] on every frame while [`Self::wants_frame`] holds.
	pub fn enable_frames(&mut self) -> Result<(), Error> {
		use leptoskit_bridge::frame::FRAME_PLUGIN;
		use leptoskit_bridge::frame::NEXT_FRAME;

		if self.frame_plugin.is_some() {
			return Ok(());
		}

		let bridge = self.host_mut().plugins();
		let id = bridge.register(FRAME_PLUGIN, [NEXT_FRAME])?;
		bridge.grant(id, NEXT_FRAME, true)?;
		self.frame_plugin = Some(id);
		Ok(())
	}

	/// Whether the guest is waiting for a display frame. The platform runs
	/// its display link while this holds and pauses it otherwise.
	pub fn wants_frame(&self) -> bool {
		!self.frame_waiters.is_empty()
	}

	/// Delivers a display frame to every waiting guest call, then lets the
	/// guest run, so whatever it renders is committed in this callback.
	pub fn frame(&mut self, frame: Frame) -> Result<(), Error> {
		let waiting = std::mem::take(&mut self.frame_waiters);

		if waiting.is_empty() {
			return Ok(());
		}

		let payload = Bytes::copy_from_slice(&frame.encode());

		for id in waiting {
			match self.host_mut().plugins().complete(id, Ok(payload.clone())) {
				// The guest stopped waiting between the request and the frame.
				Ok(()) | Err(Error::InvalidCall) => {}
				Err(error) => return Err(error),
			}
		}

		Ok(())
	}

	/// Offers the guest the app's lifecycle, starting from `state`, which the
	/// Rust plugins see at once. Call it before starting the guest, and only
	/// from a host that reports every later change: it promises plugins that
	/// [`AppState::Background`] holds whenever the app is not on screen.
	pub fn enable_lifecycle(&mut self, state: AppState) -> Result<(), Error> {
		use leptoskit_bridge::lifecycle::CHANGED;
		use leptoskit_bridge::lifecycle::LIFECYCLE_PLUGIN;
		use leptoskit_bridge::lifecycle::STATE;

		if self.started || self.guest_lifecycle.is_some() {
			return Err(Error::Busy);
		}

		// Before the guest can ask a plugin for anything.
		self.lifecycle.set(state);
		let bridge = self.host_mut().plugins();
		let id = bridge.register(LIFECYCLE_PLUGIN, [STATE, CHANGED])?;
		bridge.grant(id, STATE, true)?;
		bridge.grant(id, CHANGED, true)?;
		self.guest_lifecycle = Some(lifecycle::GuestLifecycle::new(id, state));
		Ok(())
	}

	/// The app's lifecycle, as its host reports it.
	#[must_use]
	pub fn lifecycle(&self) -> &AppLifecycle {
		&self.lifecycle
	}

	/// Answers the guest calls waiting for the lifecycle to change, then lets
	/// the guest run.
	#[cfg(not(target_arch = "wasm32"))]
	fn deliver_lifecycle(&mut self, state: AppState) -> i32 {
		let Some(guest) = self.guest_lifecycle.as_mut() else {
			return 0;
		};
		let answered = guest.deliver(state);

		if answered.is_empty() {
			return 0;
		}

		for id in answered {
			let reply = Ok(lifecycle::reply(state));

			match self.host_mut().plugins().complete(id, reply) {
				// The guest stopped waiting between the request and the change.
				Ok(()) | Err(Error::InvalidCall) => {}
				Err(error) => {
					self.fail(format!("deliver the app lifecycle: {error:?}"));

					return -1;
				}
			}
		}

		let result = self.host_mut().wake_plugins();
		self.record(result)
	}

	/// Installs a selected Rust plugin and grants its declared methods.
	/// Native platform plugins are installed by their generated registrant.
	pub fn install(&mut self, plugin: Box<dyn Plugin>) -> Result<PluginId, Error> {
		let bridge = self.host_mut().plugins();
		let id = bridge.register(plugin.name(), plugin.methods().iter().copied())?;

		for method in plugin.methods() {
			bridge.grant(id, *method, true)?;
		}

		self.plugins.insert(id.0, plugin);
		Ok(id)
	}

	/// Installs blocking Rust work for execution by the platform's worker pool.
	///
	/// The host bounds outstanding jobs before taking requests. Operations for
	/// one plugin are serialized; running synchronous I/O cannot be interrupted
	/// by guest cancellation. Cancellation discards its reply while retaining
	/// the job's capacity until it actually finishes.
	pub fn install_worker(&mut self, plugin: Box<dyn Plugin + Send>) -> Result<PluginId, Error> {
		self.install_routed_worker(plugin, false)
	}

	/// Installs Rust work that must execute on the platform UI thread
	/// (`@MainActor` on Apple, `Dispatchers.Main` on Android).
	///
	/// When the guest interpreter runs on its dedicated background thread, the
	/// request is handed to the platform's UI-thread job executor and runs in
	/// place on the UI thread without hopping to the background worker pool.
	pub fn install_main(&mut self, plugin: Box<dyn Plugin + Send>) -> Result<PluginId, Error> {
		self.install_routed_worker(plugin, true)
	}

	fn install_routed_worker(
		&mut self,
		plugin: Box<dyn Plugin + Send>,
		main_thread: bool,
	) -> Result<PluginId, Error> {
		let bridge = self.host_mut().plugins();
		let id = bridge.register(plugin.name(), plugin.methods().iter().copied())?;

		for method in plugin.methods() {
			bridge.grant(id, *method, true)?;
		}

		self.workers.insert(
			id.0,
			WorkerPlugin {
				plugin: Arc::new(Mutex::new(plugin)),
				main_thread,
			},
		);
		Ok(id)
	}

	/// Installs bounded nonblocking Rust futures on the shared native runtime.
	#[cfg(feature = "async-runtime")]
	pub fn install_async(
		&mut self,
		plugin: Arc<dyn leptoskit_bridge::async_host::AsyncPlugin>,
	) -> Result<PluginId, Error> {
		let host = self
			.host
			.as_mut()
			.expect("live applications own an interpreter");
		self.async_host.install(host.plugins(), plugin)
	}

	/// Installs the `leptoskit.scene3d` plugin, through which the guest's
	/// ops reach the process's 3D scenes.
	#[cfg(feature = "scene3d")]
	pub fn enable_scene3d(&mut self) -> Result<PluginId, Error> {
		self.install_async(Arc::new(leptoskit_3d::host::Scene3dPlugin::new()))
	}

	/// Records why the app failed, for [`lk_app_error`] and the guest
	/// thread's error, and logs it. The same failure reported again, as a
	/// rejected render is on every later call, is logged once.
	fn fail(&mut self, message: impl Into<String>) {
		let message = message.into();

		if message != self.error {
			log::error!(target: target::BRIDGE, "{message}");
		}

		self.error = message;
	}

	fn record(&mut self, result: Result<(), leptoskit_wasm::WasmError>) -> i32 {
		if self.render_failed {
			return -1;
		}

		if let Some(error) = self.host_mut().render_error() {
			self.fail(error);

			return -1;
		}

		match result {
			Ok(()) => {
				self.error.clear();
				0
			}
			Err(error) => {
				self.fail(error.to_string());
				-1
			}
		}
	}
}

impl App {
	/// Runs the guest's entry point once.
	fn start(&mut self, width: f32, height: f32) -> i32 {
		if matches!(
			self.service,
			Some(ServiceState::Deferred(_) | ServiceState::Failed)
		) {
			self.fail("the app's Rust service must be activated before the guest starts");

			return -1;
		}

		if self.started || !valid_viewport(width, height) {
			self.fail("invalid viewport or application already started");

			return -1;
		}

		self.started = true;
		log::info!(target: target::BRIDGE, "starting the guest at {width}×{height}");
		let result = self.host_mut().start(width, height);
		self.record(result)
	}

	/// Replaces the running Wasm guest in place while preserving the host
	/// surface, flattener, and installed Rust plugins. A guest that fails to
	/// compile or link leaves the running guest untouched.
	///
	/// After a successful swap, `started` resets to `false` so the host can
	/// re-register any platform-native plugins on `lk_app_plugins(app)` and
	/// call `lk_app_start(app, width, height)` to render the new guest's first
	/// frame diffed against the existing native views.
	pub fn replace_guest(&mut self, wasm: &[u8]) -> Result<(), String> {
		if self.render_failed {
			return Err("cannot replace guest after a render failure".into());
		}

		if self.service.is_some() {
			return Err(
				"in-place guest replacement is not supported while a Rust service is attached; \
				 reload the runtime instead"
					.into(),
			);
		}

		// Compile and link first; any failure leaves the current guest intact.
		self.host_mut()
			.replace_guest(wasm)
			.map_err(|error| error.to_string())?;

		self.routed_requests.clear();
		self.routed_cancelled.clear();
		self.frame_waiters.clear();
		self.started = false;

		let rebind_result = (|| -> Result<(), Error> {
			if self.frame_plugin.is_some() {
				use leptoskit_bridge::frame::FRAME_PLUGIN;
				use leptoskit_bridge::frame::NEXT_FRAME;

				let bridge = self.host_mut().plugins();
				let id = bridge.register(FRAME_PLUGIN, [NEXT_FRAME])?;
				bridge.grant(id, NEXT_FRAME, true)?;
				self.frame_plugin = Some(id);
			}

			if self.guest_lifecycle.is_some() {
				use leptoskit_bridge::lifecycle::CHANGED;
				use leptoskit_bridge::lifecycle::LIFECYCLE_PLUGIN;
				use leptoskit_bridge::lifecycle::STATE;

				let bridge = self.host_mut().plugins();
				let id = bridge.register(LIFECYCLE_PLUGIN, [STATE, CHANGED])?;
				bridge.grant(id, STATE, true)?;
				bridge.grant(id, CHANGED, true)?;
				if let Some(guest) = self.guest_lifecycle.as_mut() {
					guest.rebind(id);
				}
			}

			let plugins = std::mem::take(&mut self.plugins);
			for (_, plugin) in plugins {
				self.install(plugin)?;
			}

			let workers = std::mem::take(&mut self.workers);
			for (_, worker) in workers {
				let bridge = self.host_mut().plugins();
				let (name, methods): (&str, Vec<MethodId>) = {
					let guard = worker.plugin.lock().map_err(|_| Error::Native)?;
					(guard.name(), guard.methods().to_vec())
				};
				let id = bridge.register(name, methods.iter().copied())?;
				for method in methods {
					bridge.grant(id, method, true)?;
				}

				self.workers.insert(id.0, worker);
			}

			#[cfg(feature = "async-runtime")]
			{
				let host = self
					.host
					.as_mut()
					.expect("live applications own an interpreter");
				self.async_host.reregister(host.plugins())?;
			}

			Ok(())
		})();

		if let Err(error) = rebind_result {
			let message = format!("re-register plugins after guest replacement: {error:?}");
			self.fail(message.clone());

			return Err(message);
		}

		self.error.clear();
		log::info!(
			target: target::BRIDGE,
			"replaced the guest in place ({} bytes of Wasm)",
			wasm.len()
		);
		Ok(())
	}

	/// Lays the screen out again for a new viewport or appearance.
	fn resize(&mut self, width: f32, height: f32, dark: bool) -> i32 {
		if !self.started || !valid_viewport(width, height) {
			self.fail("cannot resize before start or with an invalid viewport");

			return -1;
		}

		self.host_mut().set_viewport(width, height);
		self.host_mut().set_dark_mode(dark);
		self.record(Ok(()))
	}

	/// Leaves room for bars this wide beside what scrolls.
	fn set_scroll_bar_width(&mut self, width: f32) -> i32 {
		if !(width.is_finite() && width >= 0.0) {
			self.fail("the width of a scroll bar must not be negative");

			return -1;
		}

		self.host_mut()
			.update_backend(|backend| backend.set_scroll_bar_width(width));
		self.host_mut().scroll_bars_changed();
		self.record(Ok(()))
	}

	/// Shows text at the size the person chose for their device.
	fn set_text_scale(&mut self, factor: f32) -> i32 {
		if !(factor.is_finite() && factor > 0.0) {
			self.fail("the text scale must be a positive number");

			return -1;
		}

		self.host_mut()
			.set_text_scale(leptoskit_native::TextScale::new(factor));
		self.record(Ok(()))
	}

	/// Measures text again in the system's new fonts.
	fn fonts_changed(&mut self) -> i32 {
		#[cfg(target_os = "ios")]
		leptoskit_uikit::fonts_changed();
		self.host_mut().refresh_text_measurer();
		self.record(Ok(()))
	}

	/// Sends an event to the rendered node it names, if it still exists.
	/// While the `DevTools` hub waits to pick a node, the next press picks
	/// the node instead of reaching the guest.
	fn dispatch_event(&mut self, node: usize, event: &NativeEvent) -> i32 {
		self.offer_event(node, event).min(0)
	}

	/// Sends an event as [`Self::dispatch_event`] does, and says whether the
	/// guest handled it: 1, 0 when it did not, or -1 when it failed.
	fn offer_event(&mut self, node: usize, event: &NativeEvent) -> i32 {
		let Some(node) = self.nodes.get(&node).copied() else {
			return 0;
		};

		#[cfg(all(feature = "devtools", not(target_arch = "wasm32")))]
		if matches!(event, NativeEvent::Press)
			&& self
				.devtools
				.as_ref()
				.is_some_and(|devtools| devtools.pick(node))
		{
			return 0;
		}

		let result = self.host_mut().dispatch(node, event);
		let handled = matches!(result, Ok(EventOutcome::Handled));

		match self.record(result.map(|_| ())) {
			0 => i32::from(handled),
			failed => failed,
		}
	}

	/// Offers the platform's Back to the guest's `leptoskit_system_back`
	/// export: 1 when the guest went back, 0 when the platform should leave,
	/// as Back does when nothing handles it, or -1 when the guest failed.
	/// Before the guest has started there is nothing to go back to. The guest
	/// thread is the only caller.
	#[cfg(not(target_arch = "wasm32"))]
	fn system_back(&mut self) -> i32 {
		if !self.started {
			return 0;
		}

		let result = self.host_mut().system_back();
		let went_back = matches!(result, Ok(EventOutcome::Handled));

		match self.record(result.map(|_| ())) {
			0 => i32::from(went_back),
			failed => failed,
		}
	}

	/// Delivers a display frame to the guest calls waiting for one, then lets
	/// the guest run.
	fn deliver_frame(&mut self, frame: Frame) -> i32 {
		if let Err(error) = self.frame(frame) {
			self.fail(format!("deliver a display frame: {error:?}"));

			return -1;
		}

		let result = self.host_mut().wake_plugins();
		self.record(result)
	}

	/// Whether there is a transaction to send: committed changes, a new root,
	/// or a render failure to report.
	fn render_pending(&mut self) -> bool {
		if self.render_failed || self.host_mut().render_error().is_some() {
			return true;
		}

		let rendered_root = self.rendered_root;
		let surface = self.host_mut().surface();
		let pending = !surface.backend().log().is_empty()
			|| surface.root().map(NodeId::index) != rendered_root;

		#[cfg(all(feature = "devtools", not(target_arch = "wasm32")))]
		if !pending
			&& let (Some(devtools), Some(host)) = (self.devtools.as_ref(), self.host.as_ref())
		{
			devtools.idle(host);
		}

		pending
	}

	/// Answers up to 64 Rust plugin calls inline, then returns the next call
	/// for the platform. `Err` records why in [`Self::error`].
	fn next_platform_request(&mut self) -> Result<NextRequest, ()> {
		for _ in 0..64 {
			let Some(request) = self.next_request() else {
				return Ok(NextRequest::Idle);
			};

			if let Some(guest) = self
				.guest_lifecycle
				.as_mut()
				.filter(|guest| guest.plugin == request.plugin)
			{
				if let Some(reply) = guest.answer(&request) {
					self.complete_inline(request.id, reply)?;

					if self.has_much_to_render() {
						break;
					}
				}

				continue;
			}

			let Some(plugin) = self.plugins.get_mut(&request.plugin.0) else {
				return Ok(NextRequest::Platform(request));
			};
			let (name, methods) = (plugin.name(), plugin.methods());
			let reply = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
				plugin.invoke(request.method, request.payload)
			}))
			.unwrap_or_else(|_| {
				// This runs on the platform's UI thread under an `extern "C"`
				// entry point, where unwinding would abort the app. The
				// plugin's state is unknown, so it answers no more calls,
				// like a worker plugin whose mutex a panic poisoned. The panic
				// hook has logged where it panicked.
				log::error!(
					target: &target::plugin(name),
					"plugin `{name}` panicked in call #{} method {}; it answers no more calls",
					request.id.0,
					request.method.0,
				);
				let failed = self
					.plugins
					.insert(request.plugin.0, Box::new(FailedPlugin { name, methods }));
				let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drop(failed)));
				Err(Error::Native)
			});

			self.complete_inline(request.id, reply)?;

			if self.has_much_to_render() {
				break;
			}
		}

		Ok(NextRequest::Yield)
	}

	/// Whether answered calls changed so much that the platform should draw it
	/// before the next one is answered. Each answer may render the whole
	/// screen, and every render waits in memory until the platform takes it.
	fn has_much_to_render(&mut self) -> bool {
		self.host_mut().surface().backend().undrained_bytes() > MUCH_TO_RENDER
	}

	/// Completes a call answered in this app, then lets the guest run.
	fn complete_inline(&mut self, id: CallId, reply: Result<Bytes, Error>) -> Result<(), ()> {
		if let Err(error) = self.host_mut().plugins().complete(id, reply) {
			self.fail(format!("complete Rust plugin: {error:?}"));

			return Err(());
		}

		let result = self.host_mut().wake_plugins();

		if self.record(result) == 0 {
			Ok(())
		} else {
			Err(())
		}
	}
}

/// Stands in for an inline Rust plugin that panicked, failing its calls.
struct FailedPlugin {
	name: &'static str,
	methods: &'static [MethodId],
}

impl Plugin for FailedPlugin {
	fn name(&self) -> &'static str {
		self.name
	}

	fn methods(&self) -> &'static [MethodId] {
		self.methods
	}

	fn invoke(&mut self, _: MethodId, _: Bytes) -> Result<Bytes, Error> {
		Err(Error::Native)
	}
}

fn valid_viewport(width: f32, height: f32) -> bool {
	width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0
}

impl Drop for App {
	fn drop(&mut self) {
		let closing = ClosingApp::new(
			self.host.take(),
			self.service.take(),
			self.close_scheduler.take(),
			self.close_wake.take(),
		);
		drop(closing);
	}
}

#[derive(Clone)]
struct WorkerPlugin {
	plugin: Arc<Mutex<Box<dyn Plugin + Send>>>,
	main_thread: bool,
}

/// Independently owned work; contains no app, bridge, or interpreter reference.
pub struct RustWorker {
	plugin: Arc<Mutex<Box<dyn Plugin + Send>>>,
	method: MethodId,
	payload: Bytes,
	cancelled: Arc<AtomicBool>,
	main_thread: bool,
}

/// Thread-safe cancellation flag retained independently of the worker handle.
pub struct WorkerCancellation(Arc<AtomicBool>);

/// An independently owned reply, completed or released once by the host.
pub struct WorkerReply(Result<Reply, Error>);

/// Retains a worker implementation and payload for a drained native request.
///
/// Returns null for platform-native plugins. The original request is borrowed
/// and must still be released; its byte allocation is retained without copying.
/// A returned worker may outlive the app and be transferred to another thread.
///
/// # Safety
/// `app` is exclusively borrowed on its owning thread. `request` supplies the
/// plugin/method and live payload owner of a drained request; its other fields
/// are not read. Its owner must not have been released. The caller releases or
/// executes the returned worker once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_app_worker(
	app: *mut App,
	request: *const NativeRequest,
) -> *mut RustWorker {
	// SAFETY: Both inputs are valid borrows confined to this invocation.
	let (Some(app), Some(request)) = (unsafe { app.as_ref() }, unsafe { request.as_ref() }) else {
		return ptr::null_mut();
	};
	let Some(worker) = app.workers.get(&request.plugin) else {
		return ptr::null_mut();
	};
	// SAFETY: The request contract lends its live Bytes owner.
	let Some(payload) = (unsafe { request.payload.owner.as_ref() }) else {
		return ptr::null_mut();
	};
	Box::into_raw(Box::new(RustWorker {
		plugin: Arc::clone(&worker.plugin),
		method: MethodId(request.method),
		payload: payload.clone(),
		cancelled: Arc::new(AtomicBool::new(false)),
		main_thread: worker.main_thread,
	}))
}

/// Retains a cancellation flag before transferring a worker to its executor.
///
/// # Safety
/// `worker` is a live unexecuted worker borrowed for this call. The returned
/// token must be released once, after no caller can still borrow it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_worker_cancellation(
	worker: *const RustWorker,
) -> *mut WorkerCancellation {
	// SAFETY: The caller lends a live worker before execution takes ownership.
	unsafe { worker.as_ref() }.map_or(ptr::null_mut(), |worker| {
		Box::into_raw(Box::new(WorkerCancellation(Arc::clone(&worker.cancelled))))
	})
}

/// Whether `worker` was installed via [`App::install_main`] and must execute
/// on the platform UI thread rather than a background worker pool.
///
/// # Safety
/// `worker` is null or a live unexecuted worker borrowed for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_worker_is_main_thread(worker: *const RustWorker) -> bool {
	// SAFETY: The caller lends a live worker before execution takes ownership.
	unsafe { worker.as_ref() }.is_some_and(|worker| worker.main_thread)
}

/// Cancels work that has not entered its plugin, including work waiting for
/// another call's mutex. Does not interrupt I/O already executing in a plugin.
///
/// # Safety
/// `token` is null or a borrowed live cancellation token. Concurrent calls are
/// permitted; token release must wait until they finish.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_worker_cancel(token: *const WorkerCancellation) {
	// SAFETY: The token is lent for this call; its flag uses atomic access.
	if let Some(token) = unsafe { token.as_ref() } {
		token.0.store(true, Ordering::Release);
	}
}

/// Releases a cancellation token independently of worker/reply ownership.
///
/// # Safety
/// `token` is null or uniquely owns an unreleased token with no active borrows.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_worker_cancellation_release(token: *mut WorkerCancellation) {
	if !token.is_null() {
		// SAFETY: Ownership is transferred back exactly once.
		drop(unsafe { Box::from_raw(token) });
	}
}

/// Consumes a worker on a background thread and returns its owned reply.
///
/// This can block on plugin I/O or another call to the same plugin. It never
/// accesses the interpreter. A plugin panic becomes a native error, and poisons
/// that plugin's mutex so subsequent calls fail rather than use damaged state.
///
/// # Safety
/// `worker` is null or uniquely owns an unreleased worker from
/// [`lk_app_worker`]. Do not execute/release it again, even after cancellation.
/// Release or complete the returned reply exactly once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_worker_execute(worker: *mut RustWorker) -> *mut WorkerReply {
	if worker.is_null() {
		return Box::into_raw(Box::new(WorkerReply(Err(Error::InvalidArgument))));
	}

	// SAFETY: The caller transfers the exact allocation returned above.
	let worker = unsafe { Box::from_raw(worker) };
	let result = run_worker(
		&worker.plugin,
		worker.method,
		worker.payload,
		&worker.cancelled,
	);
	Box::into_raw(Box::new(WorkerReply(result.map(Reply::from))))
}

/// Runs one worker call unless it was cancelled first. A panic becomes a
/// native error and poisons the plugin's mutex, so later calls fail rather
/// than use damaged state.
fn run_worker(
	plugin: &Mutex<Box<dyn Plugin + Send>>,
	method: MethodId,
	payload: Bytes,
	cancelled: &AtomicBool,
) -> Result<Bytes, Error> {
	std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
		if cancelled.load(Ordering::Acquire) {
			return Err(Error::Cancelled);
		}

		let mut plugin = plugin.lock().map_err(|_| Error::Native)?;
		// A worker can spend time waiting for another invocation. Cancellation
		// during that wait must not begin a new filesystem/database operation.
		if cancelled.load(Ordering::Acquire) {
			return Err(Error::Cancelled);
		}

		plugin.invoke(method, payload)
	}))
	.unwrap_or(Err(Error::Native))
}

/// Releases work that has not started, without invoking the plugin.
///
/// # Safety
/// `worker` is null or uniquely owns an unexecuted, unreleased worker.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_worker_release(worker: *mut RustWorker) {
	if !worker.is_null() {
		// SAFETY: Ownership is returned exactly once.
		drop(unsafe { Box::from_raw(worker) });
	}
}

/// Completes a call by moving its reply bytes without copying.
///
/// The reply is consumed on every return path, including after app destruction
/// (pass a null bridge) or guest cancellation. Only the caller accesses the
/// bridge; worker execution never holds it.
///
/// # Safety
/// `bridge` is null or exclusively borrowed on its owning thread. `reply`
/// uniquely owns an unreleased reply returned by [`lk_worker_execute`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_worker_complete(
	bridge: *mut Bridge,
	id: u64,
	reply: *mut WorkerReply,
) -> i32 {
	if reply.is_null() {
		return -(Error::InvalidArgument as i32);
	}

	// SAFETY: The caller relinquishes this allocation on all paths.
	let reply = unsafe { Box::from_raw(reply) };
	// SAFETY: The host only lends its bridge on the owning thread.
	crate::status(
		unsafe { bridge.as_mut() }
			.ok_or(Error::InvalidArgument)
			.and_then(|bridge| bridge.complete_reply(CallId(id), reply.0)),
	)
}

/// Releases a reply whose app closed or whose call was cancelled.
///
/// # Safety
/// `reply` is null or uniquely owns an unreleased, uncompleted worker reply.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_worker_reply_release(reply: *mut WorkerReply) {
	if !reply.is_null() {
		// SAFETY: Ownership is returned exactly once.
		drop(unsafe { Box::from_raw(reply) });
	}
}

/// Entry-point helper used by generated application registrants.
///
/// # Safety
/// `wasm` addresses `len` bytes, and `error` is writable output storage.
/// On failure the caller must release the returned error buffer.
pub unsafe fn create(
	wasm: *const u8,
	len: usize,
	error: *mut Buffer,
	install: impl FnOnce(&mut App) -> Result<(), Error>,
) -> *mut App {
	// SAFETY: The caller upholds this function's contract.
	unsafe {
		create_reporting(wasm, len, None, error, |app| {
			install(app).map_err(|error| app.registration_failure(error))
		})
	}
}

/// [`create`], with `install` describing its own failure, and the guest's
/// machine code when the app packaged it.
///
/// # Safety
/// As for [`create`], and `package` as for [`App::packaged`].
unsafe fn create_reporting(
	wasm: *const u8,
	len: usize,
	package: Option<&[u8]>,
	error: *mut Buffer,
	install: impl FnOnce(&mut App) -> Result<(), String>,
) -> *mut App {
	if error.is_null() {
		return ptr::null_mut();
	}
	let result = if wasm.is_null() || len == 0 {
		Err("empty application bundle".to_owned())
	} else {
		// SAFETY: The host lends the input for this call only, and the caller
		// vouches for `package`.
		unsafe { App::packaged(std::slice::from_raw_parts(wasm, len), package) }
			.map_err(|error| error.to_string())
			.and_then(|mut app| {
				install(&mut app)?;
				Ok(app)
			})
	};

	match result {
		Ok(app) => {
			let engine = match app.host.as_ref().map(WasmHost::engine) {
				Some(leptoskit_wasm::Engine::Compiled) => "as machine code",
				_ => "interpreted",
			};

			log::info!(target: target::BRIDGE, "created the app from {len} bytes of Wasm, {engine}");
			Box::into_raw(Box::new(app))
		}
		Err(message) => {
			leptoskit_log::install();
			log::error!(target: target::BRIDGE, "cannot create the app: {message}");
			// SAFETY: Caller provides writable output storage.
			unsafe {
				error.write(Buffer::new(message.into()));
			}
			ptr::null_mut()
		}
	}
}

/// Destroys an application after its native tasks have been cancelled.
/// Independently retained Rust workers may finish afterward without this app.
///
/// # Safety
/// `app` is null or uniquely owns an unreleased `Box<App>`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_app_destroy(app: *mut App) {
	if !app.is_null() {
		// SAFETY: Ownership is returned by the embedding host.
		drop(unsafe { Box::from_raw(app) });
	}
}

/// Borrows the guest's plugin bridge, never a standalone bridge to destroy.
///
/// # Safety
/// The host exclusively borrows a live app on its owning thread. The returned
/// pointer may only be used until the next application operation.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_app_plugins(app: *mut App) -> *mut Bridge {
	// SAFETY: App access is exclusive for this operation.
	unsafe { app.as_mut() }.map_or(ptr::null_mut(), |app| app.host_mut().plugins())
}

/// Runs the initial guest entry point once.
///
/// # Safety
/// `app` is exclusively borrowed on its owning thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_app_start(app: *mut App, width: f32, height: f32) -> i32 {
	// SAFETY: The embedding host owns the app.
	unsafe { app.as_mut() }.map_or(-1, |app| app.start(width, height))
}

/// Replaces the running Wasm guest in place without tearing down the native
/// window or widget tree. Returns 0 on success (after which the host should
/// re-register platform plugins on `lk_app_plugins(app)` and call
/// `lk_app_start(app, width, height)`) or -1 on failure (leaving the previous
/// guest intact if compilation/linking failed).
///
/// # Safety
/// `app` is exclusively borrowed on its owning thread. `wasm` addresses `len`
/// readable bytes for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_app_replace_guest(app: *mut App, wasm: *const u8, len: usize) -> i32 {
	// SAFETY: The embedding host owns the app.
	let Some(app) = (unsafe { app.as_mut() }) else {
		return -1;
	};

	if wasm.is_null() || len == 0 || len > 32 * 1024 * 1024 {
		app.fail("replacement guest wasm must be non-empty and at most 32 MiB");

		return -1;
	}

	// SAFETY: The caller provides `len` readable bytes for this call.
	let bytes = unsafe { std::slice::from_raw_parts(wasm, len) };

	match app.replace_guest(bytes) {
		Ok(()) => 0,
		Err(error) => {
			app.fail(error);
			-1
		}
	}
}

/// Updates layout after resizing or a native appearance change.
///
/// # Safety
/// `app` is exclusively borrowed on its owning thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_app_resize(app: *mut App, width: f32, height: f32, dark: bool) -> i32 {
	// SAFETY: The embedding host owns the app.
	unsafe { app.as_mut() }.map_or(-1, |app| app.resize(width, height, dark))
}

/// Lays out what scrolls beside a bar of `width` layout units, while there is
/// more of it than fits. Call it before [`lk_app_start`] and again when the
/// bars change, on a platform whose bars take room from the content. The width
/// is 0 where they float over it.
///
/// # Safety
/// `app` is exclusively borrowed on its owning thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_app_set_scroll_bar_width(app: *mut App, width: f32) -> i32 {
	// SAFETY: The embedding host owns the app.
	unsafe { app.as_mut() }.map_or(-1, |app| app.set_scroll_bar_width(width))
}

/// Dispatches an event using the rendered node ID. Text is borrowed UTF-8.
/// Kinds: press 0, change 1, submit 2, focus 3, blur 4, scroll 5, toggle 6,
/// value change 7, press in 8,
/// and press out 9. Press in and out bracket a button's platform pressed
/// state; they restyle it with its `active:` utilities without running the
/// guest. A scroll's text is its content offset in layout units, as
/// `{"x": 0, "y": 120.5}`. Toggle text is `{"checked": true}`; value change
/// text is `{"value": 12.5}` with a finite number.
///
/// # Safety
/// `app` is exclusive; `text` addresses `len` bytes (null only when empty).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_app_event(
	app: *mut App,
	node: usize,
	kind: u32,
	text: *const u8,
	len: usize,
) -> i32 {
	// SAFETY: All inputs are borrows for this call.
	let Some(app) = (unsafe { app.as_mut() }) else {
		return -1;
	};

	// SAFETY: The caller supplies `len` readable bytes, or none.
	match unsafe { decode_event(kind, text, len) } {
		Ok(event) => app.dispatch_event(node, &event),
		Err(error) => {
			app.fail(error);
			-1
		}
	}
}

/// Offers a key press to the guest before a control acts on it, at the focused
/// node or the root: 1 when the guest handled it and the control should not
/// see it, 0 when the control may have it, -1 on failure. Text is a `KeyPress`
/// as JSON.
///
/// # Safety
/// `app` is exclusive; `text` addresses `len` bytes (null only when empty).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_app_key(
	app: *mut App,
	node: usize,
	text: *const u8,
	len: usize,
) -> i32 {
	// SAFETY: All inputs are borrows for this call.
	let Some(app) = (unsafe { app.as_mut() }) else {
		return -1;
	};

	// SAFETY: The caller supplies `len` readable bytes, or none.
	match unsafe { decode_event(KEY, text, len) } {
		Ok(event) => app.offer_event(node, &event),
		Err(error) => {
			app.fail(error);
			-1
		}
	}
}

/// The kind of a key press among [`lk_app_event`]'s.
const KEY: u32 = 11;

/// Decodes an event the platform reported for [`lk_app_event`] and the guest
/// thread's [`guest::lk_guest_event`].
///
/// # Safety
/// `text` addresses `len` readable bytes, and is null only when `len` is 0.
unsafe fn decode_event(
	kind: u32,
	text: *const u8,
	len: usize,
) -> Result<NativeEvent, &'static str> {
	let value = if len == 0 {
		""
	} else {
		if text.is_null() {
			return Err("null event text with nonzero length");
		}

		// SAFETY: Caller supplies the declared readable bytes.
		std::str::from_utf8(unsafe { std::slice::from_raw_parts(text, len) })
			.map_err(|_| "event text must be UTF-8")?
	};

	Ok(match kind {
		0 => NativeEvent::Press,
		1 => NativeEvent::Change {
			value: value.into(),
		},
		2 => NativeEvent::Submit {
			value: value.into(),
		},
		3 => NativeEvent::Focus,
		4 => NativeEvent::Blur,
		5 => {
			let (offset_x, offset_y) = scroll_offset(value)
				.ok_or("a scroll event's text is a finite {\"x\", \"y\"} offset")?;
			NativeEvent::Scroll { offset_x, offset_y }
		}
		6 => {
			let payload: serde_json::Value = serde_json::from_str(value)
				.map_err(|_| "a toggle event requires a boolean checked field")?;
			NativeEvent::Toggle {
				checked: payload
					.get("checked")
					.and_then(serde_json::Value::as_bool)
					.ok_or("a toggle event requires a boolean checked field")?,
			}
		}
		7 => {
			let payload: serde_json::Value = serde_json::from_str(value)
				.map_err(|_| "a value-change event requires a finite value field")?;
			NativeEvent::ValueChange {
				value: payload
					.get("value")
					.and_then(serde_json::Value::as_f64)
					.filter(|value| value.is_finite())
					.ok_or("a value-change event requires a finite value field")?,
			}
		}
		8 => NativeEvent::PressIn,
		9 => NativeEvent::PressOut,
		10 => NativeEvent::Dismiss,
		11..=16 => return decode_extended_event(kind, value),
		_ => return Err("unknown event kind"),
	})
}

/// Decodes extended platform event kinds (`11..=16`).
fn decode_extended_event(kind: u32, value: &str) -> Result<NativeEvent, &'static str> {
	Ok(match kind {
		KEY => {
			let key: leptoskit_native::KeyPress = serde_json::from_str(value)
				.map_err(|_| "a key event requires a valid KeyPress JSON object")?;
			NativeEvent::Key(key)
		}
		12 => {
			let ev: leptoskit_native::PointerEvent = serde_json::from_str(value)
				.map_err(|_| "a pointer event requires a valid PointerEvent JSON object")?;
			if !(ev.x.is_finite()
				&& ev.y.is_finite()
				&& ev.local_x.is_finite()
				&& ev.local_y.is_finite()
				&& ev.pressure.is_finite())
			{
				return Err("a pointer event requires finite coordinates and pressure");
			}
			NativeEvent::Pointer(ev)
		}
		13 => {
			let payload: serde_json::Value = serde_json::from_str(value)
				.map_err(|_| "a hover event requires a boolean entered field")?;
			NativeEvent::Hover {
				entered: payload
					.get("entered")
					.and_then(serde_json::Value::as_bool)
					.ok_or("a hover event requires a boolean entered field")?,
			}
		}
		14 => {
			let ev: leptoskit_native::WheelEvent = serde_json::from_str(value)
				.map_err(|_| "a wheel event requires a valid WheelEvent JSON object")?;
			if !(ev.delta_x.is_finite() && ev.delta_y.is_finite()) {
				return Err("a wheel event requires finite deltas");
			}

			NativeEvent::Wheel(ev)
		}
		15 => {
			let (x, y) = scroll_offset(value)
				.ok_or("a context-menu event requires a finite {\"x\", \"y\"} point")?;
			NativeEvent::ContextMenu { x, y }
		}
		16 => {
			let rect: leptoskit_native::LayoutRect = serde_json::from_str(value)
				.map_err(|_| "a layout event requires a valid LayoutRect JSON object")?;
			if !(rect.x.is_finite()
				&& rect.y.is_finite()
				&& rect.width.is_finite()
				&& rect.height.is_finite())
			{
				return Err("a layout event requires finite bounds");
			}
			NativeEvent::Layout(rect)
		}
		_ => return Err("unknown event kind"),
	})
}

/// Reads a scroll event's `{"x": …, "y": …}` content offset.
fn scroll_offset(text: &str) -> Option<(f32, f32)> {
	let offset: serde_json::Value = serde_json::from_str(text).ok()?;
	let coordinate = |key: &str| {
		offset
			.get(key)?
			.as_f64()
			.map(|value| value as f32)
			.filter(|value| value.is_finite())
	};

	Some((coordinate("x")?, coordinate("y")?))
}

/// Wakes the guest after completing native work or emitting an event.
///
/// # Safety
/// `app` is exclusively borrowed on its owning thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_app_wake(app: *mut App) -> i32 {
	// SAFETY: The embedding host owns the app.
	let Some(app) = (unsafe { app.as_mut() }) else {
		return -1;
	};

	if app.poll_timers() < 0 {
		return -1;
	}

	let result = app.host_mut().wake_plugins();
	app.record(result)
}

/// Offers the guest real sleeps over the host's timer transport. Call before
/// [`lk_app_start`] from a host that polls [`lk_app_poll_timers`] or supplies a
/// timer wake through service activation. Zero on success, negative on
/// failure. Calling it again keeps the same timer.
///
/// # Safety
/// `app` is exclusively borrowed on its owning thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_app_enable_timers(app: *mut App) -> i32 {
	// SAFETY: The embedding host owns the app.
	let Some(app) = (unsafe { app.as_mut() }) else {
		return -1;
	};

	match app.enable_timers() {
		Ok(()) => 0,
		Err(_) => -1,
	}
}

/// Lets the guest show 3D scenes by installing the `leptoskit.scene3d`
/// plugin. Call before [`lk_app_start`]. Returns 1 when installed, 0 in a
/// build without the bridge's `scene3d` feature, and -1 on failure.
///
/// # Safety
/// `app` is exclusively borrowed on its owning thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_app_enable_scene3d(app: *mut App) -> i32 {
	// SAFETY: The embedding host owns the app.
	let Some(app) = (unsafe { app.as_mut() }) else {
		return -1;
	};
	#[cfg(feature = "scene3d")]
	{
		match app.enable_scene3d() {
			Ok(_) => 1,
			Err(_) => -1,
		}
	}
	#[cfg(not(feature = "scene3d"))]
	{
		let _ = app;

		0
	}
}

/// Completes every timer whose deadline passed and lets the guest run, on the
/// application's owner thread. Call it from the host pump, and from a timer
/// wake when service activation supplied one.
///
/// # Safety
/// `app` is exclusively borrowed on its owning thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_app_poll_timers(app: *mut App) -> i32 {
	// SAFETY: The embedding host owns the app.
	let Some(app) = (unsafe { app.as_mut() }) else {
		return -1;
	};

	app.poll_timers()
}

/// Milliseconds until the next timer pump, rounded up; `-1` when no timer
/// waits or `app` is null. Zero means a reply is ready now. Call after routing
/// requests and cancellations, then schedule one owner-thread pump. Read the
/// deadline again after every guest entry so new waits and cancellations
/// replace the previous timeout.
///
/// # Safety
/// `app` is exclusively borrowed on its owning thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_app_timer_delay_ms(app: *mut App) -> i64 {
	// SAFETY: The embedding host owns the app.
	let Some(app) = (unsafe { app.as_mut() }) else {
		return -1;
	};
	app.host_mut().next_timer_deadline().map_or(-1, |delay| {
		i64::try_from(delay.as_nanos().div_ceil(1_000_000)).unwrap_or(i64::MAX)
	})
}

/// Offers the guest the display frame clock. Call before [`lk_app_start`],
/// and only from a host whose display link calls [`lk_app_frame`] while
/// [`lk_app_frame_requested`] is 1. Zero on success, negative on failure.
///
/// # Safety
/// `app` is exclusively borrowed on its owning thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_app_enable_frames(app: *mut App) -> i32 {
	// SAFETY: The embedding host owns the app.
	let Some(app) = (unsafe { app.as_mut() }) else {
		return -1;
	};

	match app.enable_frames() {
		Ok(()) => 0,
		Err(error) => {
			app.fail(format!("enable the frame clock: {error:?}"));
			-1
		}
	}
}

/// Offers the guest the app's lifecycle, starting from `state`: 0 on screen
/// and receiving input, 1 on screen but not receiving input, 2 not on screen.
/// Call before [`lk_app_start`] or [`lk_guest_spawn`], and only from a host
/// that reports every later change with [`lk_guest_set_lifecycle`] (a host
/// with no interface stays 2). Rust plugins that use the camera run it only
/// while the app is on screen, so a host that reports 2 late, or not at all,
/// leaves it running out of sight. Zero on success, negative on failure.
///
/// # Safety
/// `app` is exclusively borrowed on its owning thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_app_enable_lifecycle(app: *mut App, state: i32) -> i32 {
	// SAFETY: The embedding host owns the app.
	let (Some(app), Some(state)) = (unsafe { app.as_mut() }, decode_app_state(state)) else {
		return -1;
	};

	match app.enable_lifecycle(state) {
		Ok(()) => 0,
		Err(error) => {
			app.fail(format!("enable the app lifecycle: {error:?}"));
			-1
		}
	}
}

fn decode_app_state(state: i32) -> Option<AppState> {
	u8::try_from(state).ok().and_then(AppState::from_code)
}

/// Reports whether the guest waits for a display frame (1) or not (0).
/// Negative is failure. Run the display link only while this is 1.
///
/// # Safety
/// `app` is exclusively borrowed on its owning thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_app_frame_requested(app: *mut App) -> i32 {
	// SAFETY: The embedding host owns the app.
	let Some(app) = (unsafe { app.as_ref() }) else {
		return -1;
	};
	i32::from(app.wants_frame())
}

/// Delivers a display frame from the platform's display link, then wakes the
/// guest so it renders in this callback. Call [`lk_app_render`] (through the
/// usual pump) before the callback returns.
///
/// # Safety
/// `app` is exclusively borrowed on its owning thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_app_frame(app: *mut App, timestamp_ns: u64, period_ns: u64) -> i32 {
	// SAFETY: The embedding host owns the app.
	let Some(app) = (unsafe { app.as_mut() }) else {
		return -1;
	};
	app.deliver_frame(Frame {
		timestamp_ns,
		period_ns,
	})
}

/// Drains render transactions. Release the returned buffer once.
/// Whether [`lk_app_render`] has anything to send: committed changes, a new
/// root, or a render failure to report. 1 yes, 0 no, negative on failure.
///
/// A host pumps after every plugin reply and display frame, and most pumps
/// change nothing on screen; checking first spares encoding, decoding and
/// applying an empty transaction each time, which in the arena's echo was
/// eleven thousand of them.
///
/// # Safety
/// `app` is exclusively borrowed on its owning thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_app_render_pending(app: *mut App) -> i32 {
	// SAFETY: The embedding host owns the app.
	unsafe { app.as_mut() }.map_or(-1, |app| i32::from(app.render_pending()))
}

/// The v1 JSON rendering protocol is separate from binary plugin payloads.
/// Drain after every call: what a drain finds waits in memory until then. A
/// failed app returns `null` and records a diagnostic; it takes no further
/// updates until it is reloaded.
///
/// # Safety
/// `app` is exclusively borrowed on its owning thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_app_render(app: *mut App) -> Buffer {
	// SAFETY: The embedding host owns the app.
	let Some(app) = (unsafe { app.as_mut() }) else {
		return Buffer::new("null".into());
	};

	app.render(|root, mutations| {
		render::serialize(root, mutations).map_err(|error| error.to_string())
	})
	.unwrap_or_else(|| Buffer::new("null".into()))
}

/// The same transaction as [`lk_app_render`], in the binary form the
/// generated iOS and Android apps read (see the `binary` module for the
/// layout). An empty buffer means the render failed: read [`lk_app_error`].
///
/// # Safety
/// `app` is exclusively borrowed on its owning thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_app_render_binary(app: *mut App) -> Buffer {
	// SAFETY: The embedding host owns the app.
	let Some(app) = (unsafe { app.as_mut() }) else {
		return Buffer::new(Vec::new().into());
	};

	app.render(|root, mutations| {
		binary::encode(root, mutations, render::MAX_TRANSACTION_BYTES)
			.map_err(|error| error.to_string())
	})
	.unwrap_or_else(|| Buffer::new(Vec::new().into()))
}

impl App {
	/// Drains the committed mutations into one encoded transaction, or
	/// `None` after recording why it cannot.
	fn render(
		&mut self,
		encode: impl FnOnce(Option<usize>, &[Mutation]) -> Result<Vec<u8>, String>,
	) -> Option<Buffer> {
		self.encode_render(encode)
			.map(|bytes| Buffer::new(bytes.into()))
	}

	/// [`Self::render`]'s transaction, as the encoder wrote it.
	fn encode_render(
		&mut self,
		encode: impl FnOnce(Option<usize>, &[Mutation]) -> Result<Vec<u8>, String>,
	) -> Option<Vec<u8>> {
		if self.render_failed {
			return None;
		}

		if let Some(error) = self.host_mut().render_error() {
			self.fail(error);
			self.render_failed = true;

			return None;
		}

		let root = self.host_mut().surface().root().map(NodeId::index);
		let mutations = self.host_mut().take_mutations();

		// The platform draws a flattened tree: layout-only containers get no
		// view, which saves creating, laying out, and compositing them.
		#[cfg(all(feature = "devtools", not(target_arch = "wasm32")))]
		let mutations = match (self.devtools.as_mut(), self.host.as_mut()) {
			(Some(devtools), Some(host)) => devtools.render(host, mutations, &mut self.flattener),
			_ => self.flattener.translate(mutations),
		};

		#[cfg(not(all(feature = "devtools", not(target_arch = "wasm32"))))]
		let mutations = self.flattener.translate(mutations);

		let bytes = match encode(root, &mutations) {
			Ok(bytes) => bytes,
			Err(error) => {
				self.render_failed = true;
				self.fail(format!("encode the render transaction: {error}"));
				return None;
			}
		};

		if self.rendered_root.is_none() && root.is_some() {
			log::info!(
				target: target::RENDER,
				"first commit: {} bytes changing the native views {} time{}",
				bytes.len(),
				mutations.len(),
				if mutations.len() == 1 { "" } else { "s" }
			);
		}

		self.rendered_root = root;

		for mutation in &mutations {
			match mutation {
				Mutation::Create { id, .. } => {
					self.nodes.insert(id.index(), *id);
				}
				Mutation::Delete { id } => {
					self.nodes.remove(&id.index());
				}
				_ => {}
			}
		}

		Some(bytes)
	}
}

/// Copies the last runtime diagnostic into an owned buffer.
///
/// # Safety
/// `app` is exclusively borrowed on its owning thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_app_error(app: *mut App) -> Buffer {
	// SAFETY: The embedding host owns the app.
	Buffer::new(
		unsafe { app.as_ref() }
			.map_or("invalid app", |app| app.error.as_str())
			.to_owned()
			.into(),
	)
}

/// Services at most 64 Rust calls, fewer when they change much of the screen,
/// then returns a native request (1), idle (0), or a request to yield, draw, and
/// pump on the next UI turn (2). Negative is failure.
///
/// # Safety
/// `app` is exclusively borrowed; `out` is writable. An available request
/// transfers payload ownership to the caller.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lk_app_next_request(app: *mut App, out: *mut NativeRequest) -> i32 {
	// SAFETY: The embedding host lends both outputs exclusively.
	let Some(app) = (unsafe { app.as_mut() }) else {
		return -1;
	};

	if out.is_null() {
		return -1;
	}

	match app.next_platform_request() {
		Err(()) => -1,
		Ok(NextRequest::Idle) => 0,
		Ok(NextRequest::Yield) => 2,
		Ok(NextRequest::Platform(request)) => {
			// SAFETY: `out` points to caller-owned output storage.
			unsafe { out.write(NativeRequest::new(request)) };
			1
		}
	}
}

/// About how many bytes of changes may wait before the platform is asked to draw
/// them, ahead of the calls still to answer: far more than one screen takes.
const MUCH_TO_RENDER: usize = 16 * 1024 * 1024;

/// What [`App::next_platform_request`] found.
enum NextRequest {
	/// A call for a Swift, Kotlin, worker, or async plugin.
	Platform(leptoskit_bridge::Request),
	/// No call is waiting.
	Idle,
	/// It answered its limit of Rust calls, or they changed much of the
	/// screen; ask again on the next turn, after drawing.
	Yield,
}

impl NativeRequest {
	fn new(request: leptoskit_bridge::Request) -> Self {
		Self {
			id: request.id.0,
			plugin: request.plugin.0,
			method: request.method.0,
			payload: Buffer::new(request.payload),
		}
	}
}
