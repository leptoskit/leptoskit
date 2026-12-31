# Real-time, Background Jobs, Notifications, Email, Analytics & Services

## Real-time live queries, channels & presence (`leptoskit_rpc` `live`)

- **Live queries:** Subscribe a screen to a query so commits on the server push incremental updates to every watching client (web, desktop, mobile) without manual WebSocket plumbing.
- **Channels & presence:** Broadcast ephemeral events (typing indicators, cursor positions, room presence) on typed channels with automatic cleanup on disconnect.
- **Optimistic UI:** Pair mutations with local optimistic updates so messages or board moves appear immediately and reconcile cleanly when the server acknowledges or rejects.

## Durable background jobs & actions (`lk jobs`)

- Define durable background jobs and scheduled actions in your backend crate; state persists in your SQLite or Postgres database with automatic retry backoff and dead-letter inspection.
- Manage jobs from the CLI:
  ```bash
  lk jobs list
  lk jobs retry <id>
  lk jobs cancel <id>
  ```

## Durable notifications & push (`leptoskit_notifications`)

Full-featured inbox + multi-provider push service:

- **Per-person live inbox:** Durable, idempotent per-recipient records with shared read/dismissed/opened state across devices, per-person localization, local wall-clock scheduled delivery, expiry, and category opt-outs.
- **Audiences & campaigns:** Target individuals, topics, boolean conditions over topics + person attributes + device platform/locale/timezone/app version, or everyone. Draft campaigns, dry-run audience counts, preview per-provider payloads, test-send (`send_test`) without writing, launch once, or cancel mid-fanout.
- **Push transports:** APNs (`.p8` key), FCM (service account), and Web Push (VAPID keypair) with durable per-endpoint retry honoring `Retry-After` and payload shaping/degradation.
- **Importing existing push tokens:** Use `ImportPushEndpoints { endpoints: Vec<ImportEndpoint> }` (`person`, `credential: PushCredential`, `device: DeviceDetails`).
- **Client enrollment:** Supported on web (Web Push), iOS/macOS (APNs), and Android (FCM); Windows, Linux, HarmonyOS, and watches can still read the live inbox over RPC.
- **Local banners:** Use `leptoskit_plugin_notifications` for immediate local banners on iOS, macOS, Android 26+, browser, and Linux (`Unavailable` on Windows).

## Transactional HTML email (`leptoskit_email`)

- Compose responsive HTML emails in Rust with typed components and send through configured SMTP or HTTP email providers (`Resend`, `Postmark`, `SES`, etc.).
- Describe the app's look once with `leptoskit::email::Brand::new(name, Color::hex(…))` (the `email` feature) and render the ready-made `leptoskit::email::templates` in it (`OneTimeCode`, `ActionLink`, `Welcome`, `Invitation`, `SecurityNotice`, `Reminder`, `Receipt`); `.email_brand(brand)` on the `AuthBuilder` puts it on every sign-in email.
- In tests, read a sign-in code with `mail.code()`: it is in the body, not the subject.
- Preview emails locally during `lk dev` without sending live mail.

## Product analytics (`leptoskit_analytics`)

- First-party, privacy-respecting pageviews, custom events, funnels, and retention stored in your own SQLite/Postgres database or separate `[services.analytics]` service.
- Respect user consent before installing browser capture; never record secrets or raw PII in event properties.

## Embedded admin console (`leptoskit_admin`)

- Run the site admin binary (`cargo install leptoskit_admin`, invoked via `lk admin serve --project ...`) or embed the admin console alongside your app for analytics, notifications, sign-in user management, and infrastructure oversight.

## Standalone services (`[services.<name>]`)

Split heavy or isolated workloads (analytics, notifications, media workers) into sibling services declared under `[services.<name>]` in `leptoskit.toml`:

- `lk services` (or `--json`) lists each service's source, port, database, public paths, volumes, and injected environment variables; pinned in `services.lock`.
- `lk dev` runs configured services alongside your app behind a local proxy.
- `lk db --service <name> ...` runs migrations and schema checks against a service's own database.
