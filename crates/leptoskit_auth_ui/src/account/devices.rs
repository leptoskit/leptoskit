//! "Active devices": every device signed in to the account, with its
//! browser, where it was last used from, and when, so the person can sign
//! out any they don't recognise.

use leptoskit_auth::Device;
use leptoskit_auth::ErrorResponse;
use leptoskit_auth::Place;
use leptoskit_auth::Session;
use leptoskit_auth::client::devices;
use leptoskit_auth::client::revoke_device;
use leptoskit_auth::client::revoke_other_devices;
use leptoskit_db::Id;
use leptoskit_native::Element;
use leptoskit_native::components::Button;
use leptoskit_query::MutateCallbacks;
use leptoskit_query::MutationHandle;
use leptoskit_query::QueryHandle;
use leptoskit_query::QueryObserverOptions;
use leptoskit_query::use_mutation;
use leptoskit_query::use_query_with;
use leptoskit_reactive::Get;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::Set;

use crate::Element as Part;
use crate::Messages;
use crate::parts::problem;
use crate::parts::row;
use crate::parts::section;
use crate::parts::unloaded;
use crate::proof::Proof;
use crate::use_appearance;
use crate::use_messages;

/// The devices section's state.
#[derive(Clone, Copy)]
pub(crate) struct DevicesState {
	proof: Proof,
	list: QueryHandle<Vec<Device>, ErrorResponse>,
	revoke: MutationHandle<Id<Session>, bool, ErrorResponse>,
	others: MutationHandle<(), (), ErrorResponse>,
	problem: RwSignal<Option<ErrorResponse>>,
}

impl DevicesState {
	pub(crate) fn new(proof: Proof, enabled: impl Fn() -> bool + Send + Sync + 'static) -> Self {
		Self {
			proof,
			list: use_query_with(
				devices(),
				|| (),
				QueryObserverOptions::default().with_enabled(enabled),
			),
			revoke: use_mutation(revoke_device()),
			others: use_mutation(revoke_other_devices()),
			problem: RwSignal::new(None),
		}
	}

	pub(crate) fn view(&self) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let mut body = Vec::new();

		if let Some(devices) = self.list.data() {
			let busy = self.revoke.is_pending() || self.others.is_pending();
			body.extend(devices.iter().map(|device| self.row(device, busy)));
			body.extend(problem(self.problem.get()));

			if devices.iter().any(|device| !device.current) {
				let this = *self;
				body.push(
					Button(messages.sign_out_others())
						.enabled(!busy)
						.aria_busy(self.others.is_pending())
						.on_press(move || this.sign_out_others())
						.class(appearance.class(Part::SecondaryButton)),
				);
			}
		} else {
			let list = self.list;
			body.push(unloaded(self.list.error(), move || drop(list.refetch())));
		}

		section(
			messages.devices_title(),
			messages.devices_description(),
			body,
		)
	}

	/// One device: what it is, where it was last used from, when it signed
	/// in and was last used, and a button to sign it out, unless it's this
	/// one.
	fn row(&self, device: &Device, busy: bool) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let name = device_name(messages.as_ref(), device);
		let details = whereabouts(device.place.as_ref(), device.ip_address.as_deref())
			.into_iter()
			.chain([messages.device_times(
				&messages.date(device.session.created_at),
				&messages.date(device.session.last_seen_at),
			)]);

		if device.current {
			return row(name, [messages.this_device()], details, []);
		}

		let this = *self;
		let id = device.session.id;
		let sign_out = Button(messages.sign_out_device())
			.aria_label(messages.sign_out_device_label(&name))
			.enabled(!busy)
			.on_press(move || this.sign_out(id))
			.class(appearance.class(Part::LinkButton));

		row(name, [], details, [sign_out])
	}

	fn sign_out(&self, id: Id<Session>) {
		let this = *self;
		self.problem.set(None);
		self.revoke.mutate_with(
			id,
			MutateCallbacks::new()
				.on_error(move |args| this.failed(args.error, move || this.sign_out(id))),
		);
	}

	fn sign_out_others(&self) {
		let this = *self;
		self.problem.set(None);
		self.others.mutate_with(
			(),
			MutateCallbacks::new()
				.on_error(move |args| this.failed(args.error, move || this.sign_out_others())),
		);
	}

	fn failed(&self, error: ErrorResponse, retry: impl Fn() + Send + Sync + 'static) {
		if !self.proof.refused(&error, retry) {
			self.problem.set(Some(error));
		}
	}
}

/// What a device is called, such as "Chrome 131 on macOS", or the name a
/// native app gave it, such as "Ada's iPhone".
pub(crate) fn device_name(messages: &dyn Messages, device: &Device) -> String {
	browser_name(
		messages,
		device.browser.as_deref(),
		device.browser_version.as_deref(),
		device.os.as_deref(),
	)
	.unwrap_or_else(|| match device.session.device.trim() {
		"" => messages.unknown_device(device.kind),
		name => name.to_owned(),
	})
}

/// A browser on a system, such as "Chrome 131 on macOS", with only the
/// version's major number.
pub(crate) fn browser_name(
	messages: &dyn Messages,
	browser: Option<&str>,
	version: Option<&str>,
	os: Option<&str>,
) -> Option<String> {
	let major = version
		.and_then(|version| version.split('.').next())
		.filter(|major| !major.is_empty());

	Some(messages.device_name(browser?, major, os?))
}

/// Where something came from, such as "Lagos, NG · 203.0.113.9", when the
/// server knows.
pub(crate) fn whereabouts(place: Option<&Place>, ip_address: Option<&str>) -> Option<String> {
	let place = place
		.map(|place| {
			[place.city.as_deref(), place.country.as_deref()]
				.into_iter()
				.flatten()
				.collect::<Vec<_>>()
				.join(", ")
		})
		.filter(|place| !place.is_empty());
	let parts: Vec<String> = place
		.into_iter()
		.chain(ip_address.map(str::to_owned))
		.collect();

	(!parts.is_empty()).then(|| parts.join(" · "))
}
