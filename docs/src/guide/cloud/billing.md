# Plans, invites, and billing

Who may use a cloud, and how it is paid for: an invite-only cloud admits accounts by invitation, and paid plans bill through Stripe or Solana Subscriptions, each with a hard spend cap.

## Invite-only clouds

When an operator launches a private beta or organization-only cloud, new accounts can sign in but cannot create organizations or deploy until they are admitted.

Redeem an operator-issued invite code after signing in:

```sh
lk cloud login
lk cloud invite redeem lki_01234567_89abcdef0123456789abcdef01234567
```

Redeeming admits your account and creates your personal organization immediately. You can also enter the code in the web console at `/invitations`. If an organization owner invites you with `lk cloud org invite`, accepting that invitation admits your account automatically without a separate cloud invite code.

No code yet? Join the waitlist with the email address you verified when you signed in:

```sh
lk cloud waitlist join
```

The operator lets people in oldest first. When they let you in, your personal organization is made, sometimes on a paid plan for a while, and you get a mail at that address; `lk cloud whoami` says whether you're still waiting. Joining again keeps your place.

Some invites come with a plan for a while, such as a month of `pro`, and some clouds start every new personal organization on a trial. `lk cloud billing status` shows the plan you are on, whether it was granted or is a trial, and when it ends; when it ends, your organization moves to the plan your subscription pays for, or back to `hobby`, and keeps its projects and data. While nothing pays for the plan, usage beyond what it includes stops instead of being charged: deploys are refused, running environments sleep, and hosted pushes pause until next month or until you subscribe. On a plan that includes no pushes, they stay paused from the start of each month.

Four rules decide what a granted plan does to your bill:

- **A plan is granted only to an organization that isn't paying.** If your organization has a subscription, an operator can't grant it a plan, and an invite's plan isn't applied to it. For example, if you pay for `pro`, a granted `staff` plan has to wait until your subscription has ended. The other way round works: on a granted plan, you can subscribe.
- **A subscription is charged for the plan you chose.** If you are granted `team` until the 30th and subscribe to `pro` on the 10th, you are on `team` until the 30th, you pay `pro`'s price from the 10th, and you are on `pro` after the 30th.
- **No usage beyond a plan's allowance is charged for a month in which you held a granted plan or a trial.** Months are calendar months in UTC, and a month counts if the grant lasted any moment of it. For example, with a grant from 20 November to 5 January, nothing beyond your allowance is charged for November, December or January, even if you subscribe in that time; February's usage is charged as usual.
- **A grant that has ended decides nothing,** from the moment it ends. If your grant of `pro` ends at 09:00, a deploy at 09:02 is checked against the plan you move to, even if the cloud hasn't yet recorded that the grant ended.

Invite admission governs the cloud account itself and applies across every client platform (web, iOS, Android, macOS, Windows, Linux, the terminal, HarmonyOS, and Wear OS / watchOS) that signs in against your cloud.

## Billing: Stripe and Solana Subscriptions

Apps outgrow free hobby tiers quickly—and autonomous AI agents often need to provision or scale environments without borrowing a human's credit card or browser session. LeptosKit Cloud supports flat monthly plans with hard **spend caps** over two payment rails: **Stripe** (cards and invoices) and **Solana Subscriptions** (non-custodial on-chain recurring SPL Token / USDC delegation).

Inspect your organization's current plan, active billing provider, renewal status, and available Solana plans at any time:

```sh
lk cloud billing status
```

To subscribe or manage billing through **Stripe**, open your organization's **Billing** settings page in the web console to start checkout, open the billing portal, or raise or lower your monthly spend cap.

To subscribe through **Solana Subscriptions** in a browser, connect any Wallet Standard wallet (such as Phantom, Solflare, or Backpack) on the web console **Billing** page for 1-click transaction approval. From the CLI—or from an autonomous agent holding an organization-wide `billing`-scoped API token (`lk cloud token create agent --scope billing --scope deploy`)—prepare, sign, and verify directly:

```sh
# Autonomous CLI / agent wallet: prepare, sign locally, broadcast, and verify in one step
lk cloud billing solana prepare --plan pro --keypair ~/.config/solana/agent.json --submit

# External signer or hardware wallet: prepare unsigned instructions, sign elsewhere, then verify
lk cloud billing solana prepare --plan pro --wallet <PUBKEY> --json
lk cloud billing solana verify --plan pro --wallet <PUBKEY> --tx <SIGNATURE>

# Stop renewing at period end, or resume renewal before period end
lk cloud billing solana cancel --keypair ~/.config/solana/agent.json --submit
lk cloud billing solana resume --keypair ~/.config/solana/agent.json --submit
```

Spend caps protect your budget on both rails: once metered usage beyond your plan's included allowance reaches the cap, new deploys are refused and running environments scale to zero without deleting databases or custom domains until you raise the cap or the next calendar month begins. Billing applies at the organization level for apps targeting web, iOS, Android, macOS, Windows, Linux, the terminal, HarmonyOS (experimental), and Wear OS / watchOS (experimental).
