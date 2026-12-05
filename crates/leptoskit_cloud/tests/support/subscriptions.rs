//! Subscriptions, checkout, the customer portal and the provider's
//! events, written once and run on SQLite (`deployments.rs`) and Postgres
//! (`postgres.rs`). [`Till`] stands in for the payment provider: nothing
//! here reaches Stripe, and every price and ID is made up.

use std::collections::BTreeMap;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::Mutex;

use leptoskit_cloud::billing::SubscriptionStatus;
use leptoskit_cloud::server::Call;
use leptoskit_cloud::server::Checkout;
use leptoskit_cloud::server::ControlConfig;
use leptoskit_cloud::server::MeterEvent;
use leptoskit_cloud::server::NewCustomer;
use leptoskit_cloud::server::PaymentError;
use leptoskit_cloud::server::Payments;
use leptoskit_cloud::server::PaymentsConfig;
use leptoskit_cloud::server::STRIPE_WEBHOOK_PATH;
use leptoskit_cloud::server::Subscription;
use leptoskit_cloud::server::signature_header;
use leptoskit_cloud::tables::AuditEvent;
use leptoskit_cloud::tables::BillingAccount;
use leptoskit_cloud::tables::PaymentEvent;
use serde_json::Value;
use serde_json::json;
use uuid::Uuid;

use super::App;
use super::As;
use super::shipping::Shop;

/// The secret the tests' provider signs its events with.
pub const WEBHOOK_SECRET: &str = "whsec_made_up_for_the_tests";
/// The provider's price for the tests' `pro` plan.
pub const PRO_PRICE: &str = "price_pro";
/// The provider's price for the tests' `team` plan, which only
/// [`taking_payment_for_two_plans`] sells.
pub const TEAM_PRICE: &str = "price_team";

/// One metered usage event recorded by [`Till`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordedMeterEvent {
	pub event_name: String,
	pub customer: String,
	pub value: u64,
	pub identifier: String,
}

#[derive(Debug, Default)]
struct Drawer {
	customers: Vec<(Uuid, String)>,
	subscriptions: HashMap<String, Subscription>,
	charges: HashMap<String, String>,
	checkouts: Vec<(String, String)>,
	portals: Vec<String>,
	meter_events: Vec<RecordedMeterEvent>,
	stale: Option<Subscription>,
	down: bool,
}

/// A payment provider as a test arranges it.
#[derive(Clone, Debug, Default)]
pub struct Till {
	drawer: Arc<Mutex<Drawer>>,
}

impl Till {
	fn open(&self) -> std::sync::MutexGuard<'_, Drawer> {
		self.drawer.lock().expect("the till")
	}

	/// Whether calls fail from now on.
	pub fn down(&self, down: bool) {
		self.open().down = down;
	}

	/// Every customer made so far.
	pub fn customers(&self) -> Vec<String> {
		self.open()
			.customers
			.iter()
			.map(|(_, id)| id.clone())
			.collect()
	}

	/// Every checkout page handed out: its customer and price.
	pub fn checkouts(&self) -> Vec<(String, String)> {
		self.open().checkouts.clone()
	}

	/// Every customer a portal page was handed out for.
	pub fn portals(&self) -> Vec<String> {
		self.open().portals.clone()
	}

	/// Every metered usage event posted so far.
	pub fn meter_events(&self) -> Vec<RecordedMeterEvent> {
		self.open().meter_events.clone()
	}

	/// What the provider says the subscription `id` is from now on.
	pub fn subscribe(&self, id: &str, customer: &str, status: SubscriptionStatus, price: &str) {
		let period_end = chrono::DateTime::from_timestamp(1_800_000_000, 0).expect("a time");
		self.subscribe_until(id, customer, status, price, period_end);
	}

	/// [`Self::subscribe`], paid up to `period_end`.
	pub fn subscribe_until(
		&self,
		id: &str,
		customer: &str,
		status: SubscriptionStatus,
		price: &str,
		period_end: leptoskit_db::Timestamp,
	) {
		self.open().subscriptions.insert(
			id.to_owned(),
			Subscription {
				id: id.to_owned(),
				customer: customer.to_owned(),
				status,
				price: Some(price.to_owned()),
				period_end: Some(period_end),
				cancel_at_period_end: false,
			},
		);
	}

	/// Has the next question about a subscription answered with what
	/// `id` is now, however it changes meanwhile: an answer that was
	/// already on its way when the subscription changed.
	pub fn answer_late_once(&self, id: &str) {
		let mut drawer = self.open();
		drawer.stale = drawer.subscriptions.get(id).cloned();
	}

	/// A charge made to `customer`.
	pub fn charge(&self, id: &str, customer: &str) {
		self.open()
			.charges
			.insert(id.to_owned(), customer.to_owned());
	}

	fn up(&self) -> Result<(), PaymentError> {
		if self.open().down {
			Err(PaymentError::Unavailable)
		} else {
			Ok(())
		}
	}
}

impl Payments for Till {
	fn customer(&self, new: NewCustomer) -> Call<'_, String> {
		Box::pin(async move {
			self.up()?;
			let mut drawer = self.open();

			if let Some((_, id)) = drawer
				.customers
				.iter()
				.find(|(organization, _)| *organization == new.organization)
			{
				return Ok(id.clone());
			}

			let id = format!("cus_{}", drawer.customers.len() + 1);
			drawer.customers.push((new.organization, id.clone()));
			Ok(id)
		})
	}

	fn checkout<'a>(&'a self, checkout: Checkout<'a>) -> Call<'a, String> {
		Box::pin(async move {
			self.up()?;
			let mut drawer = self.open();
			drawer
				.checkouts
				.push((checkout.customer.to_owned(), checkout.price.to_owned()));
			assert!(checkout.success_url.contains("checkout=done"));
			Ok(format!(
				"https://pay.example.test/checkout/{}",
				drawer.checkouts.len()
			))
		})
	}

	fn portal<'a>(&'a self, customer: &'a str, _return_url: &'a str) -> Call<'a, String> {
		Box::pin(async move {
			self.up()?;
			self.open().portals.push(customer.to_owned());
			Ok(format!("https://pay.example.test/portal/{customer}"))
		})
	}

	fn subscription<'a>(&'a self, id: &'a str) -> Call<'a, Subscription> {
		Box::pin(async move {
			self.up()?;
			let mut drawer = self.open();

			if let Some(stale) = drawer.stale.take_if(|stale| stale.id == id) {
				return Ok(stale);
			}

			drawer
				.subscriptions
				.get(id)
				.cloned()
				.ok_or(PaymentError::NotFound)
		})
	}

	fn charge_customer<'a>(&'a self, id: &'a str) -> Call<'a, Option<String>> {
		Box::pin(async move {
			self.up()?;
			Ok(self.open().charges.get(id).cloned())
		})
	}

	fn report_meter_event<'a>(&'a self, event: MeterEvent<'a>) -> Call<'a, ()> {
		Box::pin(async move {
			self.up()?;
			self.open().meter_events.push(RecordedMeterEvent {
				event_name: event.event_name.to_owned(),
				customer: event.customer.to_owned(),
				value: event.value,
				identifier: event.identifier.to_owned(),
			});
			Ok(())
		})
	}
}

/// A control plane's configuration that takes payment through `till`, with
/// the tests' catalogue: `hobby` is free and `pro` is sold.
pub fn taking_payment(till: &Till) -> impl FnOnce(&mut ControlConfig) + use<> {
	let till = till.clone();
	move |config| {
		config.catalogue = Some(super::billing::catalogue());
		config.payments = Some(PaymentsConfig {
			provider: Arc::new(till),
			webhook_secret: WEBHOOK_SECRET.to_owned(),
			livemode: false,
			prices: BTreeMap::from([("pro".to_owned(), PRO_PRICE.to_owned())]),
			meter_events: BTreeMap::new(),
			automatic_tax: false,
		});
	}
}

/// [`taking_payment`] for a cloud that sells `team` too, from
/// `billing::catalogue_with_team`: a second paid plan, with a spend cap ten
/// times `pro`'s.
pub fn taking_payment_for_two_plans(till: &Till) -> impl FnOnce(&mut ControlConfig) + use<> {
	let taking = taking_payment(till);
	move |config| {
		taking(config);
		config.catalogue = Some(super::billing::catalogue_with_team());
		let payments = config.payments.as_mut().expect("payment is taken");
		payments
			.prices
			.insert("team".to_owned(), TEAM_PRICE.to_owned());
	}
}

/// Posts `body` to the provider's route, signed with `secret` now.
async fn post(app: &App, secret: &str, body: &Value) -> u16 {
	let body = body.to_string().into_bytes();
	let header = signature_header(secret, leptoskit_db::now().timestamp(), &body);
	app.client
		.post(format!("{}{STRIPE_WEBHOOK_PATH}", app.origin))
		.header("stripe-signature", header)
		.body(body)
		.send()
		.await
		.expect("the server answers")
		.status()
		.as_u16()
}

/// Sends the event `id` of `kind` about `object`, signed as the provider
/// signs.
pub async fn send(app: &App, id: &str, kind: &str, object: Value) -> u16 {
	post(
		app,
		WEBHOOK_SECRET,
		&json!({ "id": id, "type": kind, "data": { "object": object } }),
	)
	.await
}

async fn audited(app: &App, action: &str) -> usize {
	AuditEvent::query()
		.filter(|event| event.action.eq(action))
		.count(&app.system())
		.await
		.expect("audit")
		.try_into()
		.expect("a count")
}

async fn events(app: &App) -> usize {
	PaymentEvent::query()
		.count(&app.system())
		.await
		.expect("events")
		.try_into()
		.expect("a count")
}

/// An organisation's plan follows what the provider says its subscription
/// is, and nothing else: not a checkout that was only started, not what an
/// event's body claims, and not an event nobody signed.
#[expect(
	clippy::cognitive_complexity,
	clippy::too_many_lines,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn a_plan_follows_the_providers_subscription(app: &App, till: &Till) {
	let ana = app.sign_in("ana@example.com").await;
	let org = app.personal(As::Session(&ana)).await;
	let subscription = || {
		let caller = As::Session(&ana);
		let org = org.clone();
		async move {
			app.call("subscription", json!({ "organization": org }), caller)
				.await
				.expect(200)
				.json()
		}
	};
	let checkout = |plan: &str, caller| {
		app.call(
			"checkout",
			json!({ "organization": org, "plan": plan }),
			caller,
		)
	};
	let portal = |caller| app.call("portal", json!({ "organization": org }), caller);

	let fresh = subscription().await;
	assert_eq!(
		fresh,
		json!({
			"plan": "hobby",
			"payments": true,
			"sold": ["pro"],
			"status": null,
			"period_end": null,
			"cancel_at_period_end": false,
		})
	);
	// Nothing to manage yet, and only what is sold can be bought.
	portal(As::Session(&ana)).await.refused(409, "no_customer");
	checkout("hobby", As::Session(&ana))
		.await
		.refused(409, "plan_not_sold");
	checkout("enterprise", As::Session(&ana))
		.await
		.refused(404, "plan_not_found");
	// Only a person who may manage the bill starts one.
	let dev = app
		.join(As::Session(&ana), &org, "dev@example.com", "developer")
		.await;
	checkout("pro", As::Session(&dev))
		.await
		.refused(403, "insufficient_role");
	portal(As::Session(&dev))
		.await
		.refused(403, "insufficient_role");
	let (token, _) = app.token(As::Session(&ana), &org, &["billing"], None).await;
	checkout("pro", As::Bearer(&token))
		.await
		.refused(403, "person_required");
	portal(As::Bearer(&token))
		.await
		.refused(403, "person_required");
	assert_eq!(till.customers(), Vec::<String>::new());

	// The provider being away is said, and nothing is kept.
	till.down(true);
	checkout("pro", As::Session(&ana))
		.await
		.refused(409, "payments_unavailable");
	till.down(false);

	// A checkout is a page at the provider. Starting one changes no plan.
	let started = checkout("pro", As::Session(&ana)).await;
	let url = started.expect(200).json()["url"]
		.as_str()
		.expect("a url")
		.to_owned();
	assert!(
		url.starts_with("https://pay.example.test/checkout/"),
		"{url}"
	);
	assert_eq!(till.customers(), ["cus_1"]);
	assert_eq!(
		till.checkouts(),
		[("cus_1".to_owned(), PRO_PRICE.to_owned())]
	);
	assert_eq!(subscription().await["plan"], "hobby");
	// Another checkout is the same customer's.
	checkout("pro", As::Session(&ana)).await.expect(200);
	assert_eq!(till.customers(), ["cus_1"]);
	assert_eq!(audited(app, "billing.checkout").await, 2);

	// An event nobody signed, or signed with another secret, is refused
	// before anything is asked or written.
	till.subscribe("sub_1", "cus_1", SubscriptionStatus::Active, PRO_PRICE);
	let created = json!({
		"id": "evt_1",
		"type": "customer.subscription.created",
		"data": { "object": { "id": "sub_1" } },
	});
	assert_eq!(post(app, "whsec_someone_elses", &created).await, 400);
	let unsigned = app
		.client
		.post(format!("{}{STRIPE_WEBHOOK_PATH}", app.origin))
		.body(created.to_string())
		.send()
		.await
		.expect("the server answers");
	assert_eq!(unsigned.status().as_u16(), 400);
	// So is one about live money, here where the key is a test one.
	let mut real_money = created.clone();
	real_money["livemode"] = json!(true);
	assert_eq!(post(app, WEBHOOK_SECRET, &real_money).await, 400);
	assert_eq!(subscription().await["plan"], "hobby");
	assert_eq!(events(app).await, 0);

	// Signed, it makes the organisation follow the subscription.
	assert_eq!(post(app, WEBHOOK_SECRET, &created).await, 200);
	let active = subscription().await;
	assert_eq!(active["plan"], "pro");
	assert_eq!(active["status"], "active");
	assert_eq!(active["period_end"], "2027-01-15T08:00:00Z");
	assert_eq!(audited(app, "billing.plan_changed").await, 1);
	// Sent again, it is dealt with once.
	assert_eq!(post(app, WEBHOOK_SECRET, &created).await, 200);
	assert_eq!(events(app).await, 1);
	assert_eq!(audited(app, "billing.plan_changed").await, 1);

	// While it runs there is nothing to check out; the portal changes it.
	checkout("pro", As::Session(&ana))
		.await
		.refused(409, "already_subscribed");
	let page = portal(As::Session(&ana)).await;
	assert_eq!(
		page.expect(200).json()["url"],
		"https://pay.example.test/portal/cus_1"
	);
	assert_eq!(till.portals(), ["cus_1"]);

	// What an event's body claims decides nothing: the provider is asked.
	let lie = json!({ "id": "sub_1", "status": "canceled", "customer": "cus_1" });
	assert_eq!(
		send(app, "evt_2", "customer.subscription.deleted", lie).await,
		200
	);
	assert_eq!(subscription().await["plan"], "pro");

	// A payment that failed and is being tried again keeps the plan.
	till.subscribe("sub_1", "cus_1", SubscriptionStatus::PastDue, PRO_PRICE);
	let invoice = json!({
		"id": "in_1",
		"parent": { "subscription_details": { "subscription": "sub_1" } },
	});
	assert_eq!(
		send(app, "evt_3", "invoice.payment_failed", invoice).await,
		200
	);
	let late = subscription().await;
	assert_eq!(
		(&late["plan"], &late["status"]),
		(&json!("pro"), &json!("past_due"))
	);

	// An older subscription of the same customer ending says nothing
	// about the one the organisation follows.
	till.subscribe("sub_0", "cus_1", SubscriptionStatus::Canceled, PRO_PRICE);
	assert_eq!(
		send(
			app,
			"evt_4",
			"customer.subscription.deleted",
			json!({ "id": "sub_0" })
		)
		.await,
		200
	);
	assert_eq!(subscription().await["plan"], "pro");

	// With the provider away the event is asked for again, and isn't
	// counted as dealt with.
	till.subscribe("sub_1", "cus_1", SubscriptionStatus::Canceled, PRO_PRICE);
	till.down(true);
	let ended = json!({ "id": "sub_1" });
	assert_eq!(
		send(app, "evt_5", "customer.subscription.deleted", ended.clone()).await,
		503
	);
	assert_eq!(subscription().await["plan"], "pro");
	assert_eq!(events(app).await, 4);
	till.down(false);
	// The subscription over, the organisation is back where everyone starts.
	assert_eq!(
		send(app, "evt_5", "customer.subscription.deleted", ended).await,
		200
	);
	let over = subscription().await;
	assert_eq!(
		(&over["plan"], &over["status"]),
		(&json!("hobby"), &json!("canceled"))
	);
	assert_eq!(audited(app, "billing.plan_changed").await, 2);

	// A subscription to a price no plan here has changes no plan, and
	// says so in the audit log.
	till.subscribe(
		"sub_2",
		"cus_1",
		SubscriptionStatus::Active,
		"price_unheard_of",
	);
	assert_eq!(
		send(
			app,
			"evt_6",
			"customer.subscription.created",
			json!({ "id": "sub_2" })
		)
		.await,
		200
	);
	let unsold = subscription().await;
	assert_eq!(
		(&unsold["plan"], &unsold["status"]),
		(&json!("hobby"), &json!("canceled"))
	);
	assert_eq!(audited(app, "billing.unknown_price").await, 1);

	// Money coming back out is noted against the organisation whose
	// charge the provider says it was, whatever the event says.
	till.charge("ch_1", "cus_1");
	assert_eq!(
		send(
			app,
			"evt_7",
			"charge.dispute.created",
			json!({ "id": "dp_1", "charge": "ch_1" })
		)
		.await,
		200
	);
	assert_eq!(audited(app, "billing.dispute").await, 1);
	assert_eq!(
		send(
			app,
			"evt_7b",
			"charge.refunded",
			json!({ "id": "ch_1", "customer": "cus_2" })
		)
		.await,
		200
	);
	assert_eq!(audited(app, "billing.refund").await, 1);
	// A note that can't be placed while the provider is away is let go:
	// it would change nothing.
	till.down(true);
	assert_eq!(
		send(app, "evt_7c", "charge.refunded", json!({ "id": "ch_1" })).await,
		200
	);
	till.down(false);
	assert_eq!(audited(app, "billing.refund").await, 1);

	// Somebody else's customer, a subscription the provider doesn't have,
	// and a kind of event nothing here follows: all dealt with, by doing
	// nothing.
	till.subscribe("sub_9", "cus_999", SubscriptionStatus::Active, PRO_PRICE);
	for (id, kind, object) in [
		(
			"evt_8",
			"customer.subscription.created",
			json!({ "id": "sub_9" }),
		),
		(
			"evt_9",
			"customer.subscription.updated",
			json!({ "id": "sub_gone" }),
		),
		("evt_10", "customer.created", json!({ "id": "cus_1" })),
	] {
		assert_eq!(send(app, id, kind, object).await, 200, "{id}");
	}
	assert_eq!(subscription().await["plan"], "hobby");

	// Nobody outside sees any of it, and another organisation's checkout
	// is another customer.
	let mallory = app.sign_in("mallory@example.com").await;
	let answer = app
		.call(
			"subscription",
			json!({ "organization": org }),
			As::Session(&mallory),
		)
		.await;
	assert_eq!(answer.status, 404, "{}", answer.text);
	checkout("pro", As::Session(&mallory))
		.await
		.refused(404, "organization_not_found");
	let theirs = app.personal(As::Session(&mallory)).await;
	app.call(
		"checkout",
		json!({ "organization": theirs, "plan": "pro" }),
		As::Session(&mallory),
	)
	.await
	.expect(200);
	assert_eq!(till.customers(), ["cus_1", "cus_2"]);
	let accounts = BillingAccount::query()
		.all(&app.system())
		.await
		.expect("accounts");
	assert_eq!(accounts.len(), 2);
	// The signing secret is the configuration's alone.
	assert_eq!(
		app.find_in_every_table(WEBHOOK_SECRET).await,
		Vec::<String>::new()
	);
}

/// A control plane that takes no payment sells nothing, and has no route
/// for a provider's events.
pub async fn without_payment_nothing_is_sold(app: &App) {
	let ana = app.sign_in("ana@example.com").await;
	let org = app.personal(As::Session(&ana)).await;
	let summary = app
		.call(
			"subscription",
			json!({ "organization": org }),
			As::Session(&ana),
		)
		.await;
	let summary = summary.expect(200).json();
	assert_eq!(
		(&summary["payments"], &summary["sold"]),
		(&json!(false), &json!([]))
	);
	app.call(
		"checkout",
		json!({ "organization": org, "plan": "pro" }),
		As::Session(&ana),
	)
	.await
	.refused(409, "payments_unavailable");
	app.call("portal", json!({ "organization": org }), As::Session(&ana))
		.await
		.refused(409, "payments_unavailable");
	let event = json!({ "id": "evt_1", "type": "x", "data": { "object": {} } });
	assert_eq!(post(app, WEBHOOK_SECRET, &event).await, 404);
}

/// What the provider says is caught up with when its events arrive out of
/// order or not at all: an answer that was already old when it was written
/// is replaced, the sweeper asks about a subscription whose paid time ran
/// out in silence, and a second subscription beside a running one changes
/// nothing.
#[expect(
	clippy::cognitive_complexity,
	clippy::too_many_lines,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn a_missed_event_is_caught_up_with(app: &App, till: &Till) {
	let ana = app.sign_in("ana@example.com").await;
	let org = app.personal(As::Session(&ana)).await;
	let subscription = || {
		let caller = As::Session(&ana);
		let org = org.clone();
		async move {
			app.call("subscription", json!({ "organization": org }), caller)
				.await
				.expect(200)
				.json()
		}
	};
	app.call(
		"checkout",
		json!({ "organization": org, "plan": "pro" }),
		As::Session(&ana),
	)
	.await
	.expect(200);
	// Paid up to two hours ago: the provider renews it, and here that
	// event never arrives.
	let lapsed = leptoskit_db::now() - chrono::TimeDelta::hours(2);
	till.subscribe_until(
		"sub_1",
		"cus_1",
		SubscriptionStatus::Active,
		PRO_PRICE,
		lapsed,
	);
	let about = |id: &str| json!({ "id": id });
	assert_eq!(
		send(
			app,
			"evt_1",
			"customer.subscription.created",
			about("sub_1")
		)
		.await,
		200
	);
	assert_eq!(subscription().await["plan"], "pro");

	// A second subscription beside the running one changes nothing, and
	// is noted.
	till.subscribe("sub_2", "cus_1", SubscriptionStatus::Active, PRO_PRICE);
	assert_eq!(
		send(
			app,
			"evt_2",
			"customer.subscription.created",
			about("sub_2")
		)
		.await,
		200
	);
	assert_eq!(audited(app, "billing.second_subscription").await, 1);
	let account = BillingAccount::query()
		.one(&app.system())
		.await
		.expect("an account");
	assert_eq!(account.subscription.as_deref(), Some("sub_1"));

	// The renewal nobody told us about: the sweeper asks.
	till.subscribe("sub_1", "cus_1", SubscriptionStatus::Active, PRO_PRICE);
	let swept = app.control.sweep().await.expect("the sweep runs");
	assert_eq!(swept.subscriptions, 1);
	let renewed = subscription().await;
	assert_eq!(
		(&renewed["plan"], &renewed["period_end"]),
		(&json!("pro"), &json!("2027-01-15T08:00:00Z"))
	);
	// Paid up, there is nothing to ask.
	let swept = app.control.sweep().await.expect("the sweep runs");
	assert_eq!(swept.subscriptions, 0);

	// An answer already on its way when the subscription ended is written,
	// and then put right: the provider is asked once more.
	till.answer_late_once("sub_1");
	till.subscribe("sub_1", "cus_1", SubscriptionStatus::Canceled, PRO_PRICE);
	till.subscribe("sub_2", "cus_1", SubscriptionStatus::Canceled, PRO_PRICE);
	assert_eq!(
		send(
			app,
			"evt_3",
			"customer.subscription.deleted",
			about("sub_1")
		)
		.await,
		200
	);
	let over = subscription().await;
	assert_eq!(
		(&over["plan"], &over["status"]),
		(&json!("hobby"), &json!("canceled"))
	);

	// A cancellation nobody told us about, on a subscription whose paid
	// time is over: the sweeper finds that too.
	till.subscribe_until(
		"sub_3",
		"cus_1",
		SubscriptionStatus::Active,
		PRO_PRICE,
		lapsed,
	);
	assert_eq!(
		send(
			app,
			"evt_4",
			"customer.subscription.created",
			about("sub_3")
		)
		.await,
		200
	);
	assert_eq!(subscription().await["plan"], "pro");
	till.subscribe_until(
		"sub_3",
		"cus_1",
		SubscriptionStatus::Canceled,
		PRO_PRICE,
		lapsed,
	);
	// The provider away, the plan stays until it can be asked.
	till.down(true);
	app.control.sweep().await.expect("the sweep runs");
	assert_eq!(subscription().await["plan"], "pro");
	till.down(false);
	let swept = app.control.sweep().await.expect("the sweep runs");
	assert_eq!(swept.subscriptions, 1);
	assert_eq!(subscription().await["plan"], "hobby");

	// A plan an operator granted isn't the provider's to take away: the
	// grant outlasts a subscription started after it ending.
	let ops = super::shipping::operator(app).await;
	app.call(
		"grant_plan",
		json!({ "organization": org, "plan": "pro", "note": "by agreement" }),
		As::Session(&ops),
	)
	.await
	.expect(200);
	till.subscribe("sub_4", "cus_1", SubscriptionStatus::Active, PRO_PRICE);
	assert_eq!(
		send(
			app,
			"evt_5",
			"customer.subscription.created",
			about("sub_4")
		)
		.await,
		200
	);
	till.subscribe("sub_4", "cus_1", SubscriptionStatus::Canceled, PRO_PRICE);
	assert_eq!(
		send(
			app,
			"evt_6",
			"customer.subscription.deleted",
			about("sub_4")
		)
		.await,
		200
	);
	let agreed = subscription().await;
	assert_eq!(
		(&agreed["plan"], &agreed["status"]),
		(&json!("pro"), &json!("canceled"))
	);
	assert_eq!(
		agreed["grant"],
		json!({ "plan": "pro", "expires_at": null, "trial": false, "unbilled": true }),
		"{agreed}"
	);
}

/// `pro`'s own spend cap in `billing::catalogue_with_team`, in minor units.
const PRO_CAP: u64 = 50;
/// `team`'s own spend cap there: ten times `pro`'s.
const TEAM_CAP: u64 = 500;
/// The provider's customer for the first organisation to check out.
const FIRST_CUSTOMER: &str = "cus_1";

/// Fails unless `shop`'s organisation is on `plan`.
async fn is_on(shop: &Shop<'_>, plan: &str) {
	let summary = shop
		.app
		.call(
			"subscription",
			json!({ "organization": shop.org }),
			shop.as_ana(),
		)
		.await
		.expect(200)
		.json();
	assert_eq!(summary["plan"], plan, "{summary}");
}

/// Fails unless the cap in force for `shop`'s organisation is its own, and
/// is `cap`.
async fn own_cap_in_force(shop: &Shop<'_>, cap: u64) {
	let cost = &super::billing::usage(shop).await["cost"];
	assert_eq!(
		(&cost["spend_cap"], &cost["own_spend_cap"]),
		(&json!(cap), &json!(true)),
		"{cost}"
	);
}

/// Sends `event`, the provider's word about the subscription `id`, and
/// fails unless it is dealt with.
async fn sent(app: &App, event: &str, kind: &str, id: &str) {
	assert_eq!(
		send(app, event, kind, json!({ "id": id })).await,
		200,
		"the event about {id} is dealt with"
	);
}

/// Has the provider say that the subscription `id` of [`FIRST_CUSTOMER`] is
/// now active on `price`, and sends `event` about it, which makes the
/// organisation that follows `id` change plan.
async fn runs(app: &App, till: &Till, event: &str, id: &str, price: &str) {
	till.subscribe(id, FIRST_CUSTOMER, SubscriptionStatus::Active, price);
	sent(app, event, "customer.subscription.updated", id).await;
}

/// [`runs`] for a subscription that is now over: the organisation that
/// follows it is back on the plan everyone starts on.
async fn ends(app: &App, till: &Till, event: &str, id: &str, price: &str) {
	till.subscribe(id, FIRST_CUSTOMER, SubscriptionStatus::Canceled, price);
	sent(app, event, "customer.subscription.deleted", id).await;
}

/// An organisation's own spend cap is never above the cap of the plan it is
/// on. `set_spend_cap` sees to that when one is set; when the provider moves
/// the organisation to another plan, one past that plan's own cap comes down
/// to it, and one that fits is left as it is.
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn an_own_cap_is_held_to_the_plan_the_organisation_moves_to(app: &App, till: &Till) {
	let shop = Shop::open(app).await;
	let (org, ana) = (shop.org.as_str(), shop.as_ana());
	let checkout = |to: &str| app.call("checkout", json!({ "organization": org, "plan": to }), ana);
	let cap = |cap: u64| {
		app.call(
			"set_spend_cap",
			json!({ "organization": org, "cap": cap }),
			ana,
		)
	};
	// An own cap that fits on both plans.
	let fits = 40;

	// On `pro`, whose own cap is 50, the owner sets the organisation's cap
	// lower still.
	checkout("pro").await.expect(200);
	assert_eq!(till.customers(), [FIRST_CUSTOMER]);
	runs(app, till, "evt_1", "sub_1", PRO_PRICE).await;
	is_on(&shop, "pro").await;
	assert_eq!(
		cap(fits).await.expect(200).json(),
		json!({ "cap": fits, "own": true })
	);

	// At the provider's portal the subscription changes to `team`'s price,
	// whose own cap is 500. The organisation's cap goes with it: it isn't
	// raised to the new plan's.
	runs(app, till, "evt_2", "sub_1", TEAM_PRICE).await;
	is_on(&shop, "team").await;
	own_cap_in_force(&shop, fits).await;

	// Back to `pro`'s price: a cap that already fits is left as it is. Three
	// build minutes, ten past what `pro` includes, are under it, so a
	// deployment is still made.
	runs(app, till, "evt_3", "sub_1", PRO_PRICE).await;
	is_on(&shop, "pro").await;
	own_cap_in_force(&shop, fits).await;
	super::billing::ship_after(&shop, b"three minutes", 180).await;
	assert_eq!(super::billing::usage(&shop).await["cost"]["over"], 10);

	// On `team` again, the owner sets the cap to the most `team` allows.
	runs(app, till, "evt_4", "sub_1", TEAM_PRICE).await;
	is_on(&shop, "team").await;
	assert_eq!(
		cap(TEAM_CAP).await.expect(200).json(),
		json!({ "cap": TEAM_CAP, "own": true })
	);

	// The subscription ends, and the organisation subscribes to `pro`.
	ends(app, till, "evt_5", "sub_1", TEAM_PRICE).await;
	is_on(&shop, "hobby").await;
	checkout("pro").await.expect(200);
	runs(app, till, "evt_6", "sub_2", PRO_PRICE).await;
	is_on(&shop, "pro").await;

	// A cap of 500 can't be set on `pro`, so the one set on `team` doesn't
	// stay in force: it is `pro`'s own now.
	cap(TEAM_CAP).await.refused(403, "cap_above_plan");
	own_cap_in_force(&shop, PRO_CAP).await;

	// Eight build minutes in all, 60 past what `pro` includes: past a cap of
	// 50, and not past one of 500. Another deployment is refused, and
	// nothing is made.
	super::billing::ship_after(&shop, b"five more minutes", 300).await;
	let cost = &super::billing::usage(&shop).await["cost"];
	assert_eq!(
		(&cost["over"], &cost["cap_reached"]),
		(&json!(60), &json!(true)),
		"{cost}"
	);

	let digest = shop.upload(b"past the cap").await;
	shop.deploy("production", &digest, json!({ "database": "sqlite" }))
		.await
		.refused(403, "spend_cap_reached");
	shop.on("deployment", "production", 3).await.expect(404);
}

/// Payment config with Stripe Billing Meter Events enabled for Linux build
/// minutes and XS compute seconds.
pub fn taking_metered_payment(till: &Till) -> impl FnOnce(&mut ControlConfig) + use<> {
	let till = till.clone();
	move |config| {
		config.catalogue = Some(super::billing::catalogue());
		config.payments = Some(PaymentsConfig {
			provider: Arc::new(till),
			webhook_secret: WEBHOOK_SECRET.to_owned(),
			livemode: false,
			prices: BTreeMap::from([("pro".to_owned(), PRO_PRICE.to_owned())]),
			meter_events: BTreeMap::from([
				(
					"build_minutes_linux".to_owned(),
					"lk_build_minutes_linux".to_owned(),
				),
				(
					"compute_seconds_xs".to_owned(),
					"lk_compute_seconds_xs".to_owned(),
				),
			]),
			automatic_tax: false,
		});
	}
}

/// Payment config where `hobby` enforces scale limits (`max_size = "xs"`,
/// `max_replicas = 1`, `require_sleep = true`) and `pro` allows larger
/// always-on workloads.
pub fn taking_payment_with_scale_limits(till: &Till) -> impl FnOnce(&mut ControlConfig) + use<> {
	let till = till.clone();
	move |config| {
		config.catalogue = Some(
			leptoskit_cloud::server::catalogue_from_json(
				r#"{
					"currency": "usd",
					"plans": [
						{
							"id": "hobby", "name": "Hobby", "monthly": 0,
							"allowances": { "build_minutes_linux": 100 },
							"limits": {
								"organizations": 2,
								"projects": 1,
								"custom_domains": 0,
								"max_size": "xs",
								"max_replicas": 1,
								"require_sleep": true
							}
						},
						{
							"id": "pro", "name": "Pro", "monthly": 2900, "included_usage": 1000,
							"allowances": { "build_minutes_linux": 500 },
							"limits": {
								"custom_domains": 10,
								"max_size": "l",
								"max_replicas": 10,
								"require_sleep": false
							},
							"spend_cap": 5000
						}
					],
					"meters": {
						"build_minutes_linux": { "minor": 10 },
						"compute_seconds_xs": { "minor": 1, "per": 100 },
						"compute_seconds_m": { "minor": 4, "per": 100 }
					}
				}"#,
			)
			.expect("scale-limited catalogue"),
		);
		config.payments = Some(PaymentsConfig {
			provider: Arc::new(till),
			webhook_secret: WEBHOOK_SECRET.to_owned(),
			livemode: false,
			prices: BTreeMap::from([("pro".to_owned(), PRO_PRICE.to_owned())]),
			meter_events: BTreeMap::new(),
			automatic_tax: false,
		});
	}
}

/// When Stripe meter events are configured, paid organisations can raise their
/// spend cap past the plan default, billable usage deltas are exported
/// idempotently with deterministic identifiers, failed provider calls retry
/// cleanly, and free plans are never exported.
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn metered_usage_exports_to_provider_and_allows_raising_spend_cap(
	app: &App,
	till: &Till,
) {
	use leptoskit_auth::Organization;
	use leptoskit_cloud::tables::MeterExport;

	let shop = Shop::open(app).await;
	let (org, ana) = (shop.org.as_str(), shop.as_ana());

	// Subscribe Ana's org to `pro`.
	app.call(
		"checkout",
		json!({ "organization": org, "plan": "pro" }),
		ana,
	)
	.await
	.expect(200);
	runs(app, till, "evt_m1", "sub_m1", PRO_PRICE).await;
	is_on(&shop, "pro").await;

	// With metered billing configured, raising the cap past `pro`'s default
	// (50) is allowed so customers can authorise metered overage.
	let raised = app
		.call(
			"set_spend_cap",
			json!({ "organization": org, "cap": 500 }),
			ana,
		)
		.await;
	assert_eq!(
		raised.expect(200).json(),
		json!({ "cap": 500, "own": true })
	);

	// Ship 3 build minutes on `pro` (0 allowance -> 3 billable).
	super::billing::ship_after(&shop, b"meter-1", 180).await;
	shop.sweep().await;

	let org_row = Organization::query()
		.filter(|row| row.slug.eq(org))
		.first(&app.system())
		.await
		.expect("org")
		.expect("org exists");
	let period = chrono::Utc::now().format("%Y-%m").to_string();

	let events = till.meter_events();
	assert_eq!(events.len(), 1, "{events:?}");
	assert_eq!(events[0].event_name, "lk_build_minutes_linux");
	assert_eq!(events[0].customer, FIRST_CUSTOMER);
	assert_eq!(events[0].value, 3);
	assert_eq!(
		events[0].identifier,
		format!("lk:{}:{period}:build_minutes_linux:3", org_row.id.uuid())
	);

	// Sweeping again without new usage exports nothing.
	shop.sweep().await;
	assert_eq!(till.meter_events().len(), 1);

	// While provider is down, new usage does not advance MeterExport and
	// retries cleanly once provider recovers.
	super::billing::ship_after(&shop, b"meter-2", 120).await;
	till.down(true);
	shop.sweep().await;
	assert_eq!(till.meter_events().len(), 1);
	let export_row = MeterExport::query()
		.filter(|row| row.organization_id.eq(org_row.id))
		.first(&app.system())
		.await
		.expect("export row")
		.expect("export row exists");
	assert_eq!(export_row.exported_quantity, 3);

	till.down(false);
	shop.sweep().await;
	let events = till.meter_events();
	assert_eq!(events.len(), 2, "{events:?}");
	assert_eq!(events[1].value, 2);
	assert_eq!(
		events[1].identifier,
		format!("lk:{}:{period}:build_minutes_linux:5", org_row.id.uuid())
	);

	// A free-plan organisation is never exported even when over allowance.
	let bob = app.sign_in("bob@example.com").await;
	let bob_org = app.personal(As::Session(&bob)).await;
	app.project(As::Session(&bob), &bob_org, "freeapp").await;
	app.call(
		"set_spend_cap",
		json!({ "organization": bob_org, "cap": 100 }),
		As::Session(&bob),
	)
	.await
	.refused(403, "payment_required");
	let bob_digest =
		super::shipping::upload(app, As::Session(&bob), &bob_org, "freeapp", b"free-build").await;
	app.call(
		"deploy",
		json!({
			"organization": bob_org,
			"project": "freeapp",
			"environment": "production",
			"source": { "kind": "upload", "archive": bob_digest },
			"config": { "app": { "database": "sqlite" } },
			"host": "bob-laptop",
		}),
		As::Session(&bob),
	)
	.await
	.expect(200);
	let job = shop.build.take().await;
	shop.build
		.finish(&job, super::shipping::built(&job, b"free-build", &[]))
		.await
		.expect(200);
	let release = shop.cluster.take().await;
	shop.cluster
		.finish(&release, super::shipping::applied())
		.await
		.expect(200);
	shop.sweep().await;
	// Still only Ana's 2 meter events — nothing for Bob's free plan.
	assert_eq!(till.meter_events().len(), 2);
}

/// Downgrading from a paid plan to `hobby` immediately queues a
/// `SuspendEnvironment` (`PlanLimitExceeded`, `Sleep`) job for any placed
/// environment whose scale exceeds `hobby`'s limits; re-subscribing to `pro`
/// automatically resumes it on the next sweep.
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn plan_downgrade_suspends_oversized_environments_and_upgrade_resumes(
	app: &App,
	till: &Till,
) {
	use leptoskit_cloud::tables::Placement;

	let shop = Shop::open(app).await;
	let (org, ana) = (shop.org.as_str(), shop.as_ana());

	// Subscribe to `pro` and configure an oversized, always-on environment.
	app.call(
		"checkout",
		json!({ "organization": org, "plan": "pro" }),
		ana,
	)
	.await
	.expect(200);
	runs(app, till, "evt_d1", "sub_d1", PRO_PRICE).await;
	is_on(&shop, "pro").await;

	app.call(
		"update_environment",
		json!({
			"organization": org,
			"project": "notes",
			"environment": "production",
			"revision": 0,
			"scale": {
				"app": { "size": "m", "min": 2, "max": 4, "sleep": "never" },
				"services": {},
			},
		}),
		ana,
	)
	.await
	.expect(200);
	super::billing::ship_after(&shop, b"oversized-pro", 30).await;

	let placement = Placement::query()
		.first(&app.system())
		.await
		.expect("placement")
		.expect("placement exists");
	assert_eq!(placement.suspended_reason, None);

	// Subscription ends -> downgraded to `hobby`. Suspension is queued
	// immediately inside the webhook transaction.
	ends(app, till, "evt_d2", "sub_d1", PRO_PRICE).await;
	is_on(&shop, "hobby").await;

	let placement = Placement::query()
		.first(&app.system())
		.await
		.expect("placement")
		.expect("placement exists");
	assert_eq!(
		placement.suspended_reason.as_deref(),
		Some("plan_limit_exceeded")
	);
	assert!(placement.suspended_at.is_some());

	let suspend_job = shop.cluster.take().await;
	assert_eq!(suspend_job["input"]["kind"], "suspend_environment");
	assert_eq!(suspend_job["input"]["reason"], "plan_limit_exceeded");
	assert_eq!(suspend_job["input"]["mode"], "sleep");
	shop.cluster
		.finish(
			&suspend_job,
			json!({ "kind": "suspend_environment", "result": "suspended" }),
		)
		.await
		.expect(200);

	// Sweeping while still on `hobby` keeps it suspended.
	shop.sweep().await;
	assert!(shop.cluster.claim().await.is_none());

	// Upgrading back to `pro` clears the limit violation; sweep auto-resumes.
	app.call(
		"checkout",
		json!({ "organization": org, "plan": "pro" }),
		ana,
	)
	.await
	.expect(200);
	runs(app, till, "evt_d3", "sub_d2", PRO_PRICE).await;
	is_on(&shop, "pro").await;

	shop.sweep().await;
	let placement = Placement::query()
		.first(&app.system())
		.await
		.expect("placement")
		.expect("placement exists");
	assert_eq!(placement.suspended_reason, None);

	let resume_job = shop.cluster.take().await;
	assert_eq!(resume_job["input"]["kind"], "release");
	shop.cluster
		.finish(&resume_job, super::shipping::applied())
		.await
		.expect(200);
}

/// Deterministic on-chain Solana Subscriptions test cluster backed by
/// [`leptoskit_cloud::server::FakeSolanaRpc`].
pub struct SolanaTestCluster {
	window_start: i64,
	pub rpc: Arc<leptoskit_cloud::server::FakeSolanaRpc>,
	pub program_id: leptoskit_cloud::solana::SolanaAddress,
	pub merchant: leptoskit_cloud::solana::SolanaAddress,
	pub mint: leptoskit_cloud::solana::SolanaAddress,
	pub token_program: leptoskit_cloud::solana::SolanaAddress,
	pub plan_id: u64,
	pub plan_pda: leptoskit_cloud::solana::SolanaAddress,
	pub plan_bump: u8,
	pub amount: u64,
	pub period_hours: u64,
	pub created_at: i64,
}

impl Default for SolanaTestCluster {
	fn default() -> Self {
		Self::new()
	}
}

impl SolanaTestCluster {
	pub fn new() -> Self {
		use leptoskit_cloud::solana::*;

		let rpc = Arc::new(leptoskit_cloud::server::FakeSolanaRpc::new());
		let program_id = subscriptions_program_id();
		let merchant = SolanaAddress::from_bytes([17; 32]);
		let mint = usdc_devnet_mint();
		let token_program = spl_token_program_id();
		let plan_id = 1_u64;
		let amount = 29_000_000_u64;
		let period_hours = 720_u64;
		let created_at = 1_700_000_000_i64;
		let plan_derived = find_plan(&program_id, &merchant, plan_id).expect("plan PDA");

		let mut pullers = [system_program_id(); PLAN_ADDRESS_SLOTS];
		pullers[0] = merchant;
		let plan_account = PlanAccount {
			discriminator: AccountDiscriminator::Plan.as_u8(),
			owner: merchant,
			bump: plan_derived.bump,
			status: PlanStatus::Active,
			data: PlanData {
				plan_id,
				mint,
				terms: PlanTerms {
					amount,
					period_hours,
					created_at,
				},
				end_ts: 0,
				destinations: [SolanaAddress::from_bytes([0; 32]); PLAN_ADDRESS_SLOTS],
				pullers,
				metadata_uri: "https://cloud.leptoskit.dev/plans/pro.json".to_owned(),
			},
		};
		rpc.set_plan(plan_derived.address, program_id, &plan_account);

		Self {
			window_start: leptoskit_db::now().timestamp() - 60,
			rpc,
			program_id,
			merchant,
			mint,
			token_program,
			plan_id,
			plan_pda: plan_derived.address,
			plan_bump: plan_derived.bump,
			amount,
			period_hours,
			created_at,
		}
	}

	pub fn config(&self) -> leptoskit_cloud::server::SolanaPaymentsConfig {
		self.config_with_overages(false)
	}

	pub fn config_with_overages(
		&self,
		allow_overages: bool,
	) -> leptoskit_cloud::server::SolanaPaymentsConfig {
		leptoskit_cloud::server::SolanaPaymentsConfig {
			rpc: Arc::clone(&self.rpc) as leptoskit_cloud::server::SharedSolanaRpc,
			rpc_url_public: "https://api.devnet.solana.com".to_owned(),
			cluster: "devnet".to_owned(),
			program_id: self.program_id,
			merchant: self.merchant,
			mint: self.mint,
			token_program: self.token_program,
			plans: BTreeMap::from([(
				"pro".to_owned(),
				leptoskit_cloud::server::SolanaPlanSpec {
					plan_id: self.plan_id,
					plan_pda: self.plan_pda,
					amount: self.amount,
					period_hours: self.period_hours,
					created_at: self.created_at,
				},
			)]),
			allow_overages,
			collection_rate: Some(leptoskit_cloud::server::CollectionRate {
				currency: leptoskit_cloud::pricing::Currency::parse("usd").unwrap(),
				mint: self.mint,
				atomic_per_minor: 10.try_into().unwrap(),
			}),
		}
	}

	/// Records the getTransaction shape of a finalized transfer on the fixture
	/// cluster.
	pub fn seed_collection(
		&self,
		blockhash: &str,
		subscriber: leptoskit_cloud::solana::SolanaAddress,
		signature: &str,
		amount: u64,
	) {
		use base64::Engine as _;
		use leptoskit_cloud::solana::*;
		let source = find_associated_token_address(&subscriber, &self.mint, &self.token_program)
			.unwrap()
			.address;
		let destination =
			find_associated_token_address(&self.merchant, &self.mint, &self.token_program)
				.unwrap()
				.address;
		let delegation =
			find_subscription_delegation(&self.program_id, &self.plan_pda, &subscriber)
				.unwrap()
				.address;
		let authority = find_subscription_authority(&self.program_id, &subscriber, &self.mint)
			.unwrap()
			.address;
		let ix = transfer_subscription_ix(
			&self.program_id,
			&delegation,
			&self.plan_pda,
			&authority,
			&source,
			&destination,
			&self.merchant,
			&self.mint,
			&self.token_program,
			&TransferData {
				amount,
				delegator: subscriber,
				mint: self.mint,
			},
		)
		.unwrap();
		let mut keys = vec![self.merchant.to_string()];
		let mut indices = Vec::new();
		for account in ix.accounts {
			let index = keys
				.iter()
				.position(|key| *key == account.pubkey)
				.unwrap_or_else(|| {
					keys.push(account.pubkey);
					keys.len() - 1
				});
			indices.push(index);
		}
		let balance = |index: usize, owner: SolanaAddress, balance: u64| json!({"accountIndex":index, "mint":self.mint, "owner":owner,"programId":self.token_program,"uiTokenAmount":{"amount":balance.to_string()}});
		let data = base64::engine::general_purpose::STANDARD
			.decode(ix.data_base64)
			.unwrap();
		let program = keys
			.iter()
			.position(|key| *key == self.program_id.to_string())
			.unwrap();
		self.rpc.set_finalized_transaction(signature.to_owned(), json!({
			"slot": 2,
			"blockTime": null,
			"transaction":{"signatures":[signature],"message":{"recentBlockhash": blockhash, "header":{"numRequiredSignatures":1},"accountKeys":keys,"instructions":[{"programIdIndex":program,"accounts":indices,"data":leptoskit_db::base58::encode(&data)}]}},
			"meta":{"err":null,"preTokenBalances":[balance(indices[3],subscriber,amount), balance(indices[4],self.merchant,0)],"postTokenBalances":[balance(indices[3],subscriber,0),balance(indices[4],self.merchant,amount)]}
		})).unwrap();
	}

	/// Populates `SubscriptionAuthority`, `SubscriptionDelegation`, and
	/// subscriber ATA on chain for `subscriber` with `delegated_amount` and
	/// `expires_at_ts`.
	pub fn seed_subscription(
		&self,
		subscriber: leptoskit_cloud::solana::SolanaAddress,
		delegated_amount: u64,
		expires_at_ts: i64,
	) -> (
		leptoskit_cloud::solana::SolanaAddress,
		leptoskit_cloud::solana::SolanaAddress,
	) {
		self.seed_subscription_with_pulled(subscriber, delegated_amount, expires_at_ts, 0)
	}

	/// Populates on-chain subscription accounts with an explicit
	/// `amount_pulled_in_period` value for testing recurring collector pulls.
	pub fn seed_subscription_with_pulled(
		&self,
		subscriber: leptoskit_cloud::solana::SolanaAddress,
		delegated_amount: u64,
		expires_at_ts: i64,
		amount_pulled_in_period: u64,
	) -> (
		leptoskit_cloud::solana::SolanaAddress,
		leptoskit_cloud::solana::SolanaAddress,
	) {
		use leptoskit_cloud::solana::*;

		let authority_derived =
			find_subscription_authority(&self.program_id, &subscriber, &self.mint)
				.expect("authority PDA");
		let sub_derived =
			find_subscription_delegation(&self.program_id, &self.plan_pda, &subscriber)
				.expect("subscription PDA");
		let ata_derived =
			find_associated_token_address(&subscriber, &self.mint, &self.token_program)
				.expect("ATA PDA");

		let init_id = 42_i64;

		self.rpc.set_authority(
			authority_derived.address,
			self.program_id,
			&SubscriptionAuthorityAccount {
				discriminator: AccountDiscriminator::SubscriptionAuthority.as_u8(),
				user: subscriber,
				token_mint: self.mint,
				payer: subscriber,
				bump: authority_derived.bump,
				init_id,
			},
		);
		self.rpc.set_subscription(
			sub_derived.address,
			self.program_id,
			&SubscriptionDelegationAccount {
				header: DelegationHeader {
					discriminator: AccountDiscriminator::SubscriptionDelegation.as_u8(),
					version: 1,
					bump: sub_derived.bump,
					delegator: subscriber,
					delegatee: self.plan_pda,
					payer: subscriber,
					init_id,
				},
				terms: PlanTerms {
					amount: self.amount,
					period_hours: self.period_hours,
					created_at: self.created_at,
				},
				amount_pulled_in_period,
				current_period_start_ts: self.window_start,
				expires_at_ts,
			},
		);
		self.rpc.set_token_account(
			ata_derived.address,
			self.token_program,
			&SplTokenAccountSummary {
				mint: self.mint,
				owner: subscriber,
				amount: self.amount * 3,
				delegate: Some(authority_derived.address),
				state: SplTokenAccountState::Initialized,
				delegated_amount,
			},
		);

		(authority_derived.address, sub_derived.address)
	}
}

/// Dual-provider control-plane config enabling BOTH Stripe (`Till`) and
/// on-chain Solana Subscriptions (`SolanaTestCluster`) over the scale-limited
/// catalogue (`hobby` requires sleep + xs + 1 replica; `pro` allows always-on
/// larger workloads).
pub fn taking_dual_stripe_and_solana_payments(
	till: &Till,
	solana: &SolanaTestCluster,
) -> impl FnOnce(&mut ControlConfig) + use<> {
	let stripe_cfg = taking_payment_with_scale_limits(till);
	let solana_cfg = solana.config();
	move |config| {
		stripe_cfg(config);
		config.solana_payments = Some(solana_cfg);
	}
}

/// Control-plane config enabling Solana Subscriptions with metered overages
/// (`allow_overages = true`) over the standard metering test catalogue (`pro`
/// default spend cap = 50, build minutes = 10 minor units each, 0 allowance).
pub fn taking_solana_payments_with_overages(
	solana: &SolanaTestCluster,
) -> impl FnOnce(&mut ControlConfig) + use<> {
	let solana_cfg = solana.config_with_overages(true);
	move |config| {
		config.catalogue = Some(super::billing::catalogue());
		config.solana_payments = Some(solana_cfg);
	}
}

/// Autonomous AI agent self-funds an organisation on chain using a `billing`
/// API token, deploys a Pro-sized always-on app, tests double-spend & Stripe
/// mutual exclusion, prepares cancel & resume transactions, verifies sweeper
/// batch downgrade + automatic `SuspendEnvironment`, and verifies immediate
/// auto-resume on re-subscription.
#[expect(
	clippy::cognitive_complexity,
	clippy::too_many_lines,
	reason = "end-to-end agentic dual-provider billing lifecycle scenario"
)]
pub async fn solana_autonomous_agent_lifecycle_and_dual_provider_rules(
	app: &App,
	till: &Till,
	solana: &SolanaTestCluster,
) {
	use leptoskit_cloud::server::SolanaRpcError;
	use leptoskit_cloud::solana::SolanaAddress;
	use leptoskit_cloud::tables::Placement;

	let shop = Shop::open(app).await;
	let (org, ana) = (shop.org.as_str(), shop.as_ana());

	// Owner mints an autonomous agent token carrying billing + manage + deploy,
	// plus narrower tokens to prove exact scope & binding enforcement.
	let (agent_token, _) = app
		.token(ana, org, &["billing", "manage", "deploy"], None)
		.await;
	let (deploy_only, _) = app.token(ana, org, &["deploy"], None).await;
	let (project_bound_billing, _) = app.token(ana, org, &["billing"], Some("notes")).await;

	let agent = As::Bearer(&agent_token);
	let subscriber = SolanaAddress::from_bytes([88; 32]);
	let subscriber_str = subscriber.to_string();
	let tx_sig = leptoskit_db::base58::encode(&[5u8; 64]);

	// Narrower & project-bound tokens are refused before touching Solana RPC.
	app.call(
		"solana_subscription_prepare",
		json!({ "organization": org, "plan": "pro", "subscriber": subscriber_str }),
		As::Bearer(&deploy_only),
	)
	.await
	.refused(403, "insufficient_scope");
	app.call(
		"solana_subscription_prepare",
		json!({ "organization": org, "plan": "pro", "subscriber": subscriber_str }),
		As::Bearer(&project_bound_billing),
	)
	.await
	.refused(403, "project_token");

	// Agent inspects subscription and discovers Solana `pro` plan.
	let initial = app
		.call("subscription", json!({ "organization": org }), agent)
		.await
		.expect(200)
		.json();
	assert_eq!(initial["plan"], "hobby");
	assert_eq!(initial["solana_payments"], true);
	assert_eq!(initial["solana_sold"][0]["plan"], "pro");
	assert_eq!(initial["solana_sold"][0]["amount"], solana.amount);

	// Agent prepares transaction instructions (ATA + InitAuthority +
	// Subscribe).
	let prepared = app
		.call(
			"solana_subscription_prepare",
			json!({ "organization": org, "plan": "pro", "subscriber": subscriber_str }),
			agent,
		)
		.await
		.expect(200)
		.json();
	assert_eq!(prepared["needs_ata_create"], true);
	assert_eq!(prepared["needs_authority_init"], true);
	assert_eq!(
		prepared["instructions"].as_array().unwrap().len(),
		3,
		"{prepared}"
	);

	// Verifying before on-chain confirmation is refused cleanly.
	app.call(
		"solana_subscription_verify",
		json!({ "organization": org, "plan": "pro", "subscriber": subscriber_str }),
		agent,
	)
	.await
	.refused(409, "solana_subscription_not_found");
	is_on(&shop, "hobby").await;

	// Under-approved token allowance is refused cleanly.
	solana.seed_subscription(subscriber, solana.amount - 1, 0);
	app.call(
		"solana_subscription_verify",
		json!({ "organization": org, "plan": "pro", "subscriber": subscriber_str }),
		agent,
	)
	.await
	.refused(409, "solana_token_not_approved");
	is_on(&shop, "hobby").await;

	// Full on-chain delegation verifies and upgrades org to `pro`.
	let (authority_pda, delegation_pda) = solana.seed_subscription(subscriber, solana.amount, 0);
	let verified = app
		.call(
			"solana_subscription_verify",
			json!({
				"organization": org,
				"plan": "pro",
				"subscriber": subscriber_str,
				"tx_signature": tx_sig,
			}),
			agent,
		)
		.await
		.expect(200)
		.json();
	assert_eq!(verified["plan"], "pro");
	assert_eq!(verified["provider"], "solana");
	assert_eq!(verified["status"], "active");
	assert_eq!(verified["solana"]["cluster"], "devnet");
	assert_eq!(verified["solana"]["subscriber"], subscriber_str);
	assert_eq!(
		verified["solana"]["delegation_pda"],
		delegation_pda.to_string()
	);
	assert_eq!(
		verified["solana"]["authority_pda"],
		authority_pda.to_string()
	);
	assert_eq!(verified["solana"]["tx_signature"], tx_sig);
	assert_eq!(audited(app, "billing.solana_subscribe").await, 1);
	assert_eq!(audited(app, "billing.solana_plan_changed").await, 1);

	// Another organisation cannot double-spend the same on-chain delegation
	// PDA.
	let bob = app.sign_in("bob-solana@example.com").await;
	let bob_org = app.personal(As::Session(&bob)).await;
	app.call(
		"solana_subscription_verify",
		json!({ "organization": bob_org, "plan": "pro", "subscriber": subscriber_str }),
		As::Session(&bob),
	)
	.await
	.refused(409, "solana_subscription_already_bound");

	// Mutual exclusion: active Solana org cannot start a Stripe checkout.
	app.call(
		"checkout",
		json!({ "organization": org, "plan": "pro" }),
		ana,
	)
	.await
	.refused(409, "already_subscribed");

	// With `allow_overages = false` (default), raising the spend cap above
	// `pro`'s default (5000) is refused.
	app.call(
		"set_spend_cap",
		json!({ "organization": org, "cap": 6000 }),
		ana,
	)
	.await
	.refused(403, "cap_above_plan");

	// Agent scales `production` to Pro size (always-on, M, 2-4 replicas) &
	// deploys.
	app.call(
		"update_environment",
		json!({
			"organization": org,
			"project": "notes",
			"environment": "production",
			"revision": 0,
			"scale": {
				"app": { "size": "m", "min": 2, "max": 4, "sleep": "never" },
				"services": {},
			},
		}),
		agent,
	)
	.await
	.expect(200);
	super::billing::ship_after(&shop, b"solana-pro-app", 30).await;

	// Agent prepares cancel instruction, then simulates on-chain cancel at
	// period end.
	let cancel_prep = app
		.call(
			"solana_subscription_cancel_prepare",
			json!({ "organization": org }),
			agent,
		)
		.await
		.expect(200)
		.json();
	assert_eq!(cancel_prep["instructions"].as_array().unwrap().len(), 1);
	assert_eq!(cancel_prep["subscription_pda"], delegation_pda.to_string());

	let future_expiry = leptoskit_db::now().timestamp() + 3600;
	solana.seed_subscription(subscriber, solana.amount, future_expiry);

	// Sweeper syncs `cancel_at_period_end = true` while keeping `pro` until
	// expiry.
	let swept = app.control.sweep().await.expect("sweep");
	assert_eq!(swept.subscriptions, 1);
	let cancelling = app
		.call("subscription", json!({ "organization": org }), agent)
		.await
		.expect(200)
		.json();
	assert_eq!(cancelling["plan"], "pro");
	assert_eq!(cancelling["cancel_at_period_end"], true);

	// Agent prepares resume instruction against live on-chain `expires_at_ts`.
	let resume_prep = app
		.call(
			"solana_subscription_resume_prepare",
			json!({ "organization": org }),
			agent,
		)
		.await
		.expect(200)
		.json();
	assert_eq!(resume_prep["instructions"].as_array().unwrap().len(), 1);

	// Once expired on chain, RPC outage NEVER downgrades; once RPC recovers,
	// sweeper downgrades to `hobby` and queues `SuspendEnvironment` (`Sleep`).
	let past_expiry = leptoskit_db::now().timestamp() - 10;
	solana.seed_subscription(subscriber, solana.amount, past_expiry);
	solana.rpc.fail_all(SolanaRpcError::Unavailable);
	app.control.sweep().await.expect("sweep during RPC outage");
	is_on(&shop, "pro").await;

	solana.rpc.clear_failures();
	let swept = app.control.sweep().await.expect("sweep after expiry");
	assert_eq!(swept.subscriptions, 1);
	is_on(&shop, "hobby").await;

	let placement = Placement::query()
		.first(&app.system())
		.await
		.expect("placement")
		.expect("placement exists");
	assert_eq!(
		placement.suspended_reason.as_deref(),
		Some("plan_limit_exceeded")
	);
	let suspend_job = shop.cluster.take().await;
	assert_eq!(suspend_job["input"]["kind"], "suspend_environment");
	assert_eq!(suspend_job["input"]["reason"], "plan_limit_exceeded");
	assert_eq!(suspend_job["input"]["mode"], "sleep");
	shop.cluster
		.finish(
			&suspend_job,
			json!({ "kind": "suspend_environment", "result": "suspended" }),
		)
		.await
		.expect(200);

	// Re-subscribing on Solana immediately upgrades back to `pro` and wakes the
	// suspended environment without waiting for another sweep.
	solana.seed_subscription(subscriber, solana.amount, 0);
	app.call(
		"solana_subscription_verify",
		json!({ "organization": org, "plan": "pro", "subscriber": subscriber_str }),
		agent,
	)
	.await
	.expect(200);
	is_on(&shop, "pro").await;

	let resumed_placement = Placement::query()
		.first(&app.system())
		.await
		.expect("placement")
		.expect("placement exists");
	assert_eq!(resumed_placement.suspended_reason, None);
	let resume_job = shop.cluster.take().await;
	assert_eq!(resume_job["input"]["kind"], "release");
	shop.cluster
		.finish(&resume_job, super::shipping::applied())
		.await
		.expect(200);

	// Reverse mutual exclusion: an active Stripe org cannot prepare or verify
	// a Solana subscription until Stripe ends.
	app.call(
		"checkout",
		json!({ "organization": bob_org, "plan": "pro" }),
		As::Session(&bob),
	)
	.await
	.expect(200);
	till.subscribe("sub_bob", "cus_1", SubscriptionStatus::Active, PRO_PRICE);
	sent(
		app,
		"evt_bob_stripe",
		"customer.subscription.created",
		"sub_bob",
	)
	.await;

	let bob_wallet = SolanaAddress::from_bytes([99; 32]);
	solana.seed_subscription(bob_wallet, solana.amount, 0);
	app.call(
		"solana_subscription_prepare",
		json!({ "organization": bob_org, "plan": "pro", "subscriber": bob_wallet.to_string() }),
		As::Session(&bob),
	)
	.await
	.refused(409, "already_subscribed");
	app.call(
		"solana_subscription_verify",
		json!({ "organization": bob_org, "plan": "pro", "subscriber": bob_wallet.to_string() }),
		As::Session(&bob),
	)
	.await
	.refused(409, "already_subscribed");
}

/// End-to-end verification of operator Solana collection RPCs
/// (`solana_collectible_subscriptions`, `record_solana_collection`) and
/// metered overages (`allow_overages = true`), including spend-cap raising,
/// idempotent recording, `meter_exports` delta tracking, on-chain sync, and
/// strict auto-sleep enforcement when overage hits the org's spend cap.
#[expect(
	clippy::cognitive_complexity,
	clippy::too_many_lines,
	reason = "end-to-end Solana collector and metered overages lifecycle scenario"
)]
pub async fn solana_collector_and_metered_overages_with_spend_cap_enforcement(
	app: &App,
	solana: &SolanaTestCluster,
) {
	use leptoskit_auth::Organization;
	use leptoskit_cloud::solana::SolanaAddress;
	use leptoskit_cloud::tables::MeterExport;
	use leptoskit_cloud::tables::Placement;

	let shop = Shop::open(app).await;
	let (org, ana) = (shop.org.as_str(), shop.as_ana());
	let ops = super::shipping::operator(app).await;
	let as_ops = As::Session(&ops);
	let org_id = Organization::query()
		.filter(|row| row.slug.eq(org))
		.one(&app.system())
		.await
		.expect("org row")
		.id
		.uuid();

	let subscriber = SolanaAddress::from_bytes([71; 32]);
	let subscriber_str = subscriber.to_string();
	let (_, delegation_pda) =
		solana.seed_subscription_with_pulled(subscriber, solana.amount * 2, 0, 0);

	// Subscribe Ana's org to `pro` on Solana.
	app.call(
		"solana_subscription_verify",
		json!({
			"organization": org,
			"plan": "pro",
			"subscriber": subscriber_str,
		}),
		ana,
	)
	.await
	.expect(200);
	is_on(&shop, "pro").await;

	// With `allow_overages = true`, raising the spend cap above `pro`'s
	// catalogue default (50) is permitted.
	let raised = app
		.call(
			"set_spend_cap",
			json!({ "organization": org, "cap": 100 }),
			ana,
		)
		.await;
	assert_eq!(
		raised.expect(200).json(),
		json!({ "cap": 100, "own": true })
	);

	// Non-operators cannot list collectibles or record collections.
	app.call("solana_collectible_subscriptions", json!({}), ana)
		.await
		.refused(403, "operator_required");
	let pull_sig_1 = leptoskit_db::base58::encode(&[11u8; 64]);
	let period = chrono::Utc::now().format("%Y-%m").to_string();
	app.call(
		"record_solana_collection",
		json!({
			"organization_id": org_id,
			"billing_period": period,
			"tx_signature": pull_sig_1,
			"amount_atomic": solana.amount,
		}),
		ana,
	)
	.await
	.refused(403, "operator_required");

	// Incur metered usage: 5 build minutes * 10 minor units = 50 total usage;
	// `pro` includes 20 (`included_usage`), so `over = 30` minor units (< cap
	// 100).
	super::billing::ship_after(&shop, b"solana-overage-1", 5 * 60).await;

	let collectibles = app
		.call(
			"solana_collectible_subscriptions",
			json!({ "organization": org }),
			as_ops,
		)
		.await
		.expect(200)
		.json();
	let items = collectibles.as_array().expect("collectibles array");
	assert_eq!(items.len(), 1, "{collectibles}");
	let item = &items[0];
	assert_eq!(item["organization_slug"], org);
	assert_eq!(item["organization_id"], json!(org_id));
	assert_eq!(item["plan_slug"], "pro");
	assert_eq!(item["subscriber"], subscriber_str);
	assert_eq!(item["plan_pda"], solana.plan_pda.to_string());
	assert_eq!(item["delegation_pda"], delegation_pda.to_string());
	assert_eq!(item["mint"], solana.mint.to_string());
	assert_eq!(item["treasury"], solana.merchant.to_string());
	assert_eq!(item["base_amount_atomic"], 20_000);
	assert_eq!(item["overage_amount_minor"], 30);
	assert_eq!(item["total_due_atomic"], 20_300);
	assert_eq!(item["spend_cap_minor"], 100);
	assert_eq!(item["billing_period"], period);
	assert!(item["next_pull_at"].is_string());
	assert!(item["last_pulled_at"].is_null());

	// Separate operators cannot reserve different signatures for the same
	// quote. A restart keeps the reservation until the finalized bank
	// proves expiry.
	let blockhash = SolanaAddress::from_bytes([7; 32]).to_string();
	let fingerprint = |value: &Value| {
		serde_json::from_value::<leptoskit_cloud::operator::CollectibleSolanaSubscription>(
			value.clone(),
		)
		.unwrap()
		.fingerprint()
		.unwrap()
	};
	let make_attempt = |byte| json!({"organization_id":org_id,"quote_fingerprint":fingerprint(item),"attempt":{"tx_signature":leptoskit_db::base58::encode(&[byte;64]),"blockhash":blockhash,"billing_period":period,"amount_atomic":10,"overage_minor":0}});
	let (left, right) = tokio::join!(
		app.call("reserve_solana_collection", make_attempt(40), as_ops),
		app.call("reserve_solana_collection", make_attempt(41), as_ops)
	);
	assert_eq!(
		[&left, &right]
			.into_iter()
			.filter(|answer| answer.status == 200)
			.count(),
		1
	);
	app.call(
		"reconcile_solana_collections",
		json!({"organization":org}),
		as_ops,
	)
	.await
	.expect(200);
	app.call("reserve_solana_collection", make_attempt(42), as_ops)
		.await
		.refused(409, "collection_in_flight");
	solana
		.rpc
		.set_blockhash(SolanaAddress::from_bytes([8; 32]).to_string());
	app.call(
		"reconcile_solana_collections",
		json!({"organization":org}),
		as_ops,
	)
	.await
	.expect(200);
	assert_eq!(
		leptoskit_cloud::tables::CollectionAttempt::query()
			.count(&app.system())
			.await
			.unwrap(),
		0
	);

	// Simulate on-chain pull completion, then record the collection.
	let collected = 20_300_u64;
	app.call("reserve_solana_collection", json!({"organization_id":org_id,"quote_fingerprint":fingerprint(item),"attempt":{"billing_period":period,"tx_signature":pull_sig_1,"blockhash":SolanaAddress::from_bytes([8;32]).to_string(),"amount_atomic":collected,"overage_minor":30}}),as_ops).await.expect(200);
	solana.seed_subscription_with_pulled(subscriber, solana.amount * 2, 0, collected);
	let request = json!({"organization_id":org_id,"billing_period":period,"tx_signature":pull_sig_1,"amount_atomic":collected,"overage_amount_minor":30});
	app.call("record_solana_collection", request.clone(), as_ops)
		.await
		.refused(409, "collection_not_finalized");
	solana.seed_collection(
		&SolanaAddress::from_bytes([8; 32]).to_string(),
		subscriber,
		&pull_sig_1,
		collected - 1,
	);
	app.call("record_solana_collection", request.clone(), as_ops)
		.await
		.refused(400, "invalid_collection");
	solana.seed_collection(
		&SolanaAddress::from_bytes([9; 32]).to_string(),
		subscriber,
		&pull_sig_1,
		collected,
	);
	app.call("record_solana_collection", request, as_ops)
		.await
		.refused(400, "invalid_collection");
	solana.seed_collection(
		&SolanaAddress::from_bytes([8; 32]).to_string(),
		subscriber,
		&pull_sig_1,
		collected,
	);
	let receipt = app
		.call(
			"record_solana_collection",
			json!({
				"organization_id": org_id,
				"billing_period": period,
				"tx_signature": pull_sig_1,
				"amount_atomic": collected,
				"overage_amount_minor": 30,
			}),
			as_ops,
		)
		.await
		.expect(200)
		.json();
	assert_eq!(receipt["recorded"], true);
	assert_eq!(receipt["synced"], true);
	assert_eq!(receipt["amount_atomic"], collected);
	assert_eq!(receipt["overage_amount_minor"], 30);
	assert_eq!(audited(app, "billing.solana_collect").await, 1);

	// Replaying the same `(organization, billing_period, tx_signature)` is
	// strictly idempotent even while the RPC is unavailable.
	solana
		.rpc
		.fail_all(leptoskit_cloud::server::SolanaRpcError::Unavailable);
	let replay = app
		.call(
			"record_solana_collection",
			json!({
				"organization_id": org_id,
				"billing_period": period,
				"tx_signature": pull_sig_1,
				"amount_atomic": collected,
				"overage_amount_minor": 30,
			}),
			as_ops,
		)
		.await
		.expect(200)
		.json();
	assert_eq!(replay["recorded"], false);
	assert_eq!(replay["collected_at"], receipt["collected_at"]);
	app.call("record_solana_collection", json!({"organization_id":org_id,"billing_period":period,"tx_signature":pull_sig_1,"amount_atomic":collected,"overage_amount_minor":0}), as_ops)
		.await.refused(409, "collection_already_recorded");
	solana.rpc.clear_failures();
	assert_eq!(audited(app, "billing.solana_collect").await, 1);

	let org_row = Organization::query()
		.filter(|row| row.slug.eq(org))
		.one(&app.system())
		.await
		.expect("org row");
	let export_row = MeterExport::query()
		.filter(|row| {
			row.organization_id.eq(org_row.id)
				& row.period.eq(period.as_str())
				& row.meter.eq("solana_overage_minor")
		})
		.one(&app.system())
		.await
		.expect("solana meter_export row");
	assert_eq!(export_row.exported_quantity, 30);

	// With base pulled on chain and overage recorded, nothing is due right now.
	let after_collect = app
		.call(
			"solana_collectible_subscriptions",
			json!({ "organization": org }),
			as_ops,
		)
		.await
		.expect(200)
		.json();
	assert_eq!(
		after_collect.as_array().unwrap().len(),
		0,
		"{after_collect}"
	);

	// Additional usage (4 build minutes = +40 minor units -> over = 70, delta =
	// 40) surfaces ONLY the uncollected 40 minor units with
	// `last_pulled_at` populated.
	super::billing::ship_after(&shop, b"solana-overage-2", 4 * 60).await;
	let delta_collectibles = app
		.call(
			"solana_collectible_subscriptions",
			json!({ "organization": org }),
			as_ops,
		)
		.await
		.expect(200)
		.json();
	let delta_items = delta_collectibles.as_array().unwrap();
	assert_eq!(delta_items.len(), 1, "{delta_collectibles}");
	assert_eq!(delta_items[0]["base_amount_atomic"], 0);
	assert_eq!(delta_items[0]["overage_amount_minor"], 40);
	assert_eq!(delta_items[0]["total_due_atomic"], 400);
	assert!(delta_items[0]["last_pulled_at"].is_string());

	// Push usage past the 100 minor-unit spend cap (+5 build minutes -> +50,
	// total over = 120 >= cap 100): pending overage stays safely clamped to
	// `cap - collected = 100 - 30 = 70`, `deploy` is refused, and sweep queues
	// `SuspendEnvironment` (`spend_cap_reached`).
	super::billing::ship_after(&shop, b"solana-overage-3", 5 * 60).await;
	let capped_collectibles = app
		.call(
			"solana_collectible_subscriptions",
			json!({ "organization": org }),
			as_ops,
		)
		.await
		.expect(200)
		.json();
	assert_eq!(capped_collectibles[0]["overage_amount_minor"], 70);

	let blocked_digest = shop.upload(b"blocked-by-cap").await;
	shop.deploy("production", &blocked_digest, json!({}))
		.await
		.refused(403, "spend_cap_reached");

	shop.sweep().await;
	let placement = Placement::query()
		.first(&app.system())
		.await
		.expect("placement")
		.expect("placement exists");
	assert_eq!(
		placement.suspended_reason.as_deref(),
		Some("spend_cap_reached")
	);
	let suspend_job = shop.cluster.take().await;
	assert_eq!(suspend_job["input"]["kind"], "suspend_environment");
	assert_eq!(suspend_job["input"]["reason"], "spend_cap_reached");
	assert_eq!(suspend_job["input"]["mode"], "sleep");
	shop.cluster
		.finish(
			&suspend_job,
			json!({ "kind": "suspend_environment", "result": "suspended" }),
		)
		.await
		.expect(200);

	// Raising the spend cap above current overage (200 > 120) allows sweep to
	// auto-resume the environment and exposes the full remaining overage (90).
	app.call(
		"set_spend_cap",
		json!({ "organization": org, "cap": 200 }),
		ana,
	)
	.await
	.expect(200);
	shop.sweep().await;
	let resumed_placement = Placement::query()
		.first(&app.system())
		.await
		.expect("placement")
		.expect("placement exists");
	assert_eq!(resumed_placement.suspended_reason, None);
	let resume_job = shop.cluster.take().await;
	assert_eq!(resume_job["input"]["kind"], "release");
	shop.cluster
		.finish(&resume_job, super::shipping::applied())
		.await
		.expect(200);

	let uncapped_collectibles = app
		.call(
			"solana_collectible_subscriptions",
			json!({ "organization": org }),
			as_ops,
		)
		.await
		.expect(200)
		.json();
	assert_eq!(uncapped_collectibles[0]["overage_amount_minor"], 90);
	let signature = leptoskit_db::base58::encode(&[59; 64]);
	let mut pending = json!({"organization_id":org_id,"quote_fingerprint":fingerprint(&uncapped_collectibles[0]),"attempt":{"billing_period":period,"tx_signature":signature,"blockhash":SolanaAddress::from_bytes([8;32]).to_string(),"amount_atomic":50,"overage_minor":5}});
	app.call("reserve_solana_collection", pending.clone(), as_ops)
		.await
		.expect(200);
	// A second collector recovers the already-landed signature without sending
	// another transfer.
	solana.seed_collection(
		&SolanaAddress::from_bytes([8; 32]).to_string(),
		subscriber,
		&signature,
		50,
	);
	let rotated = super::app_with(app.db.clone(), |config| {
		let mut payments = solana.config();
		payments.collection_rate = None;
		payments.mint = SolanaAddress::from_bytes([93; 32]);
		config.catalogue = Some(super::billing::catalogue());
		config.solana_payments = Some(payments);
	})
	.await;
	assert_eq!(
		rotated
			.control
			.sweep()
			.await
			.expect("rotated mint sweep")
			.subscriptions,
		0
	);
	is_on(&shop, "pro").await;
	assert_eq!(
		rotated
			.call(
				"solana_collectible_subscriptions",
				json!({"organization":org}),
				as_ops
			)
			.await
			.expect(200)
			.json(),
		json!([])
	);
	rotated
		.call(
			"reconcile_solana_collections",
			json!({"organization":org}),
			as_ops,
		)
		.await
		.expect(200);
	app.call(
		"reconcile_solana_collections",
		json!({"organization":org}),
		as_ops,
	)
	.await
	.expect(200);
	assert_eq!(audited(app, "billing.solana_collect").await, 2);
	solana.seed_subscription_with_pulled(subscriber, solana.amount * 2, 0, collected + 50);
	let outstanding = app
		.call(
			"solana_collectible_subscriptions",
			json!({"organization":org}),
			as_ops,
		)
		.await
		.expect(200)
		.json();
	assert_eq!(outstanding[0]["overage_amount_minor"], 85, "{outstanding}");
	assert_eq!(outstanding[0]["total_due_atomic"], 850);
	pending["attempt"]["tx_signature"] = json!(leptoskit_db::base58::encode(&[60; 64]));
	app.call("reserve_solana_collection", pending, as_ops)
		.await
		.refused(409, "stale_collection_quote");
}

/// A collection is quoted and reserved for Ana's organisation while it is
/// called by its first slug. Before the transfer is recorded, Ana's
/// organisation takes another slug and Bob's takes the one she gave up.
/// Reconciling and recording still settle the payment with Ana's
/// organisation, by the ID it was reserved for, and never with Bob's.
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn a_collection_records_to_its_organisation_after_the_slug_changes_hands(
	app: &App,
	solana: &SolanaTestCluster,
) {
	use leptoskit_auth::Organization;
	use leptoskit_cloud::solana::SolanaAddress;

	let ana = app.sign_in("ana-moves@example.com").await;
	let slug = app.personal(As::Session(&ana)).await;
	let bob = app.sign_in("bob-takes@example.com").await;
	let bob_slug = app.personal(As::Session(&bob)).await;
	let ops = super::shipping::operator(app).await;
	let as_ops = As::Session(&ops);
	let row = |slug: String| async move {
		Organization::query()
			.filter(|row| row.slug.eq(slug.as_str()))
			.one(&app.system())
			.await
			.expect("an organisation")
	};
	let ana_id = row(slug.clone()).await.id;
	let bob_id = row(bob_slug.clone()).await.id;

	let subscriber = SolanaAddress::from_bytes([72; 32]);
	solana.seed_subscription_with_pulled(subscriber, solana.amount * 2, 0, 0);
	app.call(
		"solana_subscription_verify",
		json!({ "organization": slug, "plan": "pro", "subscriber": subscriber.to_string() }),
		As::Session(&ana),
	)
	.await
	.expect(200);

	// The operator quotes Ana's organisation by its slug, and reserves the
	// transfer for the ID the quote names.
	let quotes = app
		.call(
			"solana_collectible_subscriptions",
			json!({ "organization": slug }),
			as_ops,
		)
		.await
		.expect(200)
		.json();
	let quote = &quotes[0];
	assert_eq!(quote["organization_id"], json!(ana_id.uuid()), "{quotes}");
	let amount = quote["base_amount_atomic"].as_u64().expect("a base amount");
	let fingerprint = serde_json::from_value::<
		leptoskit_cloud::operator::CollectibleSolanaSubscription,
	>(quote.clone())
	.expect("a quote")
	.fingerprint()
	.expect("a fingerprint");
	let period = quote["billing_period"].clone();
	let signature = leptoskit_db::base58::encode(&[73; 64]);
	let blockhash = SolanaAddress::from_bytes([7; 32]).to_string();
	app.call(
		"reserve_solana_collection",
		json!({
			"organization_id": ana_id.uuid(),
			"quote_fingerprint": fingerprint,
			"attempt": {
				"billing_period": period,
				"tx_signature": signature,
				"blockhash": blockhash,
				"amount_atomic": amount,
				"overage_minor": 0,
			},
		}),
		as_ops,
	)
	.await
	.expect(200);

	// The transfer lands. Meanwhile Ana's organisation gives up its slug,
	// and Bob's takes it.
	solana.seed_subscription_with_pulled(subscriber, solana.amount * 2, 0, amount);
	solana.seed_collection(&blockhash, subscriber, &signature, amount);
	let moved = row(slug.clone()).await;
	leptoskit_auth::organization_rows(&app.system())
		.rename(moved.id, "ana-moved", &moved.name)
		.await
		.expect("ana's new slug");
	let taker = row(bob_slug.clone()).await;
	leptoskit_auth::organization_rows(&app.system())
		.rename(taker.id, &slug, &taker.name)
		.await
		.expect("bob takes ana's old slug");

	// Reconciling finds the landed transfer and records it with Ana's
	// organisation.
	app.call("reconcile_solana_collections", json!({}), as_ops)
		.await
		.expect(200);
	let events = PaymentEvent::query()
		.filter(|event| event.kind.eq("solana.collection"))
		.all(&app.system())
		.await
		.expect("payment events");
	assert_eq!(events.len(), 1);
	assert_eq!(events[0].organization_id, Some(ana_id));

	// Recording it again by the reserved ID is a replay, named by Ana's
	// organisation's slug as it is now.
	let replay = app
		.call(
			"record_solana_collection",
			json!({
				"organization_id": ana_id.uuid(),
				"billing_period": period,
				"tx_signature": signature,
				"amount_atomic": amount,
			}),
			as_ops,
		)
		.await
		.expect(200)
		.json();
	assert_eq!(replay["recorded"], false, "{replay}");
	assert_eq!(replay["organization_id"], json!(ana_id.uuid()));
	assert_eq!(replay["organization_slug"], "ana-moved");

	// Bob's organisation, which now holds the slug the quote was made
	// under, can't claim the payment.
	app.call(
		"record_solana_collection",
		json!({
			"organization_id": bob_id.uuid(),
			"billing_period": period,
			"tx_signature": signature,
			"amount_atomic": amount,
		}),
		as_ops,
	)
	.await
	.refused(409, "collection_already_recorded");
	assert_eq!(
		PaymentEvent::query()
			.filter(|event| event.organization_id.eq(Some(bob_id)))
			.count(&app.system())
			.await
			.expect("bob's payment events"),
		0
	);
}
