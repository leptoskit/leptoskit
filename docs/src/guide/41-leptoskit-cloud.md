# LeptosKit Cloud

Most full-stack Rust apps slow down at the same place: you already have a working web server, database migrations, and client builds, and now you have to write Dockerfiles, wire Postgres roles, configure TLS certificates, manage secrets, and set up zero-downtime rollouts before anyone can open a URL.

**LeptosKit Cloud** ships your app straight from the `leptoskit.toml` you already have. One command creates and links the project, previews the monthly cost, uploads a deterministic source archive, builds an OCI image, provisions managed Postgres when `[db]` is configured, and serves the app over HTTPS with optional scale-to-zero.

This page takes you from the first deploy to the commands you run every day. To weigh Cloud against running the app on servers you own, see [Choosing how to deploy](39-choosing-how-to-deploy.md). Three subjects have pages of their own:

- [Plans, invites, and billing](cloud/billing.md): invite-only clouds, and paid plans through Stripe or Solana Subscriptions with a hard spend cap.
- [Managed Postgres](cloud/postgres.md): the database tiers, backups, and what happens when an idle environment hibernates.
- [Test & Seeding MCP](cloud/test-mcp.md): synthetic test users, backdated `#[mcp::fixture]` seeding, intercepted verification emails, and three-key production safety.

## Join the pilot

LeptosKit Cloud is an invite-only pilot for now. An invite-only cloud lets you sign in, and lets your account create projects once it has been admitted. With an invite code from an operator, redeem it after you sign in:

```sh
lk cloud login
lk cloud invite redeem lki_01234567_89abcdef0123456789abcdef01234567
```

No code yet? `lk cloud waitlist join` takes a place in the queue with the email address you verified when you signed in, and you get a mail there when you are let in. [Invite-only clouds](cloud/billing.md#invite-only-clouds) has the details. Until then, [Self-hosting a server](24-deploying.md) ships the same app to machines you own.

## Quickstart

<!-- {=cloudQuickstart} -->

> [!NOTE] LeptosKit Cloud is an invite-only pilot. `lk cloud login` needs no URL: commands use the hosted control plane at `https://cloud.leptoskit.dev` unless `--url`, `LEPTOSKIT_CLOUD_URL`, or `[cloud].url` (in that order) names a self-hosted one.

```sh
# 1. Create a cloud-ready app (add --web-only to skip mobile/desktop runners)
lk new notes --cloud --auth --web-only
cd notes

# 2. Approve the device code (no URL is needed for the hosted cloud)
lk cloud login

# 3. Create and link the project, then ship the first release
lk cloud launch

# 4. Ship subsequent changes, verify the newest deployment, check readiness, and stream logs
lk deploy
lk cloud deployments
lk cloud status
lk cloud logs --follow
```

> `lk cloud link <slug>` only writes `[cloud]` in `leptoskit.toml`; it does not install CI or enable automatic deploy.

<!-- {/cloudQuickstart} -->

`lk new notes --cloud --auth --web-only` skips the mobile and desktop runners and configures shared Postgres under `[cloud.database]`. Choose a cluster with shared Postgres configured.

When `[cloud].project` is set in `leptoskit.toml`, plain `lk deploy` automatically ships to LeptosKit Cloud—no separate deploy flag is needed.

You don't need a Dockerfile. `lk deploy` generates one for an app that has none and sends it with your source, without adding it to your project. A Dockerfile of your own is used instead. End it with the user your server runs as, by number, such as `USER 10001`: Cloud runs nothing as root, and can't tell from a name.

The CLI checks `--url`, `LEPTOSKIT_CLOUD_URL`, and `[cloud].url` in that order before falling back to `https://cloud.leptoskit.dev`. Use an HTTPS origin or an HTTP origin on loopback, with no path, query, fragment, or credentials.

### Check a local control plane

Use the address printed by a development control plane. After you approve the device code, the CLI reports `signed_in`.

```sh
LEPTOSKIT_CLOUD_URL=http://127.0.0.1:8080 lk cloud login --no-browser --json
```

```json
{
	"signed_in": true
}
```

Put the same address in the project's `[cloud]` table to use it for subsequent commands. Add the `[cloud]` header if the scaffold contains only `[cloud.database]`.

```toml
[cloud]
url = "http://127.0.0.1:8080"
```

`lk cloud launch --detach` returns after the control plane queues the build. Launch needs a registered cluster in the project's region. The build and rollout need workers.

## Day-to-day commands

Every `lk cloud` subcommand accepts `--json`, `--url <origin>`, `--org <slug>`, `--project <slug>`, and `-e / --environment <name>` (alias `--env`, defaulting to `production`).

<!-- {=cloudCommands} -->

| Command                                                                                                | What it does                                                                                                                          |
| ------------------------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------- |
| `lk cloud login` / `logout` / `whoami`                                                                 | Authenticate with the control plane (device code) and inspect current identity and organizations                                      |
| `lk cloud launch`                                                                                      | Create, link, preview cost, and ship the first deployment in one step                                                                 |
| `lk cloud project ...` / `lk cloud link <slug>`                                                        | Manage projects or bind `leptoskit.toml` to an existing cloud project                                                                 |
| `lk deploy` / `lk cloud deploy` / `status` / `logs --follow`                                           | Ship a release, inspect readiness/URL/metrics, and stream runtime logs                                                                |
| `lk cloud deployments` / `rollback` / `cancel`                                                         | List recent deployments, roll back to an earlier one, or stop one that is still queued or building                                    |
| `lk cloud env ...`                                                                                     | Manage production and preview environments (`create`, `update`, `wake`, `list`, `delete`)                                             |
| `lk cloud preview ...`                                                                                 | Run each pull request's version of the app at its own address (`setup`, `deploy`, `remove`)                                           |
| `lk cloud var ...` / `lk cloud secret ...`                                                             | Manage plaintext environment variables and envelope-encrypted secrets (`set --from-env`, `list`, `unset`)                             |
| `lk cloud domain ...`                                                                                  | Bind custom domains (`add`, `verify`, `list`, `remove`) with automated TLS                                                            |
| `lk cloud db ...`                                                                                      | Inspect managed Postgres and run on-demand backups or restores (`show`, `backups`, `backup`, `restore`)                               |
| `lk cloud notifications` / `notifications test` / `notifications apple-key ...` / `lk cloud users ...` | Inspect hosted notifications, send a test to your own devices, keep one Apple push key for all your apps, and manage hosted app users |
| `lk cloud test ...`                                                                                    | Configure per-environment Test & Seeding MCP, mint environment-bound test tokens, and print MCP client config                         |
| `lk cloud publish` / `lk cloud publications`                                                           | Build and upload store artifacts on a remote build worker using environment secrets                                                   |
| `lk cloud billing ...` / `lk cloud usage` / `lk cloud estimate`                                        | Preview plan cost, inspect monthly usage, and manage Stripe or Solana Subscriptions billing                                           |
| `lk cloud invite redeem <code>` / `lk cloud waitlist join`                                             | Redeem an operator invite code or join an invite-only cloud's waitlist                                                                |
| `lk cloud token ...` / `lk cloud org ...` / `lk cloud open`                                            | Create scoped CI tokens, manage organizations, or open the live HTTPS URL in a browser                                                |

<!-- {/cloudCommands} -->

An API token needs the `publish` scope to call `lk cloud publish`; the `deploy` scope alone doesn't publish to a store. The command uploads the source archive first, so the token needs `deploy` as well, as in `lk cloud token create ci --scope deploy --scope publish`.

Like `cargo`, `lk cloud` also dispatches external subcommands: any executable named `leptoskit-cloud-<name>` installed beside `lk` or on `PATH` can be run as `lk cloud <name> [ARGS]...` (for example `lk cloud platform up ...`, `lk cloud worker run ...`, or `lk cloud control serve ...` for self-hosted cloud operators). Check `lk cloud --help` and `lk cloud <subcommand> --help` for the commands your CLI version supports.

### Shipping a linked repository

When `[cloud].project` is set in `leptoskit.toml`, `lk deploy` targets LeptosKit Cloud. Linking a folder once with `lk cloud link <slug>` only writes the link into `leptoskit.toml` (`project`, and `organization` or a non-default `url` when needed); it does **not** install a workflow or turn on automatic deployment.

LeptosKit Cloud does not deploy from a Git push or merge by itself today: it deploys an uploaded source archive, so the newest commit in your repository only ships when something runs `lk cloud deploy`. To deploy on merge, add a release workflow to your repository that runs `lk cloud deploy` with a deploy-scoped token (`lk cloud token create ci-deploy --scope deploy`, stored as `LEPTOSKIT_CLOUD_TOKEN` in CI). Without that workflow, run `lk cloud deploy` (or `lk deploy`) yourself from the clean merged checkout; merging alone leaves production unchanged.

`lk cloud deploy` packs the current checkout, including uncommitted edits. With `--detach` it returns once the deployment is queued. It follows the build and rollout by default, but check the result yourself:

1. **Verify the newest deployment is live and ready.** `lk cloud deployments` lists deployments newest first. Confirm the highest-numbered deployment is `live` and is the release you sent (match the number printed by `lk cloud deploy` or CI). Source details are shown where Cloud has them — a rollback target or a Git commit when the source is Git — but an upload deployment may not name a commit; a previously live deployment that has been replaced is `superseded` in JSON and printed as `ran` in the human list, which may be eligible for rollback. A `live` state alone is not a health check: `lk cloud status` shows the hostname and whether each process is ready, and `lk cloud logs` (optionally `--since-minutes`, `--process`, or `--contains`) shows runtime errors. A queued deployment, a successful command exit, or a green CI job does not mean the new version is serving.
2. **Keep the previous live release serving on failure.** A failed rollout leaves the previously live deployment serving; check `lk cloud status` to confirm its processes are ready instead of assuming it is healthy. Do not roll back a healthy live deployment because a newer deployment failed or an unrelated app bug exists; fix the app and ship again.
3. **Roll back only when needed.** If the live release is unhealthy or wrong and an earlier deployment previously ran and is eligible for rollback, `lk cloud rollback <number>` starts a new deployment from that earlier one using its existing image (no rebuild). It is refused (`rollback_unavailable`) when that deployment was never live, its image is gone, or the database's migrations do not match. `lk cloud cancel <number>` only stops a deployment still queued or building; it does not change what is live.

You do not get Kubernetes credentials or direct administration of the managed database for a Cloud app. Schema changes ship as committed app migrations, and database operations use the supported CLI surface: `lk cloud db show`, `lk cloud db backups`, `lk cloud db backup`, `lk cloud db restore <backup-id> --confirm <project>/<environment>`, and `lk cloud env wake`. Put secret values in Cloud secrets (`lk cloud secret set <NAME> --from-env <VAR>` or stdin), never in the repository or `leptoskit.toml`. For managed Postgres TLS, Cloud sets `DATABASE_URL` and, when the cluster has its own authority, `PGSSLROOTCERT` (see [Managed Postgres](cloud/postgres.md#managed-postgres-tiers-backups-and-hibernation)); never disable certificate verification or copy/rotate the CA by hand.

There are no `lk cloud releases`, `lk cloud reconcile`, or `lk cloud db tls ...` commands. If a deployment cannot be fixed in the app — for example repeated builder or cluster unavailability, or a managed database certificate failure caused by the platform — contact your Cloud operator with the project, environment, deployment number and source metadata (a commit when recorded), deployment state, status summary, and the relevant log lines with secrets redacted.

<Callout kind="note" title="Secrets stay out of shell history">

`lk cloud secret set` never takes a secret value as a positional argument. Pipe the value over standard input (`printf '%s' "$VALUE" | lk cloud secret set STRIPE_KEY`) or pass `--from-env STRIPE_KEY`. Secret values are never printed back in JSON or logs. Secret values of eight bytes or more are hidden from runtime logs when a process prints one. A value you replace or remove after a process has started is not hidden in that process's logs until it runs the new release.

</Callout>

## A preview for every pull request

A preview is the app as a pull request would leave it, running at an address of its own. Whoever reviews the pull request opens it on their computer, or scans a code and uses it on their phone. If your project is on GitHub, one command sets this up:

```sh
lk cloud preview setup --from staging
lk cloud token create previews --scope deploy
gh secret set LEPTOSKIT_CLOUD_TOKEN
```

The first command writes `.github/workflows/preview.yml`. The other two make a token that can deploy the project and give it to the repository, with [GitHub's command line tool](https://cli.github.com). Commit the workflow, and from then on:

- **When a pull request opens or gets new commits**, its version is built and deployed to a preview called `pr-<number>`.
- **On the pull request**, one comment has the address, a code to scan, and a link to the app as it is in production, to compare. It says what is being built, which commit runs, and when a build failed.
- **When the pull request closes**, the preview is removed, with its database.

Each preview is an environment, so it has its own database if your app has one, starts empty, sleeps while nobody uses it, and counts towards your [usage](cloud/billing.md). `lk cloud logs -e pr-42` and every other command about an environment work on it.

`--from staging` gives each preview the variables and secrets of your `staging` environment that it doesn't have yet. Leave it out if your app needs none. A preview runs code that nobody has merged, so it can never get production's. What signs in to the app stores is left out too. If `staging` has the address of a database or a service of yours, the previews use that one as well.

<Callout kind="warning" title="A preview is public">

Anyone who has a preview's address can open it, as with any app you deploy. Don't fill one with real customers' data.

</Callout>

GitHub gives a workflow no secrets for a pull request from a fork, so those get no preview. To make one, check the pull request out, read it, and deploy it yourself.

### From your own computer or another CI

The workflow runs two commands that work anywhere:

```sh
lk cloud preview deploy --pr 42 --from staging --comment
lk cloud preview remove --pr 42 --comment
```

`deploy` ships what is in the folder, edits included, so an agent can show you its work before it commits. Without `--pr`, it finds the open pull request of the branch you are on. Without `--comment`, it only prints the address. To make a preview that has nothing to do with a pull request, name it: `lk cloud preview deploy -e new-checkout`.

To have an agent lead you through the change, with both versions side by side, start a [guided review](45-guided-reviews.md).

## Crash reports and usage analytics

To keep crash reports and skip usage tracking, open **Settings → Crashes and analytics**, turn off **Usage analytics**, then choose **Confirm and start collection**. Only an owner of the project's organisation can do this. Both switches start on for a new project, but nothing is collected until you confirm. Existing projects start off. Moving the project to another organisation stops both streams.

You can also apply the choices for a linked project from `leptoskit.toml`. For example, to collect only usage events and keep them for 30 days, use

```toml
[cloud.analytics]
enabled = true
retention_days = 30

[cloud.crashes]
enabled = false
```

For a project named `notes`, run `lk cloud project collection --confirm notes`. To change only the retention period, keep just `retention_days` under `[cloud.analytics]` and run `lk cloud project collection`. Omitted settings stay as they are. Editing the file or deploying the app never confirms collection. You can also edit the number of days in Settings.

By default, Cloud keeps usage events and performance metrics for 90 days from when the service first receives them. Device clocks and duplicate deliveries don't extend that period. Cloud cleans up stored data and live event caches hourly, even with collection off. Shortening the period can permanently delete older events and metrics.

The catalogue keeps event names, schemas, first and last occurrence times and cumulative usage counts after individual events expire. Crash reports follow their own retention policy and are free on every plan. Cloud counts newly stored usage events without charging for them.

These controls apply to apps connected to the managed collector. They don't install a client or change a self-hosted analytics service. On web, native and server clients, keep collection off until you have the user's consent and honour their opt-outs. A project's approval never replaces that consent.

## Notifications

An app that declares [the notifications service](notifications/readme.md) gets it hosted, with no process of its own to pay for or keep awake:

```toml
[services.notifications]
crate = "leptoskit_notifications"
version = "0.4"
trust = "first-party"
```

`lk cloud deploy` sees the registry crate `leptoskit_notifications` and builds no process for it. The environment becomes a tenant of its cluster's shared notifications service instead, which runs the same code with a database of the environment's own. Your app's code doesn't change: the same operations answer at `/_leptoskit/services/notifications/` on the environment's hostname and its verified domains, and the server's own calls reach the service the way they do under `lk dev`. Scheduled sends, retries and pruning keep running while a sleeping app is asleep.

Push credentials are environment secrets, under the names the service reads (the [push setup](notifications/push-setup.md) page says what each holds). The private keys can only be secrets:

```sh
lk cloud secret set LEPTOSKIT_NOTIFICATIONS_APNS_KEY_P8 < AuthKey_ABC123.p8
lk cloud var set LEPTOSKIT_NOTIFICATIONS_APNS_KEY_ID ABC123
lk cloud var set LEPTOSKIT_NOTIFICATIONS_APNS_TEAM_ID DEF456
lk cloud var set LEPTOSKIT_NOTIFICATIONS_APNS_TOPIC com.example.notes
lk cloud secret set LEPTOSKIT_NOTIFICATIONS_FCM_SERVICE_ACCOUNT < service-account.json
```

These settings go only to the notifications service, never to your app's processes, and a change needs no deployment: the service picks it up within a minute. The `secrets` list in `[services.notifications]` isn't needed in the cloud. `LEPTOSKIT_NOTIFICATIONS_WEB_PUSH_EXTRA_HOSTS` can't be set there, because the shared service decides which push hosts it sends to.

If your organisation has several apps for Apple devices, store the APNs key once instead. One key works for every app in an Apple team:

```sh
lk cloud notifications apple-key set --team-id DEF4567890 --key-id ABC1234567 < AuthKey_ABC1234567.p8
```

After that an app needs only its `LEPTOSKIT_NOTIFICATIONS_APNS_TOPIC`. An app with a key of its own keeps using that one, and an app that names another Apple team isn't given the shared key. No other organisation can use it, and nobody can read it back. `lk cloud notifications apple-key` shows which key is stored, and `lk cloud notifications apple-key remove` takes it away. You need to be an owner or an admin. A script needs an API token with the `shared_keys` scope, which does nothing else: `lk cloud token create push-key --scope shared_keys`.

`lk cloud notifications` says how it is going:

```text
Notifications: serving
Push providers: apns, fcm, web_push (with the key LeptosKit Cloud made)
Pushes this month (whole project): 1834
Database: ntf_0a1b2c3d4e5f60718293a4b5c6d7e8f9
```

Web push needs no setup: each environment gets a signing key of its own, and your web app [asks the service for the public half](notifications/push-setup.md#web-push-on-leptoskit-cloud).

A provider that is only half set up, such as an APNs key without its team ID, is off until you fix it, and gets a line of its own saying what is missing. The inbox and the other providers keep working. Its database isn't backed up on a schedule yet.

To see a push arrive, send yourself one:

```sh
lk cloud notifications test
lk cloud notifications test -e staging
```

```text
ok      LeptosKit Cloud serves this app's notifications
ok      You have an account in the app
ok      The notifications service took the test
ok      You have a device with notifications on
ok      A push provider took the push
  Browser or Android phone: sent
  Apple device: not sent: its registration has ended: open the app on it and turn notifications on again
```

It goes to your own devices and never to anyone else's. Sign in to the app with an address you have confirmed on LeptosKit Cloud, and turn notifications on there first. When something is wrong, the list stops at the step that failed and says what to do, and the command fails. An Android phone gets pushes the way a browser does when the app has no Firebase project, so those two share a name in the list. The text is always the same and shows nothing from your app. You need to be allowed to manage the app's users, and an API token can't send one. Each push a provider takes counts like any other.

Each push a provider accepts counts toward the `notification_pushes` line of `lk cloud usage`, over all of an organisation's projects. Every plan includes a monthly allowance of them, and a paid plan pays per 1,000 beyond it. On Hobby, pushes stop for the rest of the month once the allowance is used: `lk cloud notifications` says `Pushes are paused`, each push that would have gone out is kept as skipped with the reason `paused`, and everything else, the inbox and its live updates included, keeps working. Pushes start again on the first of the next month (UTC), or within a couple of minutes of the organisation moving to a paid plan. The few a service sends in the couple of minutes before it stops are free, up to the allowance again.

## Your app's users

An app with `[auth]` keeps its users in its own database, and the cloud reaches them through the app's own sign-in, so its rules and hooks still apply. Each environment's **Users** and **Organisations** pages in the console list them, and so does the CLI:

```sh
lk cloud users summary                     # how many, and how they sign in
lk cloud users list ana                    # search by address or ID, newest first
lk cloud users show ana@acme.com           # addresses, sign-in methods, devices, activity
lk cloud users disable ana@acme.com --reason "spam" --until 2027-01-31
lk cloud users impersonate ana@acme.com -e staging
```

`lk cloud users orgs` does the same for the app's organisations: `list` and `show` them (members, invitations, domains, single sign-on and its last test, directory sync, how members must sign in), `set-role` and `remove-member`, `setup-link` to send an organisation's IT admin a link that sets up its domains, single sign-on and directory sync, `revoke-setup-link`, and `delete`:

```sh
lk cloud users orgs show acme
lk cloud users orgs set-role acme bo@acme.com --role admin
lk cloud users orgs setup-link acme --email it@acme.com
```

A user is named by their ID or their address, an organisation by its ID or its slug, and `-e` picks the environment, production by default. Owners, admins and developers see users and organisations; developers change them only outside production; deleting a user or an organisation, or signing in as a user in production, is for owners and admins. Signing in as someone in production needs `--reason`, which the app's activity and the cloud's audit log keep.

A change needs a sign-in from the last five minutes. In a terminal, the command asks your browser to confirm it's you, as `lk cloud login --fresh` does, and goes on. In a script it stops with `reauthenticate`: run `lk cloud login --fresh` first.

An API token with the `users` scope reads them, so a script or an agent can look someone up: `summary`, `list`, `show` and `activity`, and `orgs list` and `orgs show`. Changing them stays a person's, because a token never signs in. Make one with `lk cloud token create support --scope users`.

The live release needs `leptoskit`'s `auth-platform` feature for the cloud to reach its users. Without it, the commands say so.

## Working with a team

Your first projects belong to your personal organisation. Make an organisation to share projects with other people:

```sh
lk cloud org create Acme
lk cloud org invite acme sam@example.com --role developer
```

The invitation is an email with a link. Someone's role in the organisation decides what they can do in all of its projects:

| Role          | What they can do                                                                                  |
| ------------- | ------------------------------------------------------------------------------------------------- |
| `owner`       | Everything, including the plan, renaming the organisation, and choosing other owners              |
| `admin`       | Everything but that: members, API tokens, and creating and deleting projects                      |
| `developer`   | Create projects, ship them, and change their environments, variables, secrets and domains         |
| `billing`     | See every project, and look after usage, the bill and the spend cap                               |
| `viewer`      | See every project, but never the values of secrets                                                |
| `contributor` | Nothing until they're given a project. They see only those projects, and not who else is a member |

### Give someone a role on one project

Someone can also have a role on a single project: `admin`, `developer` or `viewer`. It adds to their role in the organisation, and the stronger of the two counts. So a viewer of the organisation can be a developer on one project, and a role on a project never takes anything away.

In the console, open the project and choose **Settings**. **People** lists everyone who has a role on it, and everyone who sees it because of their role in the organisation. You can give a role, change one or take one back there. In the organisation's own settings, **Projects** lists the roles on all of its projects.

From a terminal, run these in the project's folder, or name it with `--org` and `--project`:

```sh
lk cloud project access                                     # who can see it, and why
lk cloud project grant sam@example.com --role developer     # give or change a role on it
lk cloud project revoke sam@example.com                     # take it back
```

Owners and admins of the organisation can do this for every project, and a project's own admins can do it for theirs. `lk cloud org access acme` lists every role on a single project in the organisation.

For someone from outside the team, such as a contractor, invite them as a contributor to the projects they'll work on. The console offers this when you give a role to an address nobody in the organisation has. From a terminal, one invitation can name several projects:

```sh
lk cloud org invite acme cy@example.com --role contributor --on web:developer --on docs-site:viewer
```

They have those roles as soon as they accept. To them, the organisation's other projects don't exist: they aren't listed, and asking for one says it isn't found.

An API token can never do more than the person who made it. When someone's role gets weaker, their tokens lose the same things.

### Move a project to another organisation

A project that started as your own can move to your team's organisation, with everything in it. In the console, open the project's **Settings** and use **Move to another organisation**. From a terminal:

```sh
lk cloud project transfer notes --to acme --confirm notes
```

What it runs keeps running, at the same addresses, and nothing restarts. Its environments, secrets, database, backups, domains and history move with it. You need to be an owner or admin of the organisation it leaves, and able to create projects in the one it joins.

A few things change:

- The new organisation's roles decide who can see it. Roles people had been given on the project are taken back, and API tokens bound to it are revoked.
- The new organisation pays for what it uses from then on. What it used before stays on the old organisation's bill.
- The first build after the move is slower, because an organisation's build cache is never shared.

The move waits for a deployment or backup that's under way, and is refused when the project doesn't fit the new organisation's plan. If that organisation already has a project with the same slug, `--slug` gives it another one there. The console asks for one in the same form.

### Logos and profile pictures

With several projects and organisations, names alone are slow to tell apart. Give each one a logo, and yourself a profile picture, and the console shows them beside the names: in the side rail, on the project cards, in the list of your organisations, in the members list and on the account button. Without one, the console shows the name's first letter.

- **A project's logo:** open the project's **Settings** and use **Upload a picture** under **Logo**. Its owners, admins and developers can change it.
- **An organisation's logo:** open the organisation's **Settings**. Only its owners can change it.
- **Your profile picture:** open your account page from the button in the top corner. Everyone in your organisations sees it beside your name.

Choose a PNG, JPEG, WebP or SVG file of up to 10 MB. The console makes it a square PNG 256 pixels across before it uploads it: a logo is shown whole, with clear space around it if it isn't square, and a photo is cut to its middle square. **Change** puts a new one in its place and **Remove** takes it away. A project's logo stays with it when it moves to another organisation, and your profile picture is removed if your personal organisation becomes someone else's.

A project you deploy without a logo gets one from the app itself. After `lk cloud deploy` or `lk cloud launch` starts a deployment, the CLI looks for the app's icon: `app.icon` or `[app.icons]` (the web's image), then `[app.icons.web].favicon`, then the first of `icon.svg`, `logo.svg`, `favicon.svg`, `apple-touch-icon.png`, `icon.png`, `logo.png` and `favicon.png` in the app's folder, its `assets` folder, or its `public` folder. A PNG at least 32 pixels a side or an SVG, of any shape, is drawn whole on a clear square like an uploaded logo, and the CLI says which file it used:

```text
Used assets/icon.svg as the project's logo. Change it in the project's settings.
```

It never replaces a logo, and once someone removes the project's logo a deploy doesn't bring one back; uploading a logo yourself starts over. An icon outside the project's folder, larger than 10 MB, or one that can't be drawn is skipped, and if it's the one `leptoskit.toml` names, the CLI says why in one line. Finding or sending the logo never fails or holds up the deployment, and `--json` output is unchanged. An SVG's drawing never reads other files it names.

## Configuring `[cloud]` in `leptoskit.toml`

Add a `[cloud]` table when you want version-controlled control over region, sizing, autoscaling, scale-to-zero, managed Postgres, object storage buckets, or platform-witnessed verification:

```toml
[cloud]
project = "notes"
# organization = "acme" # omit to use your personal organisation
region = "eu-central"

[cloud.database]
size = "shared" # shared Postgres; larger sizes ("s", "m", "l") are dedicated
backups = "daily" # "daily" or "continuous"

[cloud.storage.buckets.uploads]
public = false
max_size_gb = 20

[cloud.environments.production]
size = "s" # "xs", "s", "m", "l", or "xl"
min = 1 # minimum instances (0 with sleep = "when-idle")
max = 3 # horizontal autoscaling ceiling (up to 20)
sleep = "never" # "never" or "when-idle"

[cloud.environments.production.services.worker]
size = "xs"
min = 1
max = 2
sleep = "never"

[cloud.environments.staging]
size = "xs"
min = 0
max = 1
sleep = "when-idle"
```

With `sleep = "when-idle"`, your app stops when nobody uses it and the next request starts it again. Each deployment starts it once too, so a version that can't start fails the deployment instead of your first visitor, and the version before it stays live.

Every key in `[cloud]` is optional. Without `[cloud.environments.production]`, new apps start with a single `xs` process. See [Configuration](03-configuration.md#cloud) for the full schema reference.

## Verifiable deployments (recommended)

> **Not active yet:** LeptosKit Cloud accepts these settings but a deploy ignores them. It applies no egress allowlist, signs no witness attestation, and serves nothing under `/.well-known/leptoskit/` for your app, so don't rely on them for protection. `lk verify score` still gives points for the settings in `leptoskit.toml`, which makes the score of a Cloud app too high for now. The rest of this section describes what they will do.

For production apps on LeptosKit Cloud — especially open-source apps or apps handling sensitive user data — enabling `[cloud.verify]` alongside `[verify]` and `[lint] auditability = "strict"` is the **expected and recommended setup**. It is **opt-in** (`enabled = false` by default) so existing projects are not changed silently.

```toml
[cloud.verify]
enabled = true
mode = "witnessed" # "standard" | "witnessed" | "confidential"
repository = "https://github.com/example/notes"
require_reproducible = true
egress_allowlist = ["203.0.113.0/24"]
transparency_log = true

[verify]
repository = "https://github.com/example/notes"
deployment = "production"
origins = ["https://notes.example.com"]
deployment_keys = ["<64-hex-ed25519-public-key>"]

[verify.capabilities]
tracking = "none" # "none" | "first_party_consent" | "first_party" | "third_party"
egress = []
sri = true
strict_csp = true
receipts = true

[lint]
markup = "builder"
auditability = "strict"
```

What LeptosKit Cloud adds on top of self-signed deployment policies:

1. **Platform-witnessed builds & SLSA v1 provenance:** the cloud build worker builds from your public `repository`, checks deterministic double-build reproducibility when `require_reproducible = true`, and signs a DSSE witness attestation binding the commit to the deployed image digest and frontend manifest.
2. **Edge-owned attestation, transparency log & Trust Score:** LeptosKit Cloud serves `/.well-known/leptoskit/cloud-attestation.json`, `/.well-known/leptoskit/trust-score.json` (tagged `platform_witnessed`), and RFC 6962 Merkle transparency proofs from the platform edge, outside your application's control.
3. **Cluster egress & admission enforcement:** when `egress_allowlist` lists public CIDRs, Kubernetes `NetworkPolicy` replaces open internet egress with only those prefixes, and admission pins pods to exact attested image digests.
4. **Path to hardware attestation (`mode = "confidential"`):** schedules workloads onto confidential TEE nodes (AMD SEV-SNP, Intel TDX, or Contrast) behind TCP TLS pass-through (`IngressRouteTCP`), blocks `pods/exec`, and binds the active TLS session to hardware quotes via RA-TLS (available only on provisioned TEE clusters).
5. **Major Trust Score boost:** enabling `[cloud.verify]` unlocks up to **+22 points** (witnessed) or **+30 points** (confidential TEE + live RA-TLS) on the Deployment & Runtime Attestation pillar in `lk verify score`, compared to at most 4 points for self-hosted deployments without a platform witness.

Run `lk lint --deny-warnings`, `lk verify audit . --fail-on-dubious`, and `lk verify score . --min-score 80` before `lk deploy`, then verify the live origin with `lk verify live` or `lk verify score . --origin https://<your-domain>`. See [Verifying a release](30-verifying-releases.md#trust-score-measuring-how-trustworthy-an-analysis-is) for the full 100-point rubric and Axum `verification_router` wiring.

## Deploying from AI agents with `lk mcp`

`lk mcp serve` and `lk mcp http` expose read-safe, deploy-ready, and self-funding cloud tools alongside local DevTools and device controls so coding agents can verify schema health, redeem invites, inspect or prepare billing, wake hibernated environments, ship releases, and diagnose runtime logs without shell scraping:

<!-- {=mcpCloudTools} -->

| Tool                                  | What it does                                                                           |
| ------------------------------------- | -------------------------------------------------------------------------------------- |
| `cloud_estimate`                      | Estimates monthly cost from `[cloud]` in `leptoskit.toml` without deploying            |
| `cloud_deploy`                        | Archives source and triggers a rolling deployment to LeptosKit Cloud                   |
| `cloud_status`                        | Reads environment state, readiness, live URL, and replica health                       |
| `cloud_logs`                          | Fetches recent runtime logs for an environment                                         |
| `cloud_secrets_list`                  | Lists secret **names** only (never reveals secret values)                              |
| `cloud_test_status`                   | Reads an environment's Test & Seeding MCP policy, limits, and endpoint URL (read-only) |
| `cloud_invite_redeem`                 | Redeems an operator invite code for invite-only clouds                                 |
| `cloud_env_wake`                      | Wakes a hibernated preview or scale-to-zero environment                                |
| `cloud_billing_status`                | Checks current plan, usage metering, and payment status                                |
| `cloud_billing_solana_prepare`        | Builds an unsigned Solana Subscriptions transaction for wallet approval                |
| `cloud_billing_solana_verify`         | Verifies a signed Solana billing transaction on-chain                                  |
| `cloud_billing_solana_cancel_prepare` | Builds an unsigned Solana subscription cancellation transaction                        |
| `cloud_billing_solana_resume_prepare` | Builds an unsigned Solana subscription resume transaction                              |
| `db_check`                            | Validates Rust database schemas and migration drift before deploying                   |

<!-- {/mcpCloudTools} -->

<Callout kind="note" title="Agent security boundaries over MCP">

<!-- {=mcpCloudSecurityRules} -->

- **No secret exfiltration:** `cloud_secrets_list` returns key names only; secret values are never exposed over MCP.
- **No private keys:** Solana billing tools return unsigned transactions for an external wallet to sign — private keys never touch the CLI or MCP server.
- **Explicit URLs only:** Cloud tools never follow untrusted redirects or accept arbitrary override URLs outside configured `api_url` / `rpc_url` endpoints.
- **Authenticated HTTP transport:** `lk mcp http` binds to loopback (`127.0.0.1:7331` by default), requires a `0o600` bearer token from `$XDG_CONFIG_HOME/leptoskit/mcp-http.token` (or `~/.config/leptoskit/mcp-http.token`), enforces `application/json`, validates `Host`, and rejects browser `Origin` / `Sec-Fetch-Site` headers.

<!-- {/mcpCloudSecurityRules} -->

</Callout>

## Over-the-air updates (CodePush and desktop auto-updater)

LeptosKit Cloud manages both Wasm CodePush channels and full native desktop auto-updater feeds out of the box — set up a desktop project in **one command** with `lk updater init --org <org> --project <project> --github-repo <owner/repo> --with-codepush`:

- **Free desktop update feeds via GitHub Releases:** pass `--from-github --publish` (or `--github-release owner/repo@v<version>`) to `lk updater release`. LeptosKit Cloud serves the signed `manifest.json`, `/check/{target}/{version}`, staged rollouts (`lk updater rollout`), and kill switches while responding to artifact downloads with a `307 Temporary Redirect` straight to your GitHub Releases assets — **zero Cloud storage or egress**, with full client-side Ed25519 + SHA-256 + OS signature verification. Whenever you later want Cloud CDN hosting or `LKD2` binary deltas, omit `--from-github` without touching shipped apps.
- **Native desktop auto-updater (`/_leptoskit/updates/{org}/{project}/{env}/...`):** serves signed feeds for macOS, Windows, and Linux, enforces signed releases on macOS and Windows by default, and supports both zero-egress external forwarding (`--from-github` / `--github-release` / `--external-base-url`) and Cloud-hosted `Range`-resumable artifacts + `LKD2` binary deltas.
- **CodePush (`/_leptoskit/codepush/{org}/{project}/{env}/...`):** streams signed `.lkb` bundles and compact `LKD2` binary deltas directly with `200 OK` (zero redirects) to iOS, Android, macOS, Windows, and Linux apps (with in-app hot refresh on desktop). Publish with `lk codepush publish --cloud`.
- **Automatic cleanup:** configure per-environment retention with `lk updater retention --codepush-keep 3 --native-keep 2` so Cloud's background sweeper automatically prunes superseded releases and reclaims object storage, or run `lk codepush prune --cloud` / `lk updater prune --cloud` on demand.

See [Code push and desktop auto-updates](05-code-push.md#native-desktop-auto-updater) for one-step setup, full configuration, and self-hosted alternatives.

## Hosted CMS, official templates, and editorial tokens

When an app declares `[cms]` in `leptoskit.toml`, LeptosKit Cloud connects it to the always-on multi-tenant CMS Hub so collaborative Canvist editing, scheduled Content Releases, and Streamable HTTP MCP (`POST /api/{org}/{project}/{env}/cms-mcp`) keep running even while hobby environments scale to zero:

```sh
# Launch an official blog, docs, changelog, landing, or portfolio site without compiling locally
lk cloud launch --template blog --domain blog.example.com

# Eject the official template into a customizable Rust workspace whenever you need custom code
lk cloud eject blog

# Mint least-privilege CMS tokens isolated from deploy, secrets, publish, and billing
lk cloud token create content-bot --scope cms_draft
lk cloud token create editorial-ci --scope cms_read --scope cms_publish
```

If an organization reaches its monthly spend cap, Cloud CMS pauses writes with `402 Payment Required` while public reads and `/export` stay online so live sites stay fast and content remains portable. See [Dynamic content and CMS](48-cms.md) for typed `#[derive(cms::Slots)]` enums, instant caching, and workflow gates.

## Running your own LeptosKit Cloud (`lk cloud self-host`)

To host your own LeptosKit Cloud instance (control plane, build workers, notifications hub, and CMS Hub) on Hetzner Cloud or bring-your-own Linux SSH machines, scaffold a validated `cloud-platform.toml` and inspect its ordered provisioning plan:

```sh
# Generate cloud-platform.toml for a single Hetzner box, multi-node growth cluster, or existing SSH host
lk cloud self-host init --preset single-box --name my-cloud --domain cloud.example.com --apps-domain apps.example.com

# Preview the ordered provisioning plan (OpenTofu -> bootstrap -> add-ons -> control plane & workers)
lk cloud self-host up --config cloud-platform.toml --dry-run
```

Once your control plane is running, set `url = "https://cloud.example.com"` under `[cloud]` in any app's `leptoskit.toml` (or pass `--url` / `LEPTOSKIT_CLOUD_URL`) and use the exact same `lk cloud` and `lk deploy` workflow.

## Platform support

LeptosKit Cloud hosts your Rust server, web bundle, database, backend APIs, and over-the-air update feeds; every leptoskit client platform connects to that live HTTPS endpoint:

| Platform                             | How it works with LeptosKit Cloud                                                                                                                         |
| ------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **Web**                              | Served directly over HTTPS (SSR, CSR, or islands) from the deployed server and precompressed static assets.                                               |
| **iOS**                              | Connects to the deployed HTTPS RPC/auth and CodePush endpoints; store builds can be queued via `lk cloud publish` when a macOS worker pool is configured. |
| **Android**                          | Connects to the deployed HTTPS RPC/auth and CodePush endpoints; store builds can be queued via `lk cloud publish` on a configured publish worker.         |
| **macOS**                            | Connects to the deployed HTTPS RPC/auth, CodePush (in-app hot refresh), and signed native auto-updater feeds (`/_leptoskit/updates/...`).                 |
| **Windows**                          | Connects to the deployed HTTPS RPC/auth, CodePush (in-app hot refresh), and signed native auto-updater feeds (`/_leptoskit/updates/...`).                 |
| **Linux**                            | Connects to the deployed HTTPS RPC/auth, CodePush (in-app hot refresh), and native auto-updater feeds (`/_leptoskit/updates/...`).                        |
| **The terminal**                     | Connects to the deployed HTTPS RPC/auth endpoints.                                                                                                        |
| **HarmonyOS (experimental)**         | Connects to the deployed HTTPS RPC/auth endpoints; no HarmonyOS cloud build pool exists yet.                                                              |
| **Wear OS / watchOS (experimental)** | Watch surfaces run locally and can call deployed HTTPS endpoints where the host allows networking; no watch cloud build pool exists yet.                  |

## Where things stand

<!-- {=cloudLimits} -->

- **Live cluster validation:** end-to-end provisioning on live Hetzner, Cloudflare, S3/R2, and Stripe accounts is gated on operator acceptance runs (live gVisor isolation, sleep/wake traffic, live cluster backups, and Stripe checkout verification); Solana Subscriptions RPC compatibility is exercised against live Solana devnet, while mainnet production collections await operator launch.
- The Solana collector needs an operator-configured conversion between catalogue currency and token mint. It collects the catalogue base and any enabled metered usage within the signed period allowance.
- Shared Postgres supports on-demand backups and restores when the worker has a backup store. Dedicated sizes `s`, `m`, and `l` run in the environment namespace on clusters with CloudNativePG. Keep idle hibernation disabled for workloads with dedicated Postgres or SQLite volumes because hibernation removes that namespace.
- **Object storage & store publishing:** `[cloud.storage.buckets.<name>]` schema validation and static web-asset offloading are in place, while automatic per-bucket provisioning and live macOS App Store worker pools are still in progress.
- **Automatic Git deploys:** not built. The deploy API accepts uploaded source archives (Git and starter sources answer `source_unavailable`), so a push or merge does not deploy by itself; release CI must be a repository workflow that runs `lk cloud deploy`. `lk cloud link` only writes `[cloud]` in `leptoskit.toml`.

<!-- {/cloudLimits} -->
