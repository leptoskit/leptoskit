//! The camera runs only while the app is on screen.
//!
//! An app that asked for the camera opened it behind the Settings app, where
//! the person had just allowed it, and kept it there: nothing told the runtime
//! the app was out of sight. These tests hold every way of reaching a camera to
//! one rule, checked by the camera itself: it is never opened while the app is
//! out of sight, and it is closed at the runtime's next look after it leaves.

mod support;

use std::future::Future;
use std::pin::Pin;
use std::pin::pin;
use std::sync::Arc;
use std::sync::Mutex;
use std::task::Context;
use std::task::Poll;
use std::task::Waker;
use std::time::Duration;
use std::time::Instant;

use leptoskit_bridge::Bytes;
use leptoskit_bridge::MethodId;
use leptoskit_bridge::async_host::AsyncPlugin;
use leptoskit_bridge::async_host::CancellationToken;
use leptoskit_bridge::lifecycle::AppLifecycle;
use leptoskit_bridge::lifecycle::AppState;
use leptoskit_xr::host::*;
use leptoskit_xr::image::*;
use leptoskit_xr::protocol::*;
use leptoskit_xr::wire::decode;
use leptoskit_xr::wire::encode;
use leptoskit_xr::*;
use support::walk;

/// A device's camera, as its operating system would see it.
#[derive(Debug, Default)]
struct Device {
	lifecycle: AppLifecycle,
	state: Mutex<DeviceState>,
}

#[allow(
	clippy::struct_excessive_bools,
	reason = "each is a separate fact about the device"
)]
#[derive(Debug, Default)]
struct DeviceState {
	open: bool,
	opened: usize,
	denied: bool,
	/// Another app has it.
	taken: bool,
	/// The platform took it from the source that has it open.
	lost: bool,
}

impl Device {
	fn new(state: AppState) -> Arc<Self> {
		let device = Self::default();
		device.lifecycle.set(state);
		Arc::new(device)
	}

	fn state(&self) -> std::sync::MutexGuard<'_, DeviceState> {
		self.state
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner)
	}

	fn open(&self) -> bool {
		self.state().open
	}

	fn opened(&self) -> usize {
		self.state().opened
	}

	fn connect(&self) -> Result<(), Error> {
		assert!(
			self.lifecycle.state().is_visible(),
			"the camera was opened while the app is out of sight"
		);
		let mut state = self.state();

		if state.denied {
			return Err(Error::PermissionDenied);
		}

		if state.taken {
			return Err(Error::Native);
		}

		assert!(!state.open, "the camera was opened twice");
		state.open = true;
		state.lost = false;
		state.opened += 1;
		Ok(())
	}

	fn close(&self) {
		self.state().open = false;
	}

	/// Another app takes the camera, as Camera2's `onDisconnected` and
	/// `onError` report.
	fn take(&self) {
		let mut state = self.state();
		state.taken = true;
		state.lost = state.open;
	}

	fn release(&self) {
		self.state().taken = false;
	}
}

/// Camera2's place in an orientation session.
struct Lens(Arc<Device>);

impl CameraSource for Lens {
	fn available(&self) -> bool {
		true
	}

	fn start(&mut self) -> Result<(), Error> {
		self.0.connect()
	}

	fn latest(&mut self) -> Option<Arc<CapturedImage>> {
		let plane = |width, height, row_stride, len| {
			ImagePlane {
				width,
				height,
				row_stride,
				data: vec![128; len].into(),
			}
		};
		Some(Arc::new(CapturedImage {
			time: 1.0,
			width: 4,
			height: 4,
			pixels: CameraPixels::YCbCr {
				y: plane(4, 4, 4, 16),
				cbcr: plane(2, 2, 4, 8),
			},
			sensor_quarter_turns: 1,
			intrinsics: Intrinsics {
				focal: [4.0, 4.0],
				principal: [2.0, 2.0],
				size: [4, 4],
			},
		}))
	}

	fn running(&self) -> bool {
		!self.0.state().lost
	}

	fn stop(&mut self) {
		self.0.close();
	}
}

/// A rotation sensor, held still.
#[derive(Default)]
struct Still {
	time: f64,
	running: Arc<Mutex<bool>>,
}

impl OrientationSource for Still {
	fn available(&self) -> bool {
		true
	}

	fn start(&mut self) -> Result<(), Error> {
		*self.running.lock().unwrap() = true;
		Ok(())
	}

	fn latest(&mut self) -> Option<(f64, Quat)> {
		self.time += 1.0 / 60.0;
		Some((self.time, Quat::IDENTITY))
	}

	fn stop(&mut self) {
		*self.running.lock().unwrap() = false;
	}
}

/// A backend with a camera of its own, such as ARCore, ARKit, or a headset's
/// runtime. It keeps the trait's own pause and resume.
struct Tracked {
	device: Arc<Device>,
	mode: Mode,
	/// The features it turns out to have.
	has: Features,
}

impl Backend for Tracked {
	fn capabilities(&self) -> Capabilities {
		Capabilities::NONE.with(self.mode, Features::CAMERA_IMAGE | Features::PLANES)
	}

	fn prepare(&mut self, _: Mode, _: bool) -> Availability {
		Availability::Ready
	}

	fn start(&mut self, config: &SessionConfig, features: Features) -> Result<Started, Error> {
		self.device.connect()?;
		Ok(Started::new(
			config.reference_space,
			features.intersection(self.has),
		))
	}

	fn update(&mut self, time: f64) -> Result<Option<XrFrame>, Error> {
		Ok(Some(XrFrame {
			time,
			..XrFrame::default()
		}))
	}

	fn stop(&mut self) {
		self.device.close();
	}
}

fn orientation(device: &Arc<Device>) -> Arc<XrRuntime> {
	XrRuntime::with_lifecycle(
		Composite::new()
			.with(OrientationBackend::new(Still::default()).with_camera(Lens(Arc::clone(device)))),
		device.lifecycle.clone(),
	)
}

fn tracked(device: &Arc<Device>, mode: Mode) -> Arc<XrRuntime> {
	XrRuntime::with_lifecycle(
		Composite::new().with(Tracked {
			device: Arc::clone(device),
			mode,
			has: Features::CAMERA_IMAGE | Features::PLANES,
		}),
		device.lifecycle.clone(),
	)
}

/// A handheld session that films, with its runtime, for each kind of backend.
fn filming(device: &Arc<Device>) -> [(Arc<XrRuntime>, SessionConfig); 2] {
	[
		(orientation(device), film(Mode::Orientation)),
		(tracked(device, Mode::PhoneAr), film(Mode::PhoneAr)),
	]
}

fn film(mode: Mode) -> SessionConfig {
	SessionConfig::new(mode).prefer(Features::CAMERA_IMAGE)
}

fn has_camera(runtime: &XrRuntime) -> bool {
	runtime
		.session()
		.is_some_and(|info| info.features.contains(Features::CAMERA_IMAGE))
}

#[test]
fn a_session_started_out_of_sight_opens_nothing_until_the_app_is_back() {
	let device = Device::new(AppState::Background);

	for (runtime, config) in filming(&device) {
		device.lifecycle.set(AppState::Background);
		let opened = device.opened();
		let info = runtime.start(config).unwrap();
		assert_eq!(info.features, Features::NONE, "nothing runs yet");

		for tick in 0..5 {
			assert!(runtime.update(f64::from(tick)).unwrap().is_none());
		}

		assert!(!device.open());
		assert_eq!(device.opened(), opened);

		device.lifecycle.set(AppState::Active);
		assert!(runtime.update(6.0).unwrap().is_some());
		assert!(device.open());
		assert!(
			has_camera(&runtime),
			"the session reports what it runs with"
		);
		runtime.stop();
		assert!(!device.open());
	}
}

#[test]
fn a_session_configured_out_of_sight_applies_the_newest_configuration() {
	let device = Device::new(AppState::Active);

	for (runtime, config) in filming(&device) {
		device.lifecycle.set(AppState::Active);
		runtime.start(SessionConfig::new(config.mode)).unwrap();
		device.lifecycle.set(AppState::Background);
		runtime.configure(config).unwrap();
		assert!(!device.open());

		// One that asks for nothing replaces it, and so does asking again.
		runtime.configure(SessionConfig::new(config.mode)).unwrap();
		runtime.configure(config).unwrap();
		assert!(runtime.update(1.0).unwrap().is_none());
		assert!(!device.open());

		device.lifecycle.set(AppState::Inactive);
		assert!(runtime.update(2.0).unwrap().is_some());
		assert!(device.open());
		assert!(has_camera(&runtime));
		runtime.stop();
	}
}

#[test]
fn leaving_the_screen_closes_the_camera_and_coming_back_opens_it() {
	let device = Device::new(AppState::Active);

	for (runtime, config) in filming(&device) {
		runtime.start(config).unwrap();
		assert!(runtime.update(0.0).unwrap().is_some());
		assert!(device.open());

		for round in 1..=3 {
			device.lifecycle.set(AppState::Background);
			assert!(runtime.update(f64::from(round)).unwrap().is_none());
			assert!(!device.open());
			assert!(runtime.session().is_some(), "the session waits");

			device.lifecycle.set(AppState::Active);
			assert!(runtime.update(f64::from(round) + 0.5).unwrap().is_some());
			assert!(device.open());
			assert!(has_camera(&runtime));
		}

		runtime.stop();
		assert!(!device.open());
	}
}

#[test]
fn a_session_stopped_out_of_sight_never_comes_back() {
	let device = Device::new(AppState::Active);

	for (runtime, config) in filming(&device) {
		device.lifecycle.set(AppState::Active);
		runtime.start(config).unwrap();
		device.lifecycle.set(AppState::Background);
		runtime.sync_lifecycle();
		runtime.stop();

		// Nor does one that had not run.
		runtime.start(config).unwrap();
		runtime.stop();
		device.lifecycle.set(AppState::Active);
		assert!(runtime.update(1.0).unwrap().is_none());
		assert!(!device.open());
	}
}

#[test]
fn the_sensors_rest_out_of_sight_too() {
	let device = Device::new(AppState::Active);
	let still = Still::default();
	let running = Arc::clone(&still.running);
	let runtime =
		XrRuntime::with_lifecycle(OrientationBackend::new(still), device.lifecycle.clone());
	runtime
		.start(SessionConfig::new(Mode::Orientation))
		.unwrap();
	assert!(*running.lock().unwrap());
	device.lifecycle.set(AppState::Background);
	runtime.sync_lifecycle();
	assert!(!*running.lock().unwrap());
	device.lifecycle.set(AppState::Active);
	runtime.sync_lifecycle();
	assert!(*running.lock().unwrap());
}

/// A permission dialog pauses the app without taking it off the screen.
#[test]
fn a_permission_dialog_does_not_end_a_session_waiting_on_it() {
	let device = Device::new(AppState::Active);

	for (runtime, config) in filming(&device) {
		device.state().denied = true;
		device.lifecycle.set(AppState::Active);

		// An orientation session runs without the picture it was refused; AR
		// can't run without the camera, so it waits to be started.
		let waiting = config.mode == Mode::Orientation;

		if waiting {
			runtime.start(config).unwrap();
			assert!(!has_camera(&runtime));
		}

		device.lifecycle.set(AppState::Inactive);
		assert_eq!(runtime.update(1.0).unwrap().is_some(), waiting);
		assert_eq!(runtime.session().is_some(), waiting);

		// Allowed, with the dialog still closing.
		device.state().denied = false;

		if waiting {
			runtime.configure(config).unwrap();
		} else {
			runtime.start(config).unwrap();
		}

		assert!(device.open());
		assert!(has_camera(&runtime));
		device.lifecycle.set(AppState::Active);
		assert!(runtime.update(2.0).unwrap().is_some());
		assert!(device.open());
		runtime.stop();
	}
}

/// The defect as it was found: the camera is allowed in Settings, with the
/// app behind it.
#[test]
fn allowing_the_camera_in_settings_opens_it_only_once_the_app_is_back() {
	let device = Device::new(AppState::Active);
	device.state().denied = true;
	let runtime = orientation(&device);
	runtime.start(film(Mode::Orientation)).unwrap();
	assert!(!has_camera(&runtime));

	device.lifecycle.set(AppState::Background);
	assert!(runtime.update(1.0).unwrap().is_none());
	device.state().denied = false;
	runtime.configure(film(Mode::Orientation)).unwrap();
	assert!(runtime.update(2.0).unwrap().is_none());
	assert_eq!(device.opened(), 0);

	device.lifecycle.set(AppState::Active);
	assert!(
		runtime
			.update(3.0)
			.unwrap()
			.is_some_and(|frame| frame.camera_image.is_some())
	);
	assert!(has_camera(&runtime));
}

#[test]
fn a_headset_session_is_left_to_its_runtime() {
	for mode in [Mode::ImmersiveVr, Mode::ImmersiveAr] {
		// The app's panel stops when its immersive activity covers it; the
		// device is another, which this app's lifecycle says nothing about.
		let app = AppLifecycle::default();
		app.set(AppState::Background);
		let device = Device::new(AppState::Active);
		let runtime = XrRuntime::with_lifecycle(
			Tracked {
				device: Arc::clone(&device),
				mode,
				has: Features::CAMERA_IMAGE,
			},
			app.clone(),
		);
		let info = runtime.start(film(mode)).unwrap();
		assert!(info.features.contains(Features::CAMERA_IMAGE));
		assert!(runtime.update(0.0).unwrap().is_some());
		app.set(AppState::Inactive);
		app.set(AppState::Background);
		assert!(runtime.update(1.0).unwrap().is_some());
		assert!(device.open());
	}
}

#[test]
fn a_camera_the_platform_took_is_closed_and_opened_again() {
	let device = Device::new(AppState::Active);
	let runtime = orientation(&device);
	runtime.start(film(Mode::Orientation)).unwrap();
	let picture = |time: f64| {
		runtime
			.update(time)
			.unwrap()
			.unwrap()
			.camera_image
			.is_some()
	};
	assert!(picture(0.0));

	device.take();
	assert!(!picture(0.1), "a lost camera has no picture");
	assert!(!device.open(), "and is closed");
	assert!(has_camera(&runtime), "the session still wants it");

	// It tries again about once a second while something else has it.
	assert!(!picture(1.2));
	device.release();
	assert!(!picture(1.3));
	assert_eq!(device.opened(), 1);
	assert!(picture(2.3));
	assert_eq!(device.opened(), 2);

	// A session that stops wanting it stops trying.
	device.take();
	assert!(!picture(3.0));
	device.release();
	runtime
		.configure(SessionConfig::new(Mode::Orientation))
		.unwrap();
	assert!(!picture(9.0));
	assert_eq!(device.opened(), 2);
}

#[test]
fn a_camera_lost_on_the_way_out_of_sight_is_opened_once_free() {
	let device = Device::new(AppState::Active);
	let runtime = orientation(&device);
	runtime.start(film(Mode::Orientation)).unwrap();

	device.lifecycle.set(AppState::Background);
	runtime.sync_lifecycle();
	// The app in front films, and keeps filming for a moment after.
	device.take();
	assert!(!device.open());
	device.lifecycle.set(AppState::Active);
	assert!(runtime.update(1.0).unwrap().unwrap().camera_image.is_none());
	assert!(has_camera(&runtime), "the session keeps the feature");
	device.release();
	assert!(runtime.update(3.0).unwrap().unwrap().camera_image.is_some());
	assert!(device.open());
}

#[test]
fn a_camera_no_longer_allowed_is_not_tried_again() {
	let device = Device::new(AppState::Active);
	let runtime = orientation(&device);
	runtime.start(film(Mode::Orientation)).unwrap();
	device.take();
	runtime.update(0.0).unwrap();
	device.release();
	device.state().denied = true;
	runtime.update(2.0).unwrap();
	device.state().denied = false;
	runtime.update(9.0).unwrap();
	assert_eq!(device.opened(), 1);

	// Until the session asks again.
	runtime.configure(film(Mode::Orientation)).unwrap();
	assert_eq!(device.opened(), 2);
}

#[test]
fn tracking_that_cannot_resume_yet_is_tried_again_and_not_ended() {
	let device = Device::new(AppState::Active);
	let runtime = tracked(&device, Mode::PhoneAr);
	runtime.start(film(Mode::PhoneAr)).unwrap();
	device.lifecycle.set(AppState::Background);
	runtime.sync_lifecycle();
	device.take();
	device.lifecycle.set(AppState::Active);
	assert!(runtime.update(1.0).unwrap().is_none());
	assert!(runtime.session().is_some());
	device.release();

	let deadline = Instant::now() + Duration::from_secs(5);

	while runtime.update(2.0).unwrap().is_none() {
		assert!(Instant::now() < deadline, "the session never resumed");
		std::thread::sleep(Duration::from_millis(20));
	}

	assert!(device.open());
}

#[test]
fn tracking_that_lost_its_permission_ends() {
	let device = Device::new(AppState::Active);
	let runtime = tracked(&device, Mode::PhoneAr);
	runtime.start(film(Mode::PhoneAr)).unwrap();
	device.lifecycle.set(AppState::Background);
	runtime.sync_lifecycle();
	device.state().denied = true;
	let mut settled = runtime.settled();
	device.lifecycle.set(AppState::Active);
	assert!(runtime.update(1.0).unwrap().is_none());
	assert!(runtime.session().is_none());
	assert_eq!(
		poll(Pin::new(&mut settled)),
		Poll::Ready(Err(Error::PermissionDenied))
	);
}

/// The camera closes without anything drawing the session: a renderer that
/// drives it stops as the app leaves the screen.
#[test]
fn the_driver_closes_the_camera_a_renderer_left_open() {
	let device = Device::new(AppState::Active);
	let runtime = orientation(&device);
	let driver = runtime.drive().unwrap();
	runtime.set_external_driver(true);
	runtime.start(film(Mode::Orientation)).unwrap();
	assert!(device.open());
	device.lifecycle.set(AppState::Background);
	let deadline = Instant::now() + Duration::from_secs(5);

	while device.open() {
		assert!(Instant::now() < deadline, "the camera stayed open");
		std::thread::sleep(Duration::from_millis(5));
	}

	drop(driver);
}

#[test]
fn the_renderer_hears_of_every_suspension() {
	let device = Device::new(AppState::Active);
	let runtime = orientation(&device);
	let changes = Arc::new(Mutex::new(0));
	let counted = Arc::clone(&changes);
	runtime.set_listener(Some(Arc::new(move || *counted.lock().unwrap() += 1)));
	runtime.start(film(Mode::Orientation)).unwrap();
	device.lifecycle.set(AppState::Background);
	runtime.update(0.0).unwrap();
	runtime.update(0.1).unwrap();
	device.lifecycle.set(AppState::Active);
	runtime.update(0.2).unwrap();
	runtime.update(0.3).unwrap();
	assert_eq!(*changes.lock().unwrap(), 3, "started, suspended, resumed");
}

fn poll<F: Future + ?Sized>(future: Pin<&mut F>) -> Poll<F::Output> {
	future.poll(&mut Context::from_waker(Waker::noop()))
}

async fn call(
	plugin: &XrPlugin,
	method: MethodId,
	payload: Vec<u8>,
	cancellation: CancellationToken,
) -> Result<Vec<u8>, Error> {
	plugin
		.invoke(method, Bytes::from(payload), cancellation)
		.await
		.map(|reply| reply.bytes().to_vec())
}

#[test]
fn a_guest_s_start_waits_out_of_sight_and_reports_what_it_got() {
	let device = Device::new(AppState::Background);
	// The device turns out to have no planes.
	let runtime = XrRuntime::with_lifecycle(
		Tracked {
			device: Arc::clone(&device),
			mode: Mode::PhoneAr,
			has: Features::CAMERA_IMAGE,
		},
		device.lifecycle.clone(),
	);
	let plugin = XrPlugin::new(Arc::clone(&runtime), 60);
	let config = film(Mode::PhoneAr).prefer(Features::PLANES);
	let mut start = pin!(call(
		&plugin,
		START,
		encode(&config),
		CancellationToken::new()
	));
	assert!(poll(start.as_mut()).is_pending());
	runtime.update(0.0).unwrap();
	assert!(poll(start.as_mut()).is_pending());

	device.lifecycle.set(AppState::Active);
	runtime.update(1.0).unwrap();
	let Poll::Ready(Ok(reply)) = poll(start.as_mut()) else {
		panic!("the start did not settle");
	};
	assert_eq!(
		decode::<SessionInfo>(&reply).unwrap().features,
		Features::CAMERA_IMAGE
	);

	// So does a configure, and a frame request waits without ending.
	let mut frame = pin!(call(
		&plugin,
		NEXT_FRAME,
		encode(&NextFrame {
			after: 1,
			..NextFrame::default()
		}),
		CancellationToken::new()
	));
	assert!(poll(frame.as_mut()).is_pending());
	device.lifecycle.set(AppState::Background);
	runtime.update(2.0).unwrap();
	let mut configure = pin!(call(
		&plugin,
		CONFIGURE,
		encode(&SessionConfig::new(Mode::PhoneAr)),
		CancellationToken::new()
	));
	assert!(poll(configure.as_mut()).is_pending());
	assert!(poll(frame.as_mut()).is_pending());
	device.lifecycle.set(AppState::Active);
	runtime.update(3.0).unwrap();
	let Poll::Ready(Ok(reply)) = poll(configure.as_mut()) else {
		panic!("the configure did not settle");
	};
	assert_eq!(
		decode::<SessionInfo>(&reply).unwrap().features,
		Features::NONE
	);
	assert!(poll(frame.as_mut()).is_ready());
}

#[test]
fn a_guest_s_start_out_of_sight_reports_why_it_could_not_run() {
	let device = Device::new(AppState::Background);
	device.state().denied = true;
	let runtime = tracked(&device, Mode::PhoneAr);
	let plugin = XrPlugin::new(Arc::clone(&runtime), 60);
	let mut start = pin!(call(
		&plugin,
		START,
		encode(&film(Mode::PhoneAr)),
		CancellationToken::new()
	));
	assert!(poll(start.as_mut()).is_pending());
	device.lifecycle.set(AppState::Active);
	runtime.update(0.0).unwrap();
	assert_eq!(
		poll(start.as_mut()),
		Poll::Ready(Err(Error::PermissionDenied))
	);
	assert!(runtime.session().is_none());
}

#[test]
fn a_start_the_guest_gave_up_on_never_opens_the_camera() {
	let device = Device::new(AppState::Background);
	let runtime = orientation(&device);
	let plugin = XrPlugin::new(Arc::clone(&runtime), 60);
	let cancellation = CancellationToken::new();
	let mut start = pin!(call(
		&plugin,
		START,
		encode(&film(Mode::Orientation)),
		cancellation.clone()
	));
	assert!(poll(start.as_mut()).is_pending());
	cancellation.cancel();
	assert_eq!(poll(start.as_mut()), Poll::Ready(Err(Error::Cancelled)));
	assert!(runtime.session().is_none());

	// Nor does one whose call the host drops.
	let mut dropped = Box::pin(call(
		&plugin,
		START,
		encode(&film(Mode::Orientation)),
		CancellationToken::new(),
	));
	assert!(poll(dropped.as_mut()).is_pending());
	drop(dropped);
	device.lifecycle.set(AppState::Active);
	runtime.update(0.0).unwrap();
	assert!(runtime.session().is_none());
	assert_eq!(device.opened(), 0);
}

#[test]
fn a_stop_settles_a_start_that_waits() {
	let device = Device::new(AppState::Background);
	let runtime = orientation(&device);
	let plugin = XrPlugin::new(Arc::clone(&runtime), 60);
	let mut start = pin!(call(
		&plugin,
		START,
		encode(&film(Mode::Orientation)),
		CancellationToken::new()
	));
	assert!(poll(start.as_mut()).is_pending());
	pollster::block_on(call(&plugin, STOP, encode(&()), CancellationToken::new())).unwrap();
	assert_eq!(poll(start.as_mut()), Poll::Ready(Err(Error::Cancelled)));
}

/// The plugin the generated host registers follows the lifecycle of the app
/// it was made for.
#[test]
fn the_plugin_a_host_makes_follows_its_app() {
	let directory = std::env::temp_dir().join(format!("leptoskit-xr-life-{}", std::process::id()));
	std::fs::create_dir_all(&directory).unwrap();
	std::fs::write(directory.join("walk.lkxr"), walk(10).to_bytes()).unwrap();
	let context = leptoskit_bridge::AppContext::new(directory.clone(), directory.clone());
	let plugin = from_context(&context, r#"{"replay": "walk.lkxr"}"#).unwrap();
	context.lifecycle.set(AppState::Background);
	let mut start = pin!(call(
		&plugin,
		START,
		encode(&SessionConfig::new(Mode::PhoneAr).prefer(Features::PLANES)),
		CancellationToken::new()
	));
	assert!(poll(start.as_mut()).is_pending());
	context.lifecycle.set(AppState::Active);
	plugin.runtime().sync_lifecycle();
	let Poll::Ready(Ok(reply)) = poll(start.as_mut()) else {
		panic!("the start did not settle");
	};
	assert_eq!(
		decode::<SessionInfo>(&reply).unwrap().features,
		Features::PLANES
	);
	let _ = std::fs::remove_dir_all(directory);
}

/// Camera2 builds only for Android, so its half of the seam above is held here:
/// the platform taking the camera must reach `running`.
#[test]
fn camera2_listens_for_the_platform_taking_the_camera() {
	let source = include_str!("../src/host/camera2.rs");
	let callbacks = source
		.split("callbacks: Box::new(DeviceCallbacks {")
		.nth(1)
		.and_then(|rest| rest.split("})").next())
		.expect("the device's callbacks");
	assert!(!callbacks.contains("null") && !callbacks.contains("ignore"));
	assert!(callbacks.contains("disconnected,"));
	assert!(callbacks.contains("error: failed,"));
	let running = source
		.split("fn running(&self) -> bool {")
		.nth(1)
		.expect("Camera2Source says whether it still has the camera");
	assert!(running.split("\n\t}").next().unwrap().contains("lost.load"));
}

/// A small deterministic generator (`SplitMix64`).
struct Dice(u64);

impl Dice {
	fn roll(&mut self, sides: u64) -> u64 {
		self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
		let mut z = self.0;
		z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
		z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
		(z ^ (z >> 31)) % sides
	}
}

/// Whatever a guest, the platform, and other apps do, in whatever order: the
/// device refuses to be opened out of sight ([`Device::connect`] panics), and
/// is closed once the runtime has looked.
#[test]
fn no_sequence_of_calls_has_the_camera_out_of_sight() {
	const STATES: [AppState; 3] = [AppState::Active, AppState::Inactive, AppState::Background];
	let mut filmed = 0;

	for seed in 0..400 {
		let mut dice = Dice(seed);
		let device = Device::new(STATES[dice.roll(3) as usize]);
		let (runtime, config) = filming(&device)
			.into_iter()
			.nth(dice.roll(2) as usize)
			.unwrap();
		let plugin = XrPlugin::new(Arc::clone(&runtime), 60);
		let mut time = 0.0;

		for _ in 0..80 {
			let config = if dice.roll(4) == 0 {
				SessionConfig::new(config.mode)
			} else {
				config
			};

			match dice.roll(10) {
				0 | 1 => {
					device.lifecycle.set(STATES[dice.roll(3) as usize]);
				}
				2 => drop(runtime.start(config)),
				3 => drop(runtime.configure(config)),
				4 => runtime.stop(),
				5 => device.state().denied = dice.roll(3) == 0,
				6 => device.take(),
				7 => device.release(),
				8 => {
					// A guest's call, given up on at once when it has to wait.
					let method = [START, CONFIGURE][dice.roll(2) as usize];
					let cancellation = CancellationToken::new();
					let mut pending =
						pin!(call(&plugin, method, encode(&config), cancellation.clone()));

					if poll(pending.as_mut()).is_pending() {
						cancellation.cancel();
						assert!(poll(pending.as_mut()).is_ready());
					}
				}
				_ => {
					time += dice.roll(30) as f64 / 10.0;
					drop(runtime.update(time));
				}
			}

			runtime.sync_lifecycle();
			assert!(
				!device.open() || device.lifecycle.state().is_visible(),
				"seed {seed}: the camera is open out of sight"
			);
			assert!(
				!device.open() || runtime.session().is_some(),
				"seed {seed}: the camera is open with no session"
			);
			filmed += usize::from(device.open());
		}
	}

	assert!(filmed > 1000, "the sequences film: {filmed}");
}
