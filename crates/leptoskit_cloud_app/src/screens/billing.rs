//! `/<org>/settings/billing`: the plan, the spend cap, and this month's
//! usage (`docs/agents/cloud-design.md` §14.4).
//!
//! What it shows comes from `billing::subscription`, `plans` and `usage`;
//! a plan changes through `checkout` and the payment provider's portal
//! through `portal`, each a page at the provider that the console links to.
//! The design's chart and forecast need a usage forecast, and its invoices
//! need `invoices`; neither exists (§20), so neither is drawn.

use leptoskit::auth::client::SignedTransaction;
use leptoskit::auth::client::WalletApp;
use leptoskit::native::Role;
use leptoskit::native::Tristate;
use leptoskit::native::SubmitLabel;
use leptoskit::prelude::*;
use leptoskit::query::MutateCallbacks;
use leptoskit::reactive::spawn_local;
use leptoskit_cloud::access::Permission;
use leptoskit_cloud::account::OrganizationSummary;
use leptoskit_cloud::billing::Checkout;
use leptoskit_cloud::billing::GrantedPlan;
use leptoskit_cloud::billing::PlanList;
use leptoskit_cloud::billing::Portal;
use leptoskit_cloud::billing::SetSpendCap;
use leptoskit_cloud::billing::SolanaSubscriptionCancelPrepare;
use leptoskit_cloud::billing::SolanaSubscriptionPrepare;
use leptoskit_cloud::billing::SolanaSubscriptionResumePrepare;
use leptoskit_cloud::billing::SolanaSubscriptionVerify;
use leptoskit_cloud::billing::SubscriptionStatus;
use leptoskit_cloud::billing::SubscriptionSummary;
use leptoskit_cloud::billing::UsageBill;
use leptoskit_cloud::billing::UsageCost;
use leptoskit_cloud::billing::UsageReport;
use leptoskit_cloud::solana::PreparedSolanaInstruction;
use leptoskit_cloud::solana::SolanaAddress;
use leptoskit_cloud::solana::assemble_legacy_transaction;
use leptoskit_cloud::solana::compile_legacy_message;

use crate::components::Kind;
use crate::components::Stamp;
use crate::components::StampSize;
use crate::components::Tone;
use crate::components::button;
use crate::components::field;
use crate::components::focus_ring;
use crate::components::link_button;
use crate::components::notice;
use crate::components::plain_button;
use crate::components::problem;
use crate::components::status_word;
use crate::console::Console;
use crate::console::Load;
use crate::console::auth_problem;
use crate::console::rpc_problem;
use crate::data::plan_name;
use crate::routes::Navigation;
use crate::routes::OrgBilling;
use crate::screens::account::date;
use crate::shell::current_organization;
use crate::style;

mod wallet;

/// Everything the billing page shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BillingPage {
	/// The organisations haven't loaded.
	Loading,
	/// The person's organisations didn't load.
	Failed(String),
	/// No organisation by this slug that the person can see.
	NotFound {
		/// The slug in the address.
		slug: String,
	},
	/// The person's role doesn't see billing: only the plan's name.
	NotAllowed {
		/// The organisation.
		organization: OrganizationSummary,
		/// Whether this cloud sells its plans, once known: where it
		/// doesn't, its operators grant them.
		sells: Option<bool>,
	},
	/// The organisation's billing.
	Billing(Box<Billing>),
}

/// Browser Solana wallet UI state for the billing page.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SolanaWalletUi {
	/// Browser Solana wallets detected via the Wallet Standard.
	pub wallets: Vec<WalletApp>,
	/// The currently selected browser Solana wallet name, if any.
	pub selected: Option<String>,
	/// Whether a 1-click browser-wallet Solana billing action is running.
	pub busy: bool,
	/// Live step status while a Solana wallet transaction runs.
	pub status: Option<String>,
	/// Polite completion notice after a Solana wallet transaction finishes.
	pub done: Option<String>,
	/// Why the last Solana wallet transaction failed.
	pub problem: Option<String>,
}

/// An organisation's billing, as an owner or billing member sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Billing {
	/// The organisation.
	pub organization: OrganizationSummary,
	/// Whether the person may change the plan and the cap.
	pub manage: bool,
	/// The plan and its subscription.
	pub subscription: Load<SubscriptionSummary>,
	/// The plans and prices.
	pub plans: Load<PlanList>,
	/// This month's usage.
	pub usage: Load<UsageReport>,
	/// The cap, as typed.
	pub cap: String,
	/// Whether the cap is being set.
	pub setting_cap: bool,
	/// Why setting the cap failed.
	pub cap_problem: Option<String>,
	/// A page at the payment provider, once asked for: checkout or portal.
	pub provider_link: Option<String>,
	/// Whether one is being asked for.
	pub opening: bool,
	/// Why asking failed.
	pub provider_problem: Option<String>,
	/// Browser Solana wallet selection and live transaction status.
	pub solana_wallet: SolanaWalletUi,
}

impl BillingPage {
	/// The page the console's state calls for on `route`.
	#[must_use]
	pub fn read(console: &Console, route: &OrgBilling) -> Self {
		match console.me() {
			Load::Loading => Self::Loading,
			Load::Failed(error) => Self::Failed(error),
			Load::Ready(me) => {
				let current = crate::routes::Route::OrgBilling(route.clone());
				let Some(organization) = current_organization(&current, &me) else {
					return Self::NotFound {
						slug: route.org.clone(),
					};
				};

				if !organization.role.allows(Permission::ViewBilling) {
					return Self::NotAllowed {
						organization: organization.clone(),
						sells: console.billing.plans.data().map(|plans| plans.sells),
					};
				}

				let billing = console.billing;
				// What was typed and asked for belongs to one organisation;
				// on any other, the page starts clean.
				let ours = billing.owner.get().as_deref() == Some(organization.slug.as_str());
				let link = billing
					.checkout
					.data()
					.or_else(|| billing.portal.data())
					.map(|link| link.url)
					.filter(|url| ours && url.starts_with("https://"));
				let wallets = console.transaction_wallet_apps.data().unwrap_or_default();
				let selected = billing
					.solana_wallet
					.get()
					.filter(|name| wallets.iter().any(|app| &app.name == name))
					.or_else(|| wallets.first().map(|app| app.name.clone()));

				Self::Billing(Box::new(Billing {
					organization: organization.clone(),
					manage: organization.role.allows(Permission::ManageBilling),
					subscription: Load::of(&billing.subscription, rpc_problem),
					plans: Load::of(&billing.plans, rpc_problem),
					usage: Load::of(&billing.usage, rpc_problem),
					cap: if ours {
						billing.cap.get()
					} else {
						String::new()
					},
					setting_cap: ours && billing.set_cap.is_pending(),
					cap_problem: billing
						.set_cap
						.error()
						.filter(|_| ours)
						.map(|error| rpc_problem(&error)),
					provider_link: link,
					opening: ours && (billing.checkout.is_pending() || billing.portal.is_pending()),
					provider_problem: billing
						.checkout
						.error()
						.or_else(|| billing.portal.error())
						.filter(|_| ours)
						.map(|error| rpc_problem(&error)),
					solana_wallet: SolanaWalletUi {
						wallets,
						selected,
						busy: ours && billing.solana_busy.get(),
						status: billing.solana_status.get().filter(|_| ours),
						done: billing.solana_done.get().filter(|_| ours),
						problem: billing.solana_problem.get().filter(|_| ours),
					},
				}))
			}
		}
	}
}

/// `/<org>/settings/billing`.
pub fn page(route: &OrgBilling, _navigation: &Navigation) -> Element {
	let console = Console::get();
	let page = BillingPage::read(&console, route);

	if matches!(page, BillingPage::NotFound { .. }) {
		super::respond_with(404);
	}

	view(&console, &page)
}

/// The page.
pub fn view(console: &Console, page: &BillingPage) -> Element {
	let console = *console;
	// The page names whose billing it is under its heading, as the
	// organisation's settings do.
	let named = |name: &str| {
		View()
			.class(style::PAGE_HEAD)
			.child(Heading(1, "Billing").class(style::PAGE_TITLE))
			.child(Text(format!("Plan and usage for {name}.")).class(style::SECONDARY))
	};
	let title = || Heading(1, "Billing").class(style::PAGE_TITLE);
	let body = match page {
		BillingPage::Loading => {
			vec![
				title(),
				super::loading("Loading billing", &["h-28 w-full", "h-48 w-full"]),
			]
		}
		BillingPage::Failed(error) => {
			let whoami = console.whoami;
			vec![
				title(),
				super::load_failed("your organisations", error, move || {
					drop(whoami.refetch());
				}),
			]
		}
		BillingPage::NotFound { slug } => vec![super::no_organization(slug)],
		BillingPage::NotAllowed { organization, sells } => {
			// Where the cloud sells no plan, its operators grant them, as
			// the plan's own terms already say: who changes the plan is
			// then nobody in the organisation.
			let who = if *sells == Some(false) {
				"Owners, admins and billing members see the usage.".to_owned()
			} else {
				"Owners, admins and billing members see the usage; owners and billing members \
				 change the plan."
					.to_owned()
			};
			// The plan card the first-run pages show, word for word, then
			// who sees the rest and where they're listed; as wide as one of
			// Billing's two cards, its note in the quiet ink Billing's own
			// plan notes take.
			let terms = crate::data::plan_terms(
				console.billing.plans.data().as_ref(),
				&organization.plan,
				None,
			)
			.for_operator(matches!(console.me(), Load::Ready(me) if me.operator));
			vec![
				View()
					.class("flex-col gap-1")
					.child(title())
					.child(
						Text(format!("The plan {} is on.", organization.name))
							.class(style::SECONDARY),
					),
				View()
					.class("flex-col xl:flex-row gap-4 w-full")
					.child(View().class("flex-col w-full xl:flex-1").child(
						crate::components::plan_terms_and(
					&terms,
					vec![
						Text(who).class(style::MUTED),
						// Who sees Billing is on the organisation's
						// Members tab, as every role-bound page says.
						crate::components::link(
							"See the members and their roles in Organisation settings →",
							format!("/{}/settings/organization", organization.slug),
						),
					],
				)))
					// The second column's room, left empty, so the card is
					// one of Billing's two.
					.child(View().class("hidden xl:flex xl:flex-1").aria_hidden(true)),
			]
		}
		BillingPage::Billing(billing) => {
			// A cloud that takes no payment bills nothing beyond the plan,
			// so a cap there would limit nothing: it's shown only if reached.
			let no_payment = matches!(
				&billing.subscription,
				Load::Ready(subscription)
					if !(subscription.payments || subscription.solana_payments)
			);
			let reached = matches!(
				&billing.usage,
				Load::Ready(UsageReport { cost: UsageCost::Bill(bill), .. }) if bill.cap_reached
			);
			vec![
				named(&billing.organization.name),
				View()
					// Side by side, the two columns end level.
					.class("flex-col xl:flex-row gap-4 w-full xl:items-stretch")
					.child(
						View()
							.class("flex-col gap-4 w-full xl:flex-1")
							.child(plan(&console, billing).class("xl:flex-1"))
							// Where nothing pays for more than the plan
							// includes, the cap stays at zero: no card to set it.
							.children(
								(!nothing_pays(billing) && (!no_payment || reached))
									.then(|| cap(&console, billing)),
							),
					)
					.child(
						View()
							.class("flex-col gap-4 w-full xl:flex-1")
							.child(receipt(&console, billing).class("xl:flex-1")),
					),
			]
		}
	};

	View()
		.class("flex-col gap-6 w-full")
		.test_id("billing")
		.children(body)
}

/// A billing card's heading: a small label over the card's headline, such
/// as the plan's name. It's heard as `words`, not spelled out.
fn eyebrow(words: &str) -> Element {
	Heading(2, words).class(style::GROUP_LABEL)
}

/// Whether nothing pays for usage beyond what the plan includes, as the
/// server decides it: a plan that costs nothing, or a grant no
/// subscription pays for. Its cap stays at zero, so there's none to set,
/// and once what it includes is used up, the plan is.
/// How a stop at the cap ends besides next month, as the server's
/// refusals and the stopped environment's card say it (one
/// [`PastTheCap`](leptoskit_cloud::billing::PastTheCap) for all three):
/// " or until …", or nothing while the console doesn't know whether this
/// cloud takes payment. Said to an operator, the grant is theirs to give.
fn way_on(billing: &Billing, operator: bool) -> String {
	use leptoskit_cloud::billing::PastTheCap;
	let Load::Ready(subscription) = &billing.subscription else {
		return String::new();
	};
	let org = &billing.organization.name;
	let free = matches!(
		&billing.plans,
		Load::Ready(plans) if plans
			.plans
			.iter()
			.any(|plan| plan.id == billing.organization.plan && plan.monthly == Some(0))
	);
	let sells = subscription.payments || subscription.solana_payments;
	match PastTheCap::of(sells, free, nothing_pays(billing)) {
		PastTheCap::CapRaised => " or until the cap is raised".to_owned(),
		PastTheCap::PaidPlan => format!(" or until {org} moves to a paid plan"),
		PastTheCap::Subscription => " or until a subscription pays for more".to_owned(),
		PastTheCap::OperatorsGrant if operator => {
			format!(" or until you or another operator grants {org} another plan")
		}
		PastTheCap::OperatorsGrant => {
			format!(" or until this cloud's operators grant {org} another plan")
		}
	}
}

fn nothing_pays(billing: &Billing) -> bool {
	let Load::Ready(plans) = &billing.plans else {
		return false;
	};
	let Some(plan) = plans
		.plans
		.iter()
		.find(|plan| plan.id == billing.organization.plan)
	else {
		return false;
	};
	let unbilled = matches!(
		&billing.subscription,
		Load::Ready(subscription)
			if subscription.grant.is_some()
				&& !subscription.status.is_some_and(SubscriptionStatus::keeps_plan)
	);
	plan.monthly == Some(0) || (unbilled && plan.monthly.is_some())
}

/// The plan card's heading.
fn plan_heading() -> Element {
	eyebrow("Plan")
}

/// The plan, its price, and the way to change it.
fn plan(console: &Console, billing: &Billing) -> Element {
	let console = *console;
	let card = View()
		.class(style::CARD)
		.role(Role::Region)
		.accessibility_label("Plan")
		.child(plan_heading());

	let subscription = match &billing.subscription {
		Load::Loading => return card.child(super::loading("Loading the plan", &["h-11 w-full"])),
		Load::Failed(error) => {
			let query = console.billing.subscription;
			return card.child(super::load_failed("the plan", error, move || {
				drop(query.refetch());
			}));
		}
		Load::Ready(subscription) => subscription,
	};
	let plans = match &billing.plans {
		Load::Ready(plans) => Some(plans),
		_ => None,
	};
	let offered = plans.and_then(|plans| {
		plans
			.plans
			.iter()
			.find(|plan| plan.id == subscription.plan)
			.map(|plan| (plans.currency.clone(), plan))
	});
	let pays = subscription
		.status
		.is_some_and(SubscriptionStatus::keeps_plan);
	// A grant names the plan at the top; its price would read as a charge.
	let mut lines = match &subscription.grant {
		Some(grant) => vec![granted(grant, pays)],
		// The plan is the card's headline, under its small heading, as
		// the month is the usage card's.
		None => vec![
			// Its price in the mono face money is set in.
			crate::components::figured(
				&plan_line(subscription, plans),
				style::CARD_HEADLINE,
				style::AMOUNT_HEADLINE,
			),
		],
	};

	// In the order the first-run plan card has (`components::plan_terms`):
	// what's included, what the plan allows, then what happens once it's
	// used up.
	let mut used_up_line = None;
	if let Some((Some(currency), offered)) = &offered
		&& offered.included_usage > 0
	{
		lines.push(crate::components::amount_line(
			&money(currency, offered.included_usage),
			"of usage included each month",
		));

		// What a free plan does once that's used, as the first-run pages
		// say it too. Once it is, the usage card says so instead.
		let used_up = matches!(
			&billing.usage,
			Load::Ready(UsageReport { cost: UsageCost::Bill(bill), .. }) if bill.cap_reached
		);
		if offered.monthly == Some(0) && subscription.grant.is_none() && !used_up {
			used_up_line = Some(Text(crate::data::USED_UP).class(style::SECONDARY));
		}
	}

	// What the plan allows, so the limits a stopped environment's card and
	// the refusals name are here to read.
	if let Some(allows) = offered
		.as_ref()
		.and_then(|(_, offered)| super::plan_allows(&offered.limits))
	{
		lines.push(crate::components::prose(&allows, style::SECONDARY));
	}
	lines.extend(used_up_line);

	if let Some((tone, sentence)) = standing(subscription, &crate::data::free_plan(plans)) {
		lines.push(status_word(tone, sentence));
	}

	let mut card = card.children(lines);

	if let Some(solana) = &subscription.solana {
		card = card.child(solana_details(solana));
	}

	let takes_payment = subscription.payments || subscription.solana_payments;
	if !takes_payment {
		// An operator is who that sentence sends people to: they get the way.
		let operator = matches!(console.me(), Load::Ready(me) if me.operator);
		return card
			.child(
				Text(if operator {
					format!(
						"This cloud doesn't take payment. As one of this cloud's operators, you can \
						 grant {} another plan.",
						billing.organization.name
					)
				} else {
					format!(
						"This cloud doesn't take payment. Its operators can grant {} another plan.",
						billing.organization.name
					)
				})
				.class(style::MUTED),
			)
			.children(operator.then(|| {
				grant_link(
					&console,
					&billing.organization,
					(
						format!("{}'s billing", billing.organization.name),
						format!("/{}/settings/billing", billing.organization.slug),
					),
				)
			}));
	}

	if !billing.manage {
		return card.child(Text("Owners and billing members change the plan.").class(style::MUTED));
	}

	let organization = billing.organization.slug.clone();
	let busy = billing.opening.then_some("Opening…");
	let is_solana =
		subscription.provider == Some(leptoskit_cloud::billing::BillingProvider::Solana);

	// On a grant nothing pays for, subscribing to the granted plan is how
	// someone stays on it once the grant ends.
	let unpaid_grant = subscription.grant.as_ref().filter(|_| !pays);

	if let Some(grant) = unpaid_grant {
		card = card.children(grant_ends(
			subscription,
			grant,
			&crate::data::free_plan(plans),
		));
	}

	let mut actions = Vec::new();
	if pays {
		if is_solana {
			if let Some(info) = &subscription.solana
				&& let Some(wallet) = billing.solana_wallet.selected.as_deref()
			{
				card = card.child(solana_manage_controls(
					&console,
					&billing.solana_wallet,
					&organization,
					wallet,
					info,
					subscription.cancel_at_period_end,
				));
			}

			let verb = if subscription.cancel_at_period_end {
				"resume"
			} else {
				"cancel"
			};
			card = card
				.child(Text("Or manage it on chain from your terminal:").class(style::SECONDARY))
				.child(
					crate::components::CommandLine {
						command: format!(
							"lk cloud billing solana {verb} --org {organization}{}",
							crate::commands::url_flag(&console.host())
						),
					}
					.build(console.copied),
				);
		} else if subscription.payments {
			actions.push(stripe_portal_button(&console, &organization, busy));
		}
	} else {
		if subscription.payments {
			actions.extend(stripe_checkout_buttons(
				&console,
				&organization,
				&subscription.plan,
				unpaid_grant,
				&subscription.sold,
				busy,
			));
		}

		if subscription.solana_payments && !subscription.solana_sold.is_empty() {
			card = card.child(solana_offer(
				&console,
				&billing.solana_wallet,
				&organization,
				// On a grant, the granted plan is offered too.
				if unpaid_grant.is_some() {
					""
				} else {
					&subscription.plan
				},
				subscription.payments,
				&subscription.solana_sold,
			));
		}
	}

	if !actions.is_empty() {
		card = card.child(
			View()
				.class("flex-row flex-wrap items-center gap-3")
				.children(actions),
		);
	}

	// There before it speaks, so it's announced when it does.
	card = card.child(notice(if billing.provider_link.is_some() {
		"The payment provider's page is ready. It works once, for a short while."
	} else {
		""
	}));

	if let Some(url) = &billing.provider_link {
		card = card
			.child(focus_ring(
				console.focus,
				"billing-provider",
				link_button(Kind::Primary, "Continue to payment ↗", url.clone()),
			));
	}

	card.children(billing.provider_problem.clone().map(problem))
}

/// For an operator, the way to give `name` (`slug`) another plan on a
/// cloud that takes no payment: Operator's grant form, opened with this
/// organisation in it and focus on its plan, the one thing left to choose.
pub(crate) fn grant_link(
	console: &Console,
	organization: &OrganizationSummary,
	back: (String, String),
) -> Element {
	let form = console.operator.grant_form;
	let notice = console.operator.grant_notice;
	let returning = console.operator.grant_back;
	let plan = console.operator.fields.grant_plan;
	let navigation = console.navigation();
	// The form keeps who sent it, so its notice names the organisation as
	// the link did and leads back.
	let from = crate::console::GrantFrom {
		slug: organization.slug.clone(),
		name: organization.name.clone(),
		plan: organization.plan.clone(),
		back,
	};
	crate::components::link(
		format!("Grant {} a plan in Operator →", organization.name),
		"/operator",
	)
	.on_press(move || {
		form.update(|form| {
			form.organization.clone_from(&from.slug);
			form.from = Some(from.clone());
		});
		notice.set(None);
		returning.set(None);
		navigation.navigate(crate::routes::Route::Operator);
		plan.request();
	})
}

/// Secondary button that opens the payment provider's customer portal.
fn stripe_portal_button(console: &Console, organization: &str, busy: Option<&str>) -> Element {
	let console = *console;
	let portal = console.billing.portal;
	let organization = organization.to_owned();
	focus_ring(
		console.focus,
		"billing-portal",
		plain_button(Kind::Secondary, "Payment and invoices", busy, move || {
			console.billing.checkout.reset();
			console.billing.owner.set(Some(organization.clone()));
			portal.mutate(Portal {
				organization: organization.clone(),
			});
		}),
	)
}

/// Buttons that start checkout for each paid plan different from the current
/// one. On a grant nothing pays for, the granted plan is offered too, first,
/// as "Subscribe to …": on a trial it's the page's main action.
fn stripe_checkout_buttons(
	console: &Console,
	organization: &str,
	current_plan: &str,
	grant: Option<&GrantedPlan>,
	sold: &[String],
	busy: Option<&str>,
) -> Vec<Element> {
	let console = *console;
	let granted = grant.map(|grant| grant.plan.as_str());
	let mut offered: Vec<&String> = sold
		.iter()
		.filter(|plan| plan.as_str() != current_plan || Some(plan.as_str()) == granted)
		.collect();
	offered.sort_by_key(|plan| Some(plan.as_str()) != granted);

	offered
		.into_iter()
		.map(|plan| {
			let checkout = console.billing.checkout;
			let organization = organization.to_owned();
			let plan_slug = plan.clone();
			let subscribe = Some(plan.as_str()) == granted;
			let (kind, label) = if subscribe {
				let kind = if grant.is_some_and(|grant| grant.trial) {
					Kind::Primary
				} else {
					Kind::Secondary
				};
				(kind, format!("Subscribe to {}", plan_name(plan)))
			} else {
				(Kind::Secondary, format!("Move to {}", plan_name(plan)))
			};
			focus_ring(
				console.focus,
				&format!("billing-checkout-{plan}"),
				button(kind, label, busy, move || {
					console.billing.portal.reset();
					console.billing.owner.set(Some(organization.clone()));
					checkout.mutate(Checkout {
						organization: organization.clone(),
						plan: plan_slug.clone(),
					});
				}),
			)
		})
		.collect()
}

/// What happens when a grant nothing pays for ends, and, when the granted
/// plan is sold, how to stay on it.
fn grant_ends(
	subscription: &SubscriptionSummary,
	grant: &GrantedPlan,
	free: &str,
) -> Option<Element> {
	let ends = grant.expires_at.as_ref()?;
	let what = if grant.trial { "trial" } else { "grant" };
	let sold = subscription.sold.contains(&grant.plan)
		|| subscription
			.solana_sold
			.iter()
			.any(|offer| offer.plan == grant.plan);
	let ends = format!(
		"When the {what} ends on {}, the organisation goes back to {free}.",
		date(ends)
	);
	let sentence = if sold {
		format!(
			"{ends} To stay on {}, subscribe now; the subscription is charged from today.",
			plan_name(&grant.plan)
		)
	} else {
		ends
	};

	Some(Text(sentence).class(style::SECONDARY))
}

/// The top of the plan card on a grant: the plan, "Trial" when it's the
/// trial, when it ends, and what it means for what's charged.
fn granted(grant: &GrantedPlan, pays: bool) -> Element {
	let name = plan_name(&grant.plan);
	let until = grant.expires_at.as_ref().map_or_else(
		|| "Until it is taken away".to_owned(),
		|ends| format!("Until {}", date(ends)),
	);
	let mut well = View()
		.class(style::WELL)
		.class("flex-col gap-1.5 w-full")
		.role(Role::Group)
		.accessibility_label("Granted plan")
		.test_id("billing-grant")
		.child(Text("Granted").class(style::GROUP_LABEL).aria_hidden(true))
		.child(
			View()
				.class("flex-row flex-wrap items-center gap-3")
				.child(Text(name.clone()).class(style::BODY))
				.children(grant.trial.then(|| {
					Stamp {
						words: "Trial".to_owned(),
						label: "Trial".to_owned(),
						tone: Tone::Info,
						seed: grant.plan.clone(),
						size: StampSize::Line,
					}
					.build()
				})),
		)
		.child(Text(until).class(style::SECONDARY));

	if pays {
		well = well.child(
			Text(
				"The subscription is still charged its price each month. No usage beyond the plan \
				 is billed for a month with a grant in it.",
			)
			.class(style::SECONDARY),
		);
	} else if grant.unbilled {
		well = well.child(
			Text(format!(
				"Usage stops at what {name} includes, and nothing is charged."
			))
			.class(style::SECONDARY),
		);
	}

	well
}

/// On-chain Solana subscription metadata displayed on the plan card.
fn solana_details(solana: &leptoskit_cloud::billing::SolanaSubscriptionInfo) -> Element {
	let rail = if solana.cluster.is_empty() {
		"Paid with Solana Subscriptions".to_owned()
	} else {
		format!("Paid with Solana Subscriptions ({})", solana.cluster)
	};
	// A label in the sketch face beside its address in mono, as facts are
	// set; an address breaks anywhere rather than run off a phone.
	let fact = |label: &str, value: &str| {
		View()
			.role(Role::ListItem)
			.class("flex-row items-start gap-3")
			.test_id("pair")
			.child(Text(label.to_owned()).class(style::LABEL).class("w-24 shrink-0"))
			.child(
				Text(value.to_owned())
					.class(style::FIGURE)
					.class("flex-1 min-w-0")
					.test_id("address"),
			)
	};
	View()
		.class("flex-col gap-1 pt-2")
		.child(Text(rail).class(style::SECONDARY))
		.child(
			View()
				.class("flex-col gap-1")
				.role(Role::List)
				.accessibility_label("Solana accounts")
				.child(fact("Subscriber", &solana.subscriber))
				.child(fact("Delegation", &solana.delegation_pda)),
		)
}

/// Radio selector when more than one browser Solana wallet is available.
fn solana_wallet_selector(
	console: &Console,
	wallets: &[WalletApp],
	selected: &str,
	busy: bool,
) -> Element {
	let console = *console;
	let names: Vec<String> = wallets.iter().map(|app| app.name.clone()).collect();
	let current = names.iter().position(|name| name == selected);
	let focus = FocusRequest::new();
	View()
		.class("flex-row flex-wrap gap-2")
		.role(Role::RadioGroup)
		.accessibility_label("Solana wallet")
		// One Tab stop; the arrow keys move between wallets and choose.
		.on_key({
			let names = names.clone();
			move |key| {
				if !busy
					&& let Some(next) = crate::components::radio_step(key, current, names.len())
				{
					console.billing.solana_wallet.set(Some(names[next].clone()));
					focus.request();
					return EventOutcome::Handled;
				}

				EventOutcome::Unhandled
			}
		})
		.children(wallets.iter().enumerate().map(|(idx, app)| {
			let is_selected = app.name == selected;
			let name = app.name.clone();
			let id = format!("billing-solana-wallet-{idx}");
			let mut choice = Pressable(name.clone())
				.role(Role::Radio)
				.tab_index(if current.unwrap_or(0) == idx { 0 } else { -1 })
				// Busy, it keeps focus and ignores presses.
				.aria_busy(busy)
				.aria_checked(if is_selected {
					Tristate::True
				} else {
					Tristate::False
				})
				.class(if is_selected {
					style::CHOICE_SELECTED
				} else {
					style::CHOICE
				})
				.on_press({
					let name = name.clone();
					move || {
						if !busy {
							console.billing.solana_wallet.set(Some(name.clone()));
						}
					}
				})
				.child(crate::components::choice_mark(is_selected))
				.child(Text(name));

			if is_selected {
				choice = choice.focus_on(focus);
			}

			focus_ring(console.focus, &id, choice)
		}))
}

/// 1-click Cancel / Resume controls for an active Solana subscription when a
/// browser wallet is detected.
fn solana_manage_controls(
	console: &Console,
	wallet_ui: &SolanaWalletUi,
	organization: &str,
	wallet: &str,
	info: &leptoskit_cloud::billing::SolanaSubscriptionInfo,
	cancel_at_period_end: bool,
) -> Element {
	let console = *console;
	let (label, kind) = if cancel_at_period_end {
		("Resume on Solana", Kind::Secondary)
	} else {
		("Cancel on Solana", Kind::Danger)
	};
	let busy_label = wallet_ui
		.busy
		.then(|| wallet_ui.status.as_deref().unwrap_or("Working…"));
	let action = {
		let organization = organization.to_owned();
		let wallet = wallet.to_owned();
		let info = info.clone();
		move || {
			run_solana_manage(
				&console,
				organization.clone(),
				cancel_at_period_end,
				wallet.clone(),
				info.clone(),
			);
		}
	};

	View()
		.class("flex-col gap-2 pt-2")
		.children(
			(wallet_ui.wallets.len() > 1).then(|| {
				solana_wallet_selector(&console, &wallet_ui.wallets, wallet, wallet_ui.busy)
			}),
		)
		.child(focus_ring(
			console.focus,
			"billing-solana-manage",
			plain_button(kind, label, busy_label, action),
		))
		.child(notice(wallet_ui.status.clone().unwrap_or_default()))
		.child(notice(wallet_ui.done.clone().unwrap_or_default()))
		.children(wallet_ui.problem.clone().map(problem))
}

/// Available Solana Subscriptions plans, 1-click browser-wallet subscribe
/// buttons when wallets are detected, and CLI onboarding command fallback.
fn solana_offer(
	console: &Console,
	wallet_ui: &SolanaWalletUi,
	organization: &str,
	current_plan: &str,
	stripe_enabled: bool,
	plans: &[leptoskit_cloud::billing::SolanaPlanInfo],
) -> Element {
	let console = *console;
	let offered: Vec<&leptoskit_cloud::billing::SolanaPlanInfo> = plans
		.iter()
		.filter(|entry| entry.plan != current_plan)
		.collect();
	let first = offered.first().map_or("pro", |entry| entry.plan.as_str());
	let labels = offered
		.iter()
		.map(|entry| format!("{} ({}h)", plan_name(&entry.plan), entry.period_hours))
		.collect::<Vec<_>>()
		.join(", ");

	let mut container = View().class("flex-col gap-2 pt-2");

	if !offered.is_empty()
		&& let Some(wallet) = wallet_ui.selected.as_deref()
	{
		if wallet_ui.wallets.len() > 1 {
			container = container.child(solana_wallet_selector(
				&console,
				&wallet_ui.wallets,
				wallet,
				wallet_ui.busy,
			));
		}

		let busy_label = wallet_ui
			.busy
			.then(|| wallet_ui.status.as_deref().unwrap_or("Working…"));
		let kind = if stripe_enabled {
			Kind::Secondary
		} else {
			Kind::Primary
		};
		let multiple_plans = offered.len() > 1;
		let wallet_buttons: Vec<Element> = offered
			.iter()
			.map(|entry| {
				let label = if multiple_plans {
					format!("Pay for {} with {wallet} (Solana)", plan_name(&entry.plan))
				} else {
					format!("Pay with {wallet} (Solana)")
				};
				let org = organization.to_owned();
				let offer = (*entry).clone();
				let wallet_name = wallet.to_owned();
				let control = button(kind, label, busy_label, move || {
					run_solana_subscribe(&console, org.clone(), offer.clone(), wallet_name.clone());
				});
				focus_ring(
					console.focus,
					&format!("billing-solana-pay-{}", entry.plan),
					control,
				)
			})
			.collect();

		container = container
			.child(
				View()
					.class("flex-row flex-wrap items-center gap-3")
					.children(wallet_buttons),
			)
			.child(notice(wallet_ui.status.clone().unwrap_or_default()))
			.child(notice(wallet_ui.done.clone().unwrap_or_default()))
			.children(wallet_ui.problem.clone().map(problem));
	}

	container
		.child(
			Text(format!(
				"Or pay on chain with Solana Subscriptions: {labels}"
			))
			.class(style::SECONDARY),
		)
		.child(
			crate::components::CommandLine {
				command: format!(
					"lk cloud billing solana prepare --plan {first} --wallet <pubkey> --org \
					 {organization}{}",
					crate::commands::url_flag(&console.host())
				),
			}
			.build(console.copied),
		)
}

/// Compiles prepared Solana instructions into raw unsigned wire-format legacy
/// transaction bytes suitable for Wallet Standard
/// `solana:signAndSendTransaction` or `solana:signTransaction`.
fn compile_unsigned_legacy_tx(
	payer: &leptoskit::db::Pubkey,
	recent_blockhash: &str,
	instructions: &[PreparedSolanaInstruction],
) -> Result<Vec<u8>, String> {
	let payer = SolanaAddress::from(payer);
	let compiled = compile_legacy_message(&payer, recent_blockhash, instructions)
		.map_err(|error| format!("Couldn't build the Solana transaction: {error}."))?;
	if compiled.signer_pubkeys.as_slice() != [payer] {
		return Err("This transaction requires a different wallet signer.".to_owned());
	}
	assemble_legacy_transaction(&[[0u8; 64]], &compiled.message_bytes)
		.map_err(|error| format!("Couldn't encode the Solana transaction: {error}."))
}

/// Signs and broadcasts a Solana transaction through the chosen browser wallet,
/// falling back to JSON-RPC `sendTransaction` when the wallet only exposes
/// `solana:signTransaction`.
async fn sign_and_broadcast_solana_tx(
	console: &Console,
	wallet: &str,
	account: &leptoskit::db::Pubkey,
	cluster: &str,
	rpc_url: &str,
	tx_bytes: &[u8],
) -> Result<String, String> {
	let chain = leptoskit::auth::client::solana_chain_id(cluster);
	console
		.billing
		.solana_status
		.set(Some(format!("Approve in {wallet}…")));

	match leptoskit::auth::client::sign_and_send_solana_transaction(
		wallet, account, tx_bytes, &chain,
	)
	.await
	{
		Ok(SignedTransaction::Sent { signature }) => Ok(signature),
		Ok(SignedTransaction::Signed { transaction }) => {
			console
				.billing
				.solana_status
				.set(Some("Sending transaction…".to_owned()));
			leptoskit::auth::client::broadcast_signed_solana_transaction(rpc_url, &transaction)
				.await
				.map_err(|error| auth_problem(&error))
		}
		Err(error) => Err(auth_problem(&error)),
	}
}

/// Runs the 1-click browser-wallet Solana subscribe flow:
/// connect -> prepare -> compile -> sign & send -> verify -> refresh queries.
fn run_solana_subscribe(
	console: &Console,
	organization: String,
	offer: leptoskit_cloud::billing::SolanaPlanInfo,
	wallet: String,
) {
	let plan = offer.plan.clone();
	let console = *console;
	let billing = console.billing;
	if billing.solana_busy.get_untracked() {
		return;
	}

	billing.owner.set(Some(organization.clone()));
	billing.solana_busy.set(true);
	billing.solana_problem.set(None);
	billing.solana_done.set(None);
	billing
		.solana_status
		.set(Some("Connecting wallet…".to_owned()));

	spawn_local(async move {
		let outcome: Result<(), String> = async {
			let pubkey = leptoskit::auth::client::connect_wallet(&wallet)
				.await
				.map_err(|error| auth_problem(&error))?;
			let subscriber = pubkey.to_string();

			billing
				.solana_status
				.set(Some("Preparing transaction…".to_owned()));
			let prepared = leptoskit::rpc::client::call(SolanaSubscriptionPrepare {
				organization: organization.clone(),
				plan: plan.clone(),
				subscriber: subscriber.clone(),
				payer: None,
			})
			.await
			.map_err(|error| rpc_problem(&error))?;

			if !wallet::matches_offer(&SolanaAddress::from(&pubkey), &offer, &prepared) {
				return Err("The prepared payment differs from the selected plan.".to_owned());
			}
			let tx_bytes = compile_unsigned_legacy_tx(
				&pubkey,
				&prepared.recent_blockhash,
				&prepared.instructions,
			)?;
			let signature = sign_and_broadcast_solana_tx(
				&console,
				&wallet,
				&pubkey,
				&prepared.cluster,
				&prepared.rpc_url,
				&tx_bytes,
			)
			.await?;

			billing
				.solana_status
				.set(Some("Verifying on Solana…".to_owned()));
			leptoskit::rpc::client::call(SolanaSubscriptionVerify {
				organization: organization.clone(),
				plan: plan.clone(),
				subscriber,
				tx_signature: Some(signature),
			})
			.await
			.map_err(|error| rpc_problem(&error))?;

			Ok(())
		}
		.await;

		match outcome {
			Ok(()) => {
				billing.solana_done.set(Some(format!(
					"Subscribed to {} on Solana.",
					plan_name(&plan)
				)));
				drop(billing.subscription.refetch());
				drop(billing.usage.refetch());
				drop(console.whoami.refetch());
				drop(console.organizations.refetch());
			}
			Err(message) => {
				billing.solana_problem.set(Some(message));
			}
		}

		billing.solana_status.set(None);
		billing.solana_busy.set(false);
	});
}

/// Runs the 1-click browser-wallet Solana cancel or resume flow:
/// connect -> prepare cancel/resume -> compile -> sign & send -> refresh
/// queries.
fn run_solana_manage(
	console: &Console,
	organization: String,
	resume: bool,
	wallet: String,
	info: leptoskit_cloud::billing::SolanaSubscriptionInfo,
) {
	let console = *console;
	let billing = console.billing;
	if billing.solana_busy.get_untracked() {
		return;
	}

	billing.owner.set(Some(organization.clone()));
	billing.solana_busy.set(true);
	billing.solana_problem.set(None);
	billing.solana_done.set(None);
	billing
		.solana_status
		.set(Some("Connecting wallet…".to_owned()));

	spawn_local(async move {
		let outcome: Result<(), String> = async {
			let pubkey = leptoskit::auth::client::connect_wallet(&wallet)
				.await
				.map_err(|error| auth_problem(&error))?;

			billing
				.solana_status
				.set(Some("Preparing transaction…".to_owned()));
			let prepared = if resume {
				leptoskit::rpc::client::call(SolanaSubscriptionResumePrepare {
					organization: organization.clone(),
				})
				.await
				.map_err(|error| rpc_problem(&error))?
			} else {
				leptoskit::rpc::client::call(SolanaSubscriptionCancelPrepare {
					organization: organization.clone(),
				})
				.await
				.map_err(|error| rpc_problem(&error))?
			};

			let tx_bytes = compile_unsigned_legacy_tx(
				&pubkey,
				&prepared.recent_blockhash,
				&prepared.instructions,
			)?;
			if !wallet::matches_subscription(
				&SolanaAddress::from(&pubkey),
				&info,
				&prepared,
				resume,
			) {
				return Err(
					"The prepared action differs from the selected subscription or wallet."
						.to_owned(),
				);
			}
			let _signature = sign_and_broadcast_solana_tx(
				&console,
				&wallet,
				&pubkey,
				&prepared.cluster,
				&prepared.rpc_url,
				&tx_bytes,
			)
			.await?;

			Ok(())
		}
		.await;

		match outcome {
			Ok(()) => {
				billing.solana_done.set(Some(
					if resume {
						"Resumption submitted on Solana."
					} else {
						"Cancellation submitted on Solana."
					}
					.to_owned(),
				));
				drop(billing.subscription.refetch());
				drop(billing.usage.refetch());
				drop(console.whoami.refetch());
			}
			Err(message) => {
				billing.solana_problem.set(Some(message));
			}
		}

		billing.solana_status.set(None);
		billing.solana_busy.set(false);
	});
}

/// "Pro, $20.00 a month", or the name alone when nothing says its price.
fn plan_line(subscription: &SubscriptionSummary, plans: Option<&PlanList>) -> String {
	let name = plan_name(&subscription.plan);
	let Some(plans) = plans else {
		return name;
	};
	let Some(offered) = plans.plans.iter().find(|plan| plan.id == subscription.plan) else {
		return name;
	};

	match (&plans.currency, offered.monthly) {
		(Some(_), Some(0)) => format!("{}, free", offered.name),
		(Some(currency), Some(monthly)) => {
			format!("{}, {} a month", offered.name, money(currency, monthly))
		}
		(_, None) => format!("{}, priced by agreement", offered.name),
		(None, Some(_)) => offered.name.clone(),
	}
}

/// What the subscription's status means for the organisation, when it isn't
/// simply running.
fn standing(subscription: &SubscriptionSummary, free: &str) -> Option<(Tone, String)> {
	let ends = subscription.period_end.as_ref().map(date);
	match subscription.status? {
		SubscriptionStatus::Active | SubscriptionStatus::Trialing
			if subscription.cancel_at_period_end =>
		{
			Some((
				Tone::Warn,
				ends.map_or_else(
					|| "Ends at the end of this period".to_owned(),
					|ends| format!("Ends on {ends}"),
				),
			))
		}
		SubscriptionStatus::Active => None,
		SubscriptionStatus::Trialing => Some((
			Tone::Info,
			ends.map_or_else(
				|| "On trial".to_owned(),
				|ends| format!("On trial until {ends}"),
			),
		)),
		SubscriptionStatus::PastDue => {
			let message = if subscription.provider
				== Some(leptoskit_cloud::billing::BillingProvider::Solana)
			{
				"Token delegation needs attention on chain".to_owned()
			} else {
				"A payment didn't go through; the provider is trying again".to_owned()
			};
			Some((Tone::Bad, message))
		}
		SubscriptionStatus::Incomplete => {
			Some((Tone::Warn, "Waiting for the first payment".to_owned()))
		}
		SubscriptionStatus::IncompleteExpired
		| SubscriptionStatus::Canceled
		| SubscriptionStatus::Unpaid
		| SubscriptionStatus::Paused => Some((
			Tone::Info,
			format!("The subscription is over; the organisation is on {free}"),
		)),
		SubscriptionStatus::Unknown => Some((
			Tone::Warn,
			"The provider reports a status this console doesn't know".to_owned(),
		)),
	}
}

/// The spend cap, and the form that changes it.
fn cap(console: &Console, billing: &Billing) -> Element {
	let console = *console;
	let card = View()
		.class(style::CARD)
		.role(Role::Region)
		.accessibility_label("Spend cap")
		.child(Heading(2, "Spend cap").class(style::CARD_TITLE));
	let (bill, period) = match &billing.usage {
		Load::Loading => return card.child(super::loading("Loading the cap", &["h-11 w-full"])),
		Load::Failed(error) => {
			let query = console.billing.usage;
			return card.child(super::load_failed("the cap", error, move || {
				drop(query.refetch());
			}));
		}
		Load::Ready(UsageReport {
			cost: UsageCost::Unpriced { .. },
			..
		}) => {
			return card.child(
				Text("This cloud has no prices for the plan, so a cap would limit nothing.")
					.class(style::SECONDARY),
			);
		}
		Load::Ready(UsageReport {
			cost: UsageCost::Bill(bill),
			period,
			..
		}) => (bill, period),
	};
	let mut card = card.child(crate::components::figured(
		&cap_line(bill),
		style::BODY,
		style::AMOUNT,
	));

	if bill.cap_reached {
		// The name, tone, date and way on the stopped environment's card
		// and the server's refusal use.
		let until = crate::data::next_month(period);
		card = card.child(crate::components::status_said(
			Tone::Bad,
			"Spend cap reached:",
			&format!(
				"nothing new ships, and {}'s environments stay stopped until {until}{}. Their \
				 data, domains and secrets are kept.",
				billing.organization.name,
				way_on(billing, matches!(console.me(), Load::Ready(me) if me.operator))
			),
		));
	}

	if !billing.manage {
		return card.child(Text("Owners and billing members change the cap.").class(style::MUTED));
	}

	let state = console.billing;
	let typing = console.typing;
	let input = TextInput()
		.submit_label(SubmitLabel::Go)
		.value(billing.cap.clone())
		.autocomplete("off")
		.keyboard(leptoskit::native::Keyboard::Decimal)
		.on_change({
			let organization = billing.organization.slug.clone();
			move |text: &str| {
				if state.owner.get_untracked().as_deref() != Some(organization.as_str()) {
					state.set_cap.reset();
					state.checkout.reset();
					state.portal.reset();
					state.owner.set(Some(organization.clone()));
				}
				state.cap.set(text.to_owned());
				state.cap_tried.set(false);
			}
		})
		.on(NativeEventSlot::Focus, move |_| {
			typing.set(true);
			EventOutcome::Unhandled
		})
		.on(NativeEventSlot::Blur, move |_| {
			typing.set(false);
			EventOutcome::Unhandled
		});
	let typed = parse_major(&billing.cap, &bill.currency);
	let empty = billing.cap.trim().is_empty();
	// Set stays pressable: pressed with nothing typed, the field says what
	// it needs rather than the button going grey.
	let typed_problem = if empty {
		state.cap_tried.get().then(|| {
			format!(
				"Type the cap first, in {}, such as 50.",
				bill.currency.to_uppercase()
			)
		})
	} else {
		// Said once Set is pressed, never mid-amount ("12." on the way to
		// "12.50").
		(typed.is_none() && state.cap_tried.get()).then(|| {
			format!(
				"Type an amount in {}, such as 50.",
				bill.currency.to_uppercase()
			)
		})
	};
	let preview = typed.map(|cap| format!("The cap will be {}.", money(&bill.currency, cap)));
	let organization = billing.organization.slug.clone();
	let busy = billing.setting_cap.then_some("Saving…");
	let set_cap = {
		let organization = organization.clone();
		move || {
			if typed.is_none() {
				state.cap_tried.set(true);
			}
			if let Some(cap) = typed {
				state.owner.set(Some(organization.clone()));
				state.set_cap.mutate_with(
					SetSpendCap {
						organization: organization.clone(),
						cap: Some(cap),
					},
					MutateCallbacks::new().on_success(move |_| state.cap.set(String::new())),
				);
			}
		}
	};
	// Enter in the field sets the cap, as the keyboard's Go says.
	let input = input.on_key({
		let set_cap = set_cap.clone();
		move |key| {
			if key.is("Enter", false, false, false) {
				set_cap();
				return EventOutcome::Handled;
			}

			EventOutcome::Unhandled
		}
	});
	let set = plain_button(Kind::Secondary, "Set cap", busy, set_cap);

	let mut actions = vec![focus_ring(console.focus, "billing-cap-set", set)];

	if bill.own_spend_cap {
		actions.push(focus_ring(
			console.focus,
			"billing-cap-plan",
			plain_button(Kind::Quiet, "Use the plan's cap", busy, move || {
				state.owner.set(Some(organization.clone()));
				state.set_cap.mutate(SetSpendCap {
					organization: organization.clone(),
					cap: None,
				});
			}),
		));
	}

	card.child(field(
		"billing-cap",
		&format!("New cap, in {}", bill.currency.to_uppercase()),
		input,
		typed_problem.as_deref(),
	))
	.children(
		preview.map(|preview| {
			crate::components::figured(&preview, style::SECONDARY, style::AMOUNT)
		}),
	)
	.child(
		View()
			.class("flex-row flex-wrap items-center gap-3")
			.children(actions),
	)
	.children(billing.cap_problem.clone().map(problem))
}

/// "Usage beyond the plan stops at $50.00 a month, the plan's cap.", or
/// that there is none.
fn cap_line(bill: &UsageBill) -> String {
	let whose = if bill.own_spend_cap {
		"a cap you set"
	} else {
		"the plan's cap"
	};

	match bill.spend_cap {
		None => "No cap: usage beyond the plan is billed as it comes.".to_owned(),
		Some(0) => format!(
			"Nothing is billed beyond what the plan includes: {whose} is {}.",
			money(&bill.currency, 0)
		),
		Some(cap) => {
			format!(
				"Usage beyond the plan stops at {} a month, {whose}.",
				money(&bill.currency, cap),
			)
		}
	}
}

/// This month's usage as a receipt: one line per meter, then the totals.
fn receipt(console: &Console, billing: &Billing) -> Element {
	let console = *console;
	let card = View()
		.class(style::CARD)
		.role(Role::Region)
		.accessibility_label("Usage");
	let report = match &billing.usage {
		Load::Loading => {
			return card
				.child(eyebrow("Usage"))
				.child(Text("This month so far").class(style::CARD_HEADLINE))
				.child(super::loading("Loading usage", &["h-48 w-full"]));
		}
		Load::Failed(error) => {
			let query = console.billing.usage;
			return card
				.child(eyebrow("Usage"))
				.child(Text("This month so far").class(style::CARD_HEADLINE))
				.child(super::load_failed("this month's usage", error, move || {
					drop(query.refetch());
				}));
		}
		Load::Ready(report) => report,
	};
	let heading = format!("{} so far", month(&report.period));
	let card = card
		.child(eyebrow("Usage"))
		.child(Text(heading).class(style::CARD_HEADLINE));

	match &report.cost {
		UsageCost::Unpriced { reason } => card
			.child(Text(format!("Usage isn't priced here: {reason}")).class(style::SECONDARY))
			.child(rows(
				report
					.quantities
					.iter()
					.map(|quantity| {
						let (name, amount) = meter_words(&quantity.meter, quantity.quantity, 0);
						(name, amount, String::new())
					})
					.collect(),
				"Usage by meter",
				None,
			)),
		UsageCost::Bill(bill) => {
			let currency = &bill.currency;
			let mut lines: Vec<(String, String, String)> = bill
				.lines
				.iter()
				.map(|line| {
					let (name, quantity) = meter_words(&line.meter, line.quantity, line.allowance);
					(name, quantity, money(currency, line.amount))
				})
				.collect();
			// With nothing used, a sentence says so rather than a row of
			// noughts that reads like another meter.
			let unused = bill.lines.is_empty();
			if !unused {
				lines.push(("All usage".to_owned(), String::new(), money(currency, bill.usage)));
			}

			if bill.included > 0 {
				lines.push((
					"Included in the plan".to_owned(),
					String::new(),
					format!("–{}", money(currency, bill.included)),
				));
			}

			// What's left of what the plan includes: on a free plan, how far
			// it is to everything stopping.
			let included = match &billing.plans {
				Load::Ready(plans) => plans
					.plans
					.iter()
					.find(|plan| plan.id == billing.organization.plan)
					.map_or(0, |plan| plan.included_usage),
				_ => 0,
			};
			// Once it's all used, where nothing pays for more, the
			// environments stop: the state the stopped environment's card
			// shows, as the plan card says.
			let free = nothing_pays(billing);
			let used_up = free
				&& included > 0
				&& !bill.lines.is_empty()
				&& included.saturating_sub(bill.included) == 0;
			// Used up, the state leads the card, under its month, so a phone
			// reads why before the rows; otherwise what's left follows the
			// total.
			let lead = used_up.then(|| {
				crate::components::status_said(
					Tone::Bad,
					&format!("{} is used up:", plan_name(&billing.organization.plan)),
					&format!(
						"nothing new ships, and {}'s environments stay stopped until {}{}. Their \
						 data, domains and secrets are kept.",
						billing.organization.name,
						crate::data::next_month(&report.period),
						way_on(billing, matches!(console.me(), Load::Ready(me) if me.operator))
					),
				)
			});
			let left = (included > 0 && !bill.lines.is_empty() && !used_up).then(|| {
				let remaining = included.saturating_sub(bill.included);
				if remaining > 0 {
					crate::components::figured(
						&format!(
							"{} of the {} included is used; {} is left this month.",
							money(currency, bill.included.min(included)),
							money(currency, included),
							money(currency, remaining),
						),
						style::SECONDARY,
						style::AMOUNT,
					)
				} else {
					Text("All that the plan includes is used; the rest of this month's usage is billed.")
						.class(style::SECONDARY)
				}
			});

			// A free plan's price is no line of its own.
			if let Some(plan) = bill.plan_price.filter(|price| *price > 0) {
				lines.push((
					format!("{} plan", plan_name(&billing.organization.plan)),
					String::new(),
					money(currency, plan),
				));
			}

			// What was used past what's charged for (past a cap, or past
			// what a plan nothing pays for includes) is a row of its own, so
			// the column adds up to the total.
			let charged = i128::from(bill.usage) - i128::from(bill.included)
				+ i128::from(bill.plan_price.unwrap_or(0));
			let beyond = u64::try_from(charged - i128::from(bill.total)).unwrap_or(0);
			if beyond > 0 && !unused {
				lines.push((
					if free {
						format!(
							"Beyond what {} includes, not charged",
							plan_name(&billing.organization.plan)
						)
					} else {
						"Beyond the cap, not charged".to_owned()
					},
					String::new(),
					format!("–{}", money(currency, beyond)),
				));
			}

			// Nothing to add up, nothing to total: the sentence says it.
			let nothing = lines.is_empty() && bill.total == 0;
			let mut card = card
				.children(lead)
				.children(unused.then(|| {
					// The card's own gap, so its lines sit level with the plan's.
					View()
						.class("flex-col gap-3")
						.child(Text("Nothing used yet this month.").class(style::SECONDARY))
						.child(
							Text(
								"Counted once an app runs: compute while it's up, database and \
								 file storage, data sent out, build minutes, custom domains and \
								 push notifications. Each is listed here with its price as it's \
								 used.",
							)
							.class(style::MUTED),
						)
				}))
				// "All usage" follows the meters: a subtotal, set off by
				// an ink rule above it.
				.children((!lines.is_empty()).then(|| {
					rows(lines, "This month's charges", (!unused).then_some(bill.lines.len()))
				}))
				.children((!nothing).then(|| total("Total so far", money(currency, bill.total))))
				.children(left);

			if !bill.unpriced.is_empty() {
				card = card.child(
					crate::components::prose(&format!(
						"No price yet for {}: counted, and not charged.",
						and_list(
							&bill
								.unpriced
								.iter()
								.map(|code| lower_first(&meter_words(code, 0, 0).0))
								.collect::<Vec<_>>()
						)
					), style::MUTED),
				);
			}

			card
		}
	}
}

/// A table of label, quantity and amount, the amounts in a right-aligned
/// column of figures. A hairline parts the rows, and a 1px ink rule sits
/// over the `subtotal` line, so the lines it adds up end there; the last
/// sits on the total's ink rule alone.
fn rows(lines: Vec<(String, String, String)>, name: &str, subtotal: Option<usize>) -> Element {
	let last = lines.len().saturating_sub(1);

	View()
		.class("flex-col w-full")
		.role(Role::List)
		.accessibility_label(name)
		.children(lines.into_iter().enumerate().map(move |(index, (label, quantity, amount))| {
			// Each line but the last has a hairline under it, a 1px view.
			View()
				.role(Role::ListItem)
				.class("flex-col w-full")
				// The amount keeps its column at the right at every width: a
				// line's words wrap beside it, never under it, and its
				// quantity always sits on a quiet line of its own under the
				// words, so every line's quantity starts at one edge. Words
				// and amount share a baseline, though their faces differ
				// (`[data-testid=receipt-row]`).
				.child(
					View()
						.class("flex-row items-start gap-3 py-2")
						.test_id("receipt-row")
						.child(
							View()
								.class("flex-1 min-w-0 flex-col gap-0.5")
								.child(crate::components::prose(&label, style::BODY).class("min-w-0 shrink"))
								// Its count in the mono figures facts use, its unit
								// in words.
								.children((!quantity.is_empty()).then(|| {
									crate::components::figured(
										&quantity,
										style::SECONDARY,
										style::FIGURE_INLINE,
									)
								})),
						)
						.child(match amount.strip_prefix('–') {
							// A sum taken off: the dash is seen, "minus" is
							// heard, as screen readers don't voice a dash.
							Some(sum) => View()
								.class("shrink-0 min-w-16 sm:min-w-24 flex-row justify-end")
								.child(Text("minus ").test_id("spoken"))
								.child(Text("–").class(style::AMOUNT).aria_hidden(true))
								.child(Text(sum.to_owned()).class(style::AMOUNT)),
							None => Text(amount)
								.class(style::AMOUNT)
								.class("shrink-0 min-w-16 sm:min-w-24 text-end"),
						}),
				)
				.children((index != last).then(|| {
					View()
						.class(if subtotal == Some(index + 1) {
							style::RULE_SUBTOTAL
						} else {
							style::RULE_ACROSS
						})
						.aria_hidden(true)
				}))
		}))
}

/// The receipt's last line: the total, over an ink rule, larger than the
/// lines above it.
fn total(label: &str, amount: String) -> Element {
	View()
		.class("flex-col gap-3 w-full")
		.child(View().class(style::RULE_TOTAL).aria_hidden(true))
		.child(
			View()
				.class("flex-row items-center gap-3")
				.test_id("receipt-row")
				.child(Text(label).class(style::CARD_TITLE).class("flex-1"))
				.child(
					Text(amount)
						.class(style::AMOUNT_TOTAL)
						.class("text-end min-w-16 sm:min-w-24"),
				),
		)
}

/// `2026-11` as "November 2026".
fn month(period: &str) -> String {
	const MONTHS: [&str; 12] = [
		"January",
		"February",
		"March",
		"April",
		"May",
		"June",
		"July",
		"August",
		"September",
		"October",
		"November",
		"December",
	];
	period
		.split_once('-')
		.and_then(|(year, month)| {
			let index = month.parse::<usize>().ok()?.checked_sub(1)?;
			// The month and its year stay on one line, as dates do.
			Some(format!("{}\u{a0}{year}", MONTHS.get(index)?))
		})
		.unwrap_or_else(|| period.to_owned())
}

/// A whole number with thousands separated: `1,140`.
/// A meter's name and its count in words a bill reads in, such as
/// ("Data sent out", "12 of 100 MB free") for `egress_mb`: never the
/// catalogue's code. Compute is counted in seconds and read in hours.
fn meter_words(code: &str, quantity: u64, allowance: u64) -> (String, String) {
	use leptoskit_cloud::pricing::Meter;

	let Ok(meter) = code.parse::<Meter>() else {
		return (code.to_owned(), quantity_words(quantity, allowance, ""));
	};
	let (name, unit) = match meter {
		// A size is a machine word, in mono as the Scale card sets it.
		Meter::Compute(size) => (format!("Compute `{}`", size.name()), " hours"),
		Meter::DatabaseHours(instance) => (format!("Database `{}`", instance.name()), " hours"),
		Meter::DatabaseStorage => ("Database storage".to_owned(), " MB-months"),
		Meter::ObjectStorage => ("File storage".to_owned(), " MB-months"),
		Meter::Egress => ("Data sent out".to_owned(), " MB"),
		Meter::LinuxBuildMinutes => ("Build minutes (Linux)".to_owned(), " min"),
		Meter::MacosBuildMinutes => ("Build minutes (macOS)".to_owned(), " min"),
		Meter::CustomHostnames => ("Custom domains".to_owned(), " domain-months"),
		Meter::NotificationPushes => ("Push notifications".to_owned(), " pushes"),
	};

	let words = if matches!(meter, Meter::Compute(_)) {
		let hours = |seconds: u64| {
			let tenths = seconds.saturating_mul(10).div_ceil(3600);
			if tenths % 10 == 0 {
				count(tenths / 10)
			} else {
				format!("{}.{}", count(tenths / 10), tenths % 10)
			}
		};
		within(&hours(quantity), quantity, &hours(allowance), allowance, unit)
	} else {
		quantity_words(quantity, allowance, unit)
	};

	(name, words)
}

/// `240 min`; with an allowance, `12 MB, within 100 MB free`, or past
/// it, `120 MB, the first 100 MB free`.
fn quantity_words(quantity: u64, allowance: u64, unit: &str) -> String {
	within(&count(quantity), quantity, &count(allowance), allowance, unit)
}

fn within(used: &str, quantity: u64, free: &str, allowance: u64, unit: &str) -> String {
	if allowance == 0 {
		format!("{used}{unit}")
	} else if quantity <= allowance {
		format!("{used}{unit}, within {free}{unit} free")
	} else {
		format!("{used}{unit}, the first {free}{unit} free")
	}
}

/// "Compute (s)" as "compute (s)", mid-sentence.
pub(crate) fn lower_first(name: &str) -> String {
	let mut characters = name.chars();
	characters.next().map_or_else(String::new, |first| {
		first.to_lowercase().chain(characters).collect()
	})
}

/// `a`, `a and b`, `a, b and c`.
fn and_list(names: &[String]) -> String {
	match names {
		[] => String::new(),
		[one] => one.clone(),
		[rest @ .., last] => format!("{} and {last}", rest.join(", ")),
	}
}

fn count(value: u64) -> String {
	let digits = value.to_string();
	let mut out = String::new();

	for (index, digit) in digits.chars().enumerate() {
		if index > 0 && (digits.len() - index).is_multiple_of(3) {
			out.push(',');
		}
		out.push(digit);
	}

	out
}

/// How many decimal places `currency`'s minor unit has, as the payment
/// provider counts them.
fn decimals(currency: &str) -> u32 {
	match currency.to_ascii_lowercase().as_str() {
		"bif" | "clp" | "djf" | "gnf" | "isk" | "jpy" | "kmf" | "krw" | "mga" | "pyg" | "rwf"
		| "ugx" | "vnd" | "vuv" | "xaf" | "xof" | "xpf" => 0,
		"bhd" | "iqd" | "jod" | "kwd" | "lyd" | "omr" | "tnd" => 3,
		_ => 2,
	}
}

/// How many minor units a major unit of `currency` has.
fn scale(currency: &str) -> u64 {
	10_u64.pow(decimals(currency))
}

/// The part after the point, padded to `currency`'s decimal places.
fn fraction(minor: u64, currency: &str) -> String {
	let places = decimals(currency) as usize;
	format!("{:0places$}", minor % scale(currency))
}

/// An amount in minor units, as people write it: `$20.00`, `€9.12`,
/// `1,200 JPY`.
#[must_use]
pub fn money(currency: &str, minor: u64) -> String {
	let scale = scale(currency);
	let whole = count(minor / scale);
	let amount = if scale == 1 {
		whole
	} else {
		format!("{whole}.{}", fraction(minor, currency))
	};

	match currency.to_ascii_lowercase().as_str() {
		"usd" => format!("${amount}"),
		"eur" => format!("€{amount}"),
		"gbp" => format!("£{amount}"),
		other => format!("{amount} {}", other.to_uppercase()),
	}
}

/// What was typed, in major units, as minor units: `50` is 5000 cents.
///
/// A comma counts only as a thousands separator, between groups of three
/// digits before the point: `50,00`, meaning fifty in much of Europe, is
/// refused rather than read as five thousand.
#[must_use]
pub fn parse_major(text: &str, currency: &str) -> Option<u64> {
	let text = text.trim();
	let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
	let mut groups = whole.split(',');
	let first = groups.next()?;
	let rest: Vec<&str> = groups.collect();

	if first.is_empty()
		|| (!rest.is_empty() && first.len() > 3)
		|| rest.iter().any(|group| group.len() != 3)
	{
		return None;
	}

	let digits: String = std::iter::once(first).chain(rest).collect();

	if !digits.bytes().all(|byte| byte.is_ascii_digit()) {
		return None;
	}

	let places = decimals(currency) as usize;

	if fraction.len() > places
		|| (text.contains('.') && fraction.is_empty())
		|| !fraction.bytes().all(|byte| byte.is_ascii_digit())
	{
		return None;
	}

	let padded = format!("{fraction:0<places$}");
	let fraction: u64 = if padded.is_empty() {
		0
	} else {
		padded.parse().ok()?
	};

	digits
		.parse::<u64>()
		.ok()?
		.checked_mul(scale(currency))?
		.checked_add(fraction)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn amounts_read_as_people_write_them() {
		assert_eq!(money("usd", 2000), "$20.00");
		assert_eq!(money("usd", 912), "$9.12");
		assert_eq!(money("eur", 123_456), "€1,234.56");
		assert_eq!(money("jpy", 1200), "1,200 JPY");
		assert_eq!(money("chf", 5), "0.05 CHF");
		assert_eq!(money("kwd", 1234), "1.234 KWD");
		assert_eq!(money("pyg", 50000), "50,000 PYG");
	}

	#[test]
	fn a_typed_cap_is_read_in_major_units() {
		assert_eq!(parse_major("50", "usd"), Some(5000));
		assert_eq!(parse_major(" 12.5 ", "usd"), Some(1250));
		assert_eq!(parse_major("1,000.05", "usd"), Some(100_005));
		assert_eq!(parse_major("12,345,678", "usd"), Some(1_234_567_800));
		// A decimal comma is refused, never read as thousands.
		assert_eq!(parse_major("50,00", "eur"), None);
		assert_eq!(parse_major("12,5", "eur"), None);
		assert_eq!(parse_major("1,0,0", "usd"), None);
		assert_eq!(parse_major("1000,000", "usd"), None);
		assert_eq!(parse_major("$50", "usd"), None);
		assert_eq!(parse_major("50.", "usd"), None);
		assert_eq!(parse_major("1.234", "kwd"), Some(1234));
		assert_eq!(parse_major("50000", "pyg"), Some(50000));
		assert_eq!(parse_major("1200", "jpy"), Some(1200));
		assert_eq!(parse_major("12.5", "jpy"), None);
		assert_eq!(parse_major("12.345", "usd"), None);
		assert_eq!(parse_major("-5", "usd"), None);
		assert_eq!(parse_major("", "usd"), None);
		assert_eq!(parse_major("ten", "usd"), None);
	}

	#[test]
	fn periods_and_counts_read_as_words() {
		assert_eq!(month("2026-11"), "November\u{a0}2026");
		assert_eq!(month("2026-13"), "2026-13");
		assert_eq!(count(1_140), "1,140");
		assert_eq!(count(12), "12");
		assert_eq!(count(1_000_000), "1,000,000");
	}

	#[test]
	fn unsigned_solana_tx_has_zero_signature_slot_and_message() {
		let payer = leptoskit::db::Pubkey::from_bytes([7; 32]);
		let blockhash = SolanaAddress::from_bytes([9; 32]).to_string();
		let ix = PreparedSolanaInstruction {
			program_id: leptoskit_cloud::solana::SUBSCRIPTIONS_PROGRAM_ID.to_owned(),
			accounts: vec![leptoskit_cloud::solana::SolanaAccountMeta {
				pubkey: payer.to_string(),
				is_signer: true,
				is_writable: true,
			}],
			data_base64: "AA==".to_owned(),
			description: "test".to_owned(),
		};

		let tx = compile_unsigned_legacy_tx(&payer, &blockhash, &[ix]).expect("valid tx");
		// Compact-u16 `1` signature followed by 64 zero bytes and the legacy
		// message.
		assert_eq!(tx[0], 1);
		assert_eq!(&tx[1..65], &[0u8; 64]);
		assert!(tx.len() > 65);

		assert!(compile_unsigned_legacy_tx(&payer, "not-base58!", &[]).is_err());
	}
}
