# Run an admin for your site

Once your app is deployed, someone has to look after it: apply infrastructure changes, ship and roll back releases, check that backups restore, and see how the app is doing. The admin is one web app for all of that, and it signs people in through your site's own sign-in, so there's no second password to manage and no shared owner key on anyone's laptop.

The admin is a separate app with its own address, such as `admin.notes.example`. It runs in a web browser on any device, including phones. Your app's own clients on web, iOS, Android, macOS, Windows, Linux, the terminal, HarmonyOS (experimental), and Wear OS / watchOS (experimental) don't change.

## What's inside

- **Infrastructure** shows what's serving, the changes waiting in `leptoskit.toml`, releases, operations, health, backups, and the configuration. Plan, apply, deploy, first release, maintenance, roll back, health checks, and backup verification each ask you to confirm, run on the [deployment service](28-deployment-service.md)'s worker, and are recorded under your name. The page follows each one live, and the work carries on if you close the tab.
- **Analytics** reads your site's [product analytics](40-product-analytics.md): the web overview, trends, funnels, retention, people, a live event tail, and saved insights on dashboards. Before it's connected, it shows how to connect it rather than empty charts.
- **Messaging** reads your site's [notifications](notifications/readme.md): how many people a send can reach, who has a device for push, what was sent and how much of it was read, each send's results, and what an audience can be built from. Before it's connected, it says what to set.
- **Users** looks people up in your site's accounts and helps them: see how they sign in, their devices and what happened lately; disable an account with a reason, enable it, unlock it, reset its two-step verification, sign it out everywhere, delete it, or sign in as its owner to see what they see. **Organizations** does the same for your site's organizations. Both act as you, through your site's [operators](23-sign-in.md#operators), so they need the `operate` scope (below).
- **Learn** has short lessons that tick themselves when they're true of your data: you applied a plan, a backup restored, a typed event arrived, you saved a funnel, you sent a test notification to your own phone. The **Glossary** has the words the admin uses.

Every card has a **Workings** drawer that walks what's on screen back to where it comes from: the `leptoskit.toml` lines that declare it, the `main.tf.json` they generate, the plan OpenTofu makes, the command the worker runs, and the check that says it's done. Press `W` to open it, and `Shift+W` to keep each card's source showing.

## Who gets in

Your site decides. It gives some accounts the `admin` role with a `Roles` hook, and sends roles to the admin when someone signs in:

```rust
impl auth::Roles for User {
    async fn roles(db: &Db, account: Id<Account>) -> auth::Result<Vec<String>> {
        match User::find(db, account).await? {
            Some(user) if user.admin => Ok(vec!["admin".into()]),
            _ => Ok(Vec::new()),
        }
    }
}
```

Someone without the role who presses **Continue** is told who they signed in as, and can switch account; your site asks them to sign in again. The admin reads roles at sign-in, so a role you give or take away applies from the next one.

## Register the admin with your site

Your site needs [sign-in](23-sign-in.md) with the `Roles` hook above, and the [identity provider](25-sign-in-with-your-app.md) so other apps can sign in with it. Register the admin as one of your own apps, so it skips the consent screen and may ask for roles:

```sh
lk auth idp client add "Notes admin" --first-party --secret-post \
  --redirect https://admin.notes.example/auth/callback/main \
  --post-logout-redirect https://admin.notes.example/_leptoskit/admin/sign-in \
  --scopes openid,email,profile,roles
```

The command prints the client ID and, once, its secret. Keep the secret in your secret store.

## Install the admin

The admin is installed on its own, so `lk` stays small on every machine that doesn't run one. On the machine that will, install the version that matches your `lk`:

```sh
cargo install leptoskit_admin --version <lk --version> --locked
```

That installs `leptoskit-admin`, with its pages' browser half built in. `lk admin` runs it with the same arguments, so `lk admin serve …` below is `leptoskit-admin serve …`, and its deployments run through that `lk`. Until it's installed, `lk admin` prints the command. To run `leptoskit-admin` yourself, give it the `lk` to run with `--lk` or `LEPTOSKIT_CLI`; otherwise it uses the `lk` on your `PATH`.

## Start the admin

Run it on the same trusted machine as your [deployment service](28-deployment-service.md), with its three secrets in the environment:

- `LEPTOSKIT_ADMIN_CLIENT_SECRET`: the secret your site just issued.
- `LEPTOSKIT_ADMIN_KEYS`: the admin's own session keys, in the same `id:key` form as `AUTH_ENCRYPTION_KEYS`.
- `LEPTOSKIT_CONTROL_KEY`: the deployment service's owner credential.

```sh
lk admin serve --project /srv/notes \
  --url https://admin.notes.example \
  --main-site https://notes.example \
  --client-id <client id>
```

Repeat `--project` for each repository. The admin listens on `127.0.0.1:4801`; put your TLS proxy or Cloudflare Tunnel in front of it, at the address `--url` names. It runs the deployment service and its worker inside itself, so stop `lk console serve` for those repositories first. Its database and the deployment journal live in `~/.local/share/leptoskit/console` unless you pass `--data`.

`--role ops` lets in a different role (repeat it to accept several), `--environment staging` labels a staging admin, and `--app-name Notes` names it in the top bar.

## Connect analytics

The admin is its own app, so it reads analytics the way your site's server does: it calls your site's analytics service as the app, signed with the service's token. Give it the service's address, one the admin's machine can reach, and the same token your site's server uses:

```sh
export LEPTOSKIT_SERVICE_ANALYTICS_TOKEN=…   # the same token as the site's server
lk admin serve --project /srv/notes \
  --url https://admin.notes.example \
  --main-site https://notes.example \
  --client-id <client id> \
  --analytics-url http://10.0.0.2:4800
```

`--analytics-url` defaults to `LEPTOSKIT_SERVICE_ANALYTICS_URL`. The token only ever lives on the admin's server; pages never see it, and with it the admin can read every event, so keep it in your secret store. Without both, every Analytics page explains how to connect.

Once connected, these pages read your real data:

- **Overview**: visitors, pageviews, sessions, and bounce rate against the previous period, with top and entry pages, referrers, channels, UTM sources, devices, browsers, and operating systems. Every site gets this without setup.
- **Trends**: pick events from the ones your app has sent (events with a Rust type wear a `struct` badge), count them in total, by person, or by session, split them by a property, and compare with the previous period. Press a point to see the people behind it.
- **Funnels**: the steps people take in order, how many reach each, the median time between them, and who dropped off.
- **Retention**: a grid of people who started in each day or week and how many came back. Press a cell to see who.
- **People**: search by email or name, filter by a property, and open someone to see their properties, ids, timeline, and sessions. Export and delete are there too, and each asks you to type the person's name first.
- **Live**: events a few seconds after they happen, with a filter and a pause. The pulse in the top bar follows it on every page.
- **Library**: save any insight, add it to a dashboard, and watch dashboards update as events arrive.

Every chart's **Workings** drawer follows a number from end to end: the Rust type your app emits, the bytes it sends, the tables it lands in, the query as Rust, SQL, and HTTP (which change as you change the builder), and the rows that became the chart.

## Connect notifications

Messaging works the same way as analytics: the admin calls your site's [notifications service](notifications/readme.md) as the app, signed with the service's token. Give it the service's address, one the admin's machine can reach, and the same token your site's server uses:

```sh
export LEPTOSKIT_SERVICE_NOTIFICATIONS_TOKEN=…   # the same token as the site's server
lk admin serve --project /srv/notes \
  --url https://admin.notes.example \
  --main-site https://notes.example \
  --client-id <client id> \
  --notifications-url http://10.0.0.2:3120
```

`--notifications-url` defaults to `LEPTOSKIT_SERVICE_NOTIFICATIONS_URL`. The token only ever lives on the admin's server, and with it the admin can send to anyone your site knows, so keep it in your secret store. Without both, the Notifications page says which to set; when the service doesn't answer, it says that instead of showing numbers it would have to guess.

Once connected, **Messaging → Notifications** shows four figures:

- **People you can reach**: everyone the service knows, which is who a send to everyone reaches. Someone is known once your app gives them an attribute, a topic, a preference, or a device.
- **People with push**: people with a live device on APNs, FCM, and Web Push, and which of those the service has no credentials for.
- **Sent this week**: sends your server made in the last seven days, and how many inbox rows they wrote.
- **Inbox read rate**: how much of what the last 30 days' sends delivered was read, in the inbox, by opening the push, or by dismissing it.

Under them is every send, on four tabs:

- **Drafts**: campaigns someone is still writing, with who saved them last.
- **Scheduled**: campaigns launched with a time still ahead. Their inbox rows are written but wait, unseen, until then.
- **Sent**: launched campaigns, with how many people they reached, how much was read, and who launched them.
- **From your server**: what your server sent itself with `call_as_app(Send { … })`, named by its idempotency key.

Each row says what it is with an icon and a word, who it went to in words ("Topic `news.sports`", "Everyone", "pro plan in GB"), when, and how it did. An empty tab says what fills it, with the code to do so.

A draft opens in the composer (below); any other row opens its results. A campaign's results show the message, its fanout as it runs, and a ledger in people and in devices. The people ledger goes from who the audience matched, to who got an inbox row, to who read or opened it; people who had opted out of its category show as the part lost before the inbox. The devices ledger counts pushes on each platform, with why any failed in plain words. Below are the reads, hour by hour, and the campaign's trail: who created, changed, launched, or cancelled it, and when. A send from your server has the same results at `…/notifications/sends/<key>`. The page doesn't refresh itself; **Refresh** reads it again.

### Write a notification

**Write a notification**, above the tabs, starts a draft named "Untitled notification" and opens it at `…/notifications/campaigns/<id>/edit`. The draft is made as you, the signed-in admin: the admin's server says who, never the page. Each row also has **Duplicate**, which copies a campaign or a send from your server into a new draft and opens it, and a draft's row has **Archive**, which asks first, then puts the draft away: it leaves Drafts and can't be changed or sent, but can still be read and copied.

The composer is one page: the message on the left and proofs on the right, one above the other on a phone. The message card holds:

- **Internal name** and **Category**. The name is only for the people writing it; the category is what people opt out of.
- **Title** and **Body**, each with a counter in bytes against the service's own limits (200 and 2,000), since that is what the providers count.
- **Image**, an https address. iOS only shows it when your app has a Notification Service Extension.
- **Link**, a path in your app or an https address. A link to another host than your site's is warned about.
- **Advanced**: the sound, the badge (a number or the person's unread count), the priority, whether it's a silent data message, the data as a JSON object, a collapse key, how long a provider may hold the push, and the Android channel. A silent message is warned about: nothing is shown, Web Push devices are skipped, no inbox row is written, and it can't carry a sound, image, link or channel.

The audience card says who it goes to, in plain words:

- **Everyone**: every person the service knows, which means someone your app set an attribute for, subscribed to a topic, gave a notification preference, or enrolled a device. It isn't every account on your site.
- **A topic**: a picker over the topics people are subscribed to, each with how many subscribers it has.
- **People who match…**: a sentence you build. Each clause is subscribed to a topic, an attribute (`whose plan is pro`), or a device detail (`with a device whose platform is apns`), with the comparisons the service's conditions have: is, isn't, is one of, is set, and the four numeric ones. Parts are joined by _and_ or _or_, a part can hold clauses joined the other way, and **unless** rules people out. Keys and values come from pickers over what people hold, with counts; a value nobody holds yet can be typed. A sentence made only of **unless** clauses goes to everyone except the people they name: "Everyone, unless subscribed to `terms.accepted` or whose plan is free". Like everyone, it's a broadcast.
- **Specific people**, under Advanced: up to 1,000 of your app's ids for people, pasted one per line or separated by commas.

Under the sentence, the condition the service will read sits in a well, in its own grammar, with **Copy**; what each change wrote is washed mint for a moment. A condition that doesn't parse yet says why and where, by byte. **Write it yourself** turns the sentence into text you edit; **Build a sentence** reads it back when it fits the builder, and otherwise says why it stays as text. Written by hand, everyone except is one `!( … )` around the whole condition: `!('terms.accepted' in topics || user.plan == 'free')`. The draft saves it as `SendTarget::EveryoneExcept` with the condition inside.

Under the card, the audience meter says how many people it reaches now, how many of them are left after opt-outs from the category, and how many have a device on each platform. The service counts up to 5,000 people per estimate; past that, the meter says "at least". An audience of everyone, everyone except some people, or over 10,000 people, says that sending it will need the broadcast role (see below), and whether your account has it. The meter counts once you stop changing the audience.

The audience saves with the rest of the draft. A half-built sentence stays on the page and isn't saved: the card says why, and that the draft keeps the last whole audience it had, or none.

The delivery card says when it goes:

- **Now**, as soon as it's sent.
- **At a time**: a date and time on the wall, in a time zone you pick from a list. The zone starts as the one you last picked (the admin remembers it in a cookie), or your browser's own. The admin turns it into the moment it goes on its server, so a clock change between now and then is accounted for.
- **On each person's clock**: the same wall time wherever each person is, from their device's time zone, with the zone you pick for people whose device doesn't say.

An expiry is optional: when it stops showing in the inbox and on devices that haven't shown it yet. A time that has passed, a zone that isn't one, or an expiry that doesn't come after it shows is refused, both on the page and by the admin's server when it saves, with what to change. The delivery saves with the rest of the draft. Two things are warned about but not refused: a schedule more than 30 days ahead (the service itself refuses one past a year), and an expiry less than an hour after it shows, since whoever doesn't look at their phone in that hour never sees it. The page compares times on the wall, so near a clock change the hour can be an hour out.

**Test on my devices** pushes the draft as it's saved to the devices you have enrolled in the notifications service, now, whatever its schedule. Nobody else gets it, no inbox row is written, and the campaign's trail records the test. A test only ever goes to your own devices, whatever roles you hold, and each admin may send 10 tests in any 10 minutes; past that, the card says how long to wait. The admin counts them in memory, so a restart forgets the count; the service still allows each campaign 100 tests in all. The card lists your devices first, and answers each one's outcome in words (accepted, rejected and why, or skipped). The admin finds you in the service by your account at your site: by default, the person whose id is your main-site account id. When your app names people another way, tell the admin how:

```rust
use leptoskit_admin::MainSiteAccount;

let admin = Admin::builder("Notes")
    // …
    .notification_person(|account: &MainSiteAccount| {
        // `account.subject` is the main site's account id; `email` and
        // `name` are there when it released them.
        people_by_email(account.email.as_deref()?)
    });
```

The review card lists what will happen: the message, the audience in words with the meter's last count, when it goes, and whether your account may send it. Under that are the draft's Workings in five lines (below), and the send launching makes, written as the Rust your own server would write to make it: `call_as_app(leptoskit_notifications::Send { … })` with this revision's idempotency key and every field of the message spelled out, `options` included. **Copy** copies it, ready to paste into a server function. **Review and send** (or **Review and schedule**) counts the whole audience on the admin's server, then asks you to confirm with that number: "Send to 1,204 people". Sending checks everything again on the server:

- your account needs the send role, and for a broadcast (everyone, everyone except some people whatever their count, or more than 10,000 people) the broadcast role as well;
- a broadcast asks you to type the count, and to have signed in at your site within the last five minutes; if you haven't, the page sends you there to sign in, and back to the draft;
- the audience is counted again, and if it grew by more than a tenth since you reviewed it, nothing is sent and the page says both numbers;
- a schedule that has passed since you set it is refused.

Pressing twice, or a retry after a dropped connection, sends once: each revision of a draft has its own key, and the service sends a key once. Sending opens the campaign's results. A scheduled campaign's results have **Cancel**, which asks first and stops it before it goes; cancelling needs the send role too.

Every card has a mint **Workings** tab that opens the draft's Workings at its own station, and a mint rail down the cards' margin echoes the drawer's. The drawer follows the draft as the admin's server last saved it, so it shows what launching would send, and it's drawn again after each save, with the lines that changed washed mint:

- **Write**: the `SendSpec`, as Rust.
- **Address**: the `SendTarget`, and which index the service walks to find the audience: a topic's subscribers, when nobody without one of its topics can match, or every person it knows.
- **Check**: the checks the service makes before it writes anything, the bytes each provider is sent against its limit, and the meter's count.
- **Fan out**: the one `notification_sends` row the send records, about how many batches of 500 the service walks the audience in, who has a device on each platform, and the jobs that run when it shows and expires.
- **Deliver**: when it goes, and the `launch_campaign` call the admin makes as your app.

A send's results page has the same five stations, filled with what was sent: the message the service stored, what it was addressed to, what it came to, and the call that made it. A send from your server to named people can't be written whole, since the service keeps how many people it named, not who.

The proofs draw the message as an iOS lock screen, an Android notification shade, a web or macOS banner, and an inbox row. They're drawn on paper, so where lines break is approximate, but the bytes under each are the service's own: the admin asks it to build what it would send each provider (`preview_push`), and shows the size against the provider's limit and anything it would trim. A silent message shows a dashed outline in place of each.

The draft saves itself once you stop typing, and the page says **Saving…** and then **Saved** in a status region screen readers announce. Each save names the revision the page read. If someone else saved, launched, or archived the draft since, the save is refused, nothing is overwritten, and the page says who changed it and when, with **Read it again** to load their version. Saving writes no event to the campaign's trail; the draft says who saved it last. Someone who may only read sees the draft as it is, with the fields locked, and is refused every change on the server before the service is asked.

**Messaging → Audiences** shows what a send can be addressed to: how many people the service knows, the topics they're subscribed to and whether people may subscribe themselves, the attributes your app set with the values most people hold, and the categories people opted out of. Every topic and every value shown has **Write a notification to this**, for someone who may write: it starts a draft already addressed to that topic's subscribers, or to the people holding that value (`user.plan == 'pro'`), and opens it.

**Learn** has a Notifications track for anyone who may read notifications. Its six lessons follow the composer: write a draft, address it, read its Workings, send a test to your own device, schedule or send it, and read its results. Each ticks itself from what's true: the admin reads your own campaigns and their trails from the service, as the app, and notes when you open a notification's Workings or a send's results. A lesson that needs the role to write or send says so when your account lacks it, and isn't offered as up next. Each lesson's page names the control to look for on the composer or the results. Without a notifications service the track says which variables to set. The **Glossary** explains topic, condition, registry, fanout, opt-out, provider acceptance, and silent message.

### Who may send

Your site's roles decide this too. By default, anyone with an admin role may read, compose, and send notifications. Sending to everyone (or everyone except some people), or to more than 10,000 people, also needs the `notifications.broadcast` role, which your site gives nobody until you decide who should have it, here the accounts your `User` table marks as owners:

```rust
impl auth::Roles for User {
    async fn roles(db: &Db, account: Id<Account>) -> auth::Result<Vec<String>> {
        match User::find(db, account).await? {
            Some(user) if user.owner => Ok(vec!["admin".into(), "notifications.broadcast".into()]),
            Some(user) if user.admin => Ok(vec!["admin".into()]),
            _ => Ok(Vec::new()),
        }
    }
}
```

To give each step its own roles, or move the threshold, pass `NotificationRoles` to the library (below):

```rust
use leptoskit_admin::NotificationRoles;

let admin = Admin::builder("Notes")
    // …
    .notification_roles(
        NotificationRoles::default()
            .send(["admin", "support"])
            .broadcast_over(50_000),
    );
```

Someone needs an admin role to get into the admin at all, so these lists narrow who may do what inside it. As with every role, a change applies from the person's next sign-in.

### A fresh sign-in for dangerous actions

Your site's roles say who may do something; a fresh sign-in shows it's them doing it now, not someone at a laptop they left open. The admin dates each session by when its owner last signed in at your site (the ID token's `auth_time`), not by when they came to the admin, so someone who signed in there last week and opened the admin just now isn't fresh.

The library gives an action two things to ask for one. `admin.signed_in_within(&me, FRESH_SIGN_IN)` says whether `me` signed in at your site within the last five minutes. When they haven't, `admin.fresh_sign_in_path(here)` is the admin's own `/_leptoskit/admin/sign-in/fresh?return_to=…`, which sends the browser to your site with OpenID Connect's `prompt=login` and `max_age=300`. Your site asks them to sign in again, and they come back to `here` with `auth=signed_in` in its query:

```rust
use leptoskit_admin::FRESH_SIGN_IN;

if !admin.signed_in_within(&me, FRESH_SIGN_IN) {
    // `here` is the page they were on, such as the composer.
    let Some(again) = admin.fresh_sign_in_path(&here) else { return bad_request() };
    return Redirect::to(&again).into_response();
}
```

`here` must be a page of the admin: a path under `/_leptoskit/admin`, in plain ASCII (percent-encode anything else), with no `..`, `//`, or `\`. Anything else, such as another site's address, gets `None` from `fresh_sign_in_path` and a 400 from the route, which starts no sign-in, so a crafted link can't use the admin to send anyone elsewhere. An encoded `%2f`, `%5c`, or `%252e` stays in the path, under the admin's own pages.

The route only starts a sign-in for someone signed in to the admin as an admin, and only from the admin's own pages: a request whose `Sec-Fetch-Site` is anything but `same-origin`, or `none` for an address typed in, gets 403, and so does one without that header whose `Origin` or `Referer` isn't the admin's. Another site can't use it to spend someone's sign-in attempts or to replace a sign-in they're in the middle of.

The admin keeps the five minutes it asked for on its own server, with the rest of the sign-in, and checks your site's answer against them: an ID token without `auth_time`, or with one older than five minutes (and a minute's leeway for clocks), signs no one in, and they stay signed in as before. Changing the address on the way, to drop `max_age`, doesn't loosen that. Your site's sign-in page must sign people in again when it's sent there for a fresh sign-in, even when they're already signed in.

A fresh sign-in is only as strong as the way someone signs in at your site. `signed_in_within` says their session there started recently, or, through a provider that says when, that they authenticated there recently. A session your site started with an email code, or with a provider that doesn't send `auth_time`, is dated by when it started, so someone at a laptop left open could start one without any password: with a code from an inbox open in the next tab, or a provider the browser is still signed in to. Sign-ins with a passkey, a password, or a provider your site trusts for `auth_time` prove more; see [what `authenticated_within` proves](23-sign-in.md#a-fresh-sign-in-for-a-dangerous-action).

In the admin, sending a broadcast from the composer asks for one, and so does every change in **Users** and **Organizations**.

## Help people with their accounts

The **Users** and **Organizations** areas are your site's [operators](23-sign-in.md#operators), on a screen: the same `auth_ui::operator` screens LeptosKit Cloud's console shows for an app it hosts. The admin keeps no copy of your accounts. The screens call `/_leptoskit/admin/api/operator/*`, which passes each call on to your site's `/auth/operator/*` routes with your own access token from your site, so your site decides, on each call, that you're one of its operators. That token needs the `operate` scope, which only your own first-party apps may ask for. Register the admin with it, and turn it on where the admin runs:

```sh
lk auth idp client add "Notes admin" --first-party --secret-post \
  --redirect https://admin.notes.example/auth/callback/main \
  --post-logout-redirect https://admin.notes.example/_leptoskit/admin/sign-in \
  --scopes openid,email,profile,roles,operate

lk admin serve --operate …
```

From Rust, it's `MainSite::new(…).operate(true)`. Ask for it only once the registration has it: your site refuses a sign-in that asks for a scope the admin wasn't registered with. A registration can't gain a scope yet, so an admin registered without it is registered again: `lk auth idp client remove` the old one, add it as above, and give the admin the new client ID and secret. Then sign in to the admin again, so it holds a token with the scope. The admin keeps that token, sealed with its session keys, beside the session, and refreshes it as it expires.

Your site's operators are the people its `Roles` hook gives one of `[auth] operator_roles`, `["admin"]` by default, so whoever may open the admin is usually one. Someone who may open the admin but isn't an operator sees why, and nothing else.

- **The list** searches by address, part of one, or an account ID, newest first, 50 at a time. Each row says whether the account is disabled or locked.
- **A person's page** shows their addresses, password, connected accounts, passkeys, authenticator app and backup codes left, wallets, the devices they're signed in on with the place and when each was last used, their organizations, and their recent activity, naming who did each change.
- **Disable** asks why, for other operators, and for how long. It ends their sessions. **Enable** lets them in again; **Unlock** lifts the lock too many wrong second steps put on them; **Reset two-step** removes their authenticator app, backup codes and passkeys, for someone who lost them; **Sign out everywhere** ends every session; **Delete** asks you to type their address first.
- **Sign in as them** opens your site as them, in your browser, for an hour. It can't change their sign-in methods or delete the account, everything it does is recorded as yours, and they see it in their activity. Signing out ends it; see [sign in as someone](23-sign-in.md#sign-in-as-someone).
- **Organizations** lists your site's organizations, and each one's page shows its members, invitations, domains, single sign-on and setup link. From there you can make a member an owner, take one out, make or end the setup link for its IT admin, or delete it. A site without organizations says how to turn them on.

Every change needs a sign-in at your site from the last five minutes. When yours is older, the screen says so, and **Sign in again** takes you to your site and back to the page you were on; your site checks it again. Operators can't act on each other's accounts here.

## Embed it in your own server

The admin is also a library, `leptoskit_admin`, for when you'd rather run it from your own binary:

```rust
use leptoskit_admin::Admin;
use leptoskit_admin::MainSite;

let admin = Admin::builder("Notes")
    .origin("https://admin.notes.example")
    .main_site(MainSite::new("https://notes.example", client_id, client_secret))
    .keys(leptoskit_auth::Keys::from_env("LEPTOSKIT_ADMIN_KEYS")?)
    .data_dir("/var/lib/notes-admin")
    .control(service)
    .build()
    .await?;
axum::serve(listener, admin.router()).await?;
```

`service` is the deployment service's `control::Service`. Start its worker as `lk console serve` does, or operations wait in the queue. Add `.analytics(AnalyticsService::new(url, token))` (or `AnalyticsService::from_env()`, which reads the two variables above) to connect analytics, and `.notifications(NotificationsService::new(url, token))` (or `NotificationsService::from_env()`) to connect notifications.

The admin's pages run in the browser as Rust compiled to Wasm. A `leptoskit-admin` installed from crates.io has that browser half built in, made from the same pages, so there's nothing to set up. A build from a checkout of leptoskit, and an admin mounted in your own binary, need it built once:

```sh
cd crates/leptoskit_admin_pages
leptoskit build --release --platform web --out /var/lib/notes-admin/client
```

Pass that directory to `lk admin serve --client-dir` (or set `LEPTOSKIT_ADMIN_CLIENT_DIR`), or to the library with `.client_dir("/var/lib/notes-admin/client")`. `.embedded_client()` serves the built-in one instead, when the crate came from crates.io. Without it, those pages render and stay as the server drew them: links work, but the theme switch, the account menu and search don't. So far that is Learn, its lessons, the Glossary, Projects, each operation's page, every project tab except Health, the analytics Library, People, and each person's page. Users and Organizations need it, since their screens read your site from the browser.

## Try it on your machine

The `admin_demo` example runs a site and its admin side by side, with two people: Ada, who is an admin, and Grace, who isn't. From a checkout of leptoskit:

```sh
cargo run -p admin_demo             # infrastructure, with analytics waiting for events
cargo run -p admin_demo -- --seed   # and a month of analytics
```

Open `http://127.0.0.1:4801/_leptoskit/admin` and continue as either of them. The demo runs the real analytics and notifications services inside the main site, at `http://localhost:4800`. The notifications service starts out knowing eight people with a plan, a language, and a country (some with seats or a beta flag), three topics, and Ada's phone with its language and app version, enough to build a sentence clause by clause and watch the meter narrow. Signed in as Ada, **Test on my devices** reaches her phone, since the demo maps her email to her person in the service; its pushes go nowhere, because the demo has no provider credentials. `--seed` also makes a few sends from the server and a draft, a scheduled, and a sent campaign, some of them read, and one person opts out of a category, so every tab and the Audiences page have something on them. Its pages send typed events as you click around, so they show up under **Live**, and `--seed` first sends 30 days of visits, sign-ups, notes, and checkouts through the same ingestion your app's events use. The data lives in your temporary folder and starts fresh each run. The demo's operations are simulated and contact no cloud provider: a plan runs the real generator and compares the result with what it last applied, and every operation says it's a simulation. `cargo run -p admin_demo -- --executor lk` runs the real `lk` commands instead; without provider tokens, plans fail, and the admin shows the failure as it is.

## What it doesn't do yet

- Funnels show the median time for the whole funnel, not for each step.
- Analytics has no cohorts, actions, or SQL editor yet; the Workings drawer shows each query's SQL, but you can't edit it.
- The budget card shows the limit `[infra.budget]` sets, without a cost estimate.
- The admin manages the repositories passed to it with `--project`; adding one means restarting it.
- A campaign can be cancelled only while it's scheduled, not once it's sending. There's no warning when you send the same thing to the same audience again soon after. A test only goes to your own devices, even for someone who may send. Groups in a sentence go one level deep; deeper conditions are written by hand. "With a device" is a count of people only when one platform is reached. The proofs, the audience, delivery and review cards, the Workings redrawing as you save, and the pages noting that you opened a notification's Workings or a send's results, aren't checked in a browser test yet. The Workings show the draft as saved, so they catch up with what you type once it saves. The Scheduled and Sent tabs sort the newest 500 campaigns; an attribute's top values are the most held among its first 10. The Notifications lessons look at the newest 50 campaigns, and for a test at the trails of the newest 10.
