# Summary

[Docs home](readme.md)

# Start here

- [How leptoskit works](overview.md)
- [Installation](guide/01-installation.md)
- [Creating a project](guide/02-creating.md)
- [Building and serving](guide/04-building.md)
- [Examples](examples.md)
  - [Running the examples](examples/run.md)

# Building UI

- [Shared components and Tailwind](guide/07-shared-components.md)
  - [Screen state](guide/shared/state.md)
  - [Use controls and scrolling](guide/shared/controls.md)
  - [Links, dialogs, and menus](guide/shared/overlays.md)
- [Component gallery](components/readme.md)
  - [Form controls](components/forms.md)
  - [Overlays and feedback](components/overlays.md)
  - [Navigation and layout](components/navigation.md)
  - [Rich content and data](components/content.md)
- [File routes](guide/10-file-routes.md)
- [Forms and validation](guide/19-forms.md)
- [Tables](guide/18-tables.md)
- [Virtualized lists](guide/17-virtualized-lists.md)
- [Toasts](guide/33-toasts.md)
- [Images and other assets](guide/36-assets.md)
- [Fonts](guide/42-fonts.md)
- [Localization](guide/19-localization.md)
- [Gestures](guide/38-gestures.md)
- [Foldable phones](guide/21-foldable-phones.md)
- [Home-screen and desktop widgets](guide/44-widgets.md)

# Platforms

- [Platform overview](platforms/readme.md)
- [Web](platforms/web.md)
- [iOS](platforms/ios.md)
- [Android](platforms/android.md)
- [macOS](platforms/macos.md)
- [Windows and Linux](platforms/windows-linux.md)
- [Terminal](platforms/tui.md)
- [Browser extensions](platforms/extension.md)
- [HarmonyOS](platforms/harmonyos.md)
- [Watch UIs](platforms/watch.md)
  - [Wear OS](platforms/wearos.md)
  - [watchOS](platforms/watchos.md)
- [Meta Quest](platforms/quest.md)
  - [Meta Horizon extension](platforms/horizon.md)
  - [Meta Quest / Oculus extension](platforms/oculus.md)

# Project structure

- [Code reuse across platforms](platforms/code-reuse.md)
  - [Platform-specific features](platforms/platform-specific.md)
  - [Desktop windowing and Electron concepts](platforms/electron.md)
- [Host projects](platforms/host-projects.md)
- [Runtime plugins](platforms/plugins.md)
  - [Plugin support matrix](platforms/plugin-inventory.md)
- [Several targets in one application](guide/34-application-targets.md)
- [Applications in one workspace](guide/33-workspaces.md)

# Motion and media

- [Animations (native and web)](guide/32-animations.md)
- [Scroll and entrance motion (web)](guide/32-motion.md)
- [Rive animations](guide/20-rive.md)
- [Playing sound](guide/34-audio.md)
- [3D scenes](guide/33-3d-scenes.md)
- [Game engine](guide/39-game-engine.md)
- [Augmented reality on phones](guide/34-augmented-reality.md)
- [VR and AR on headsets](guide/35-headsets.md)

# Accessibility

- [Accessibility basics](guide/15-accessibility.md)
- [Accessible components](guide/16-accessible-components.md)

# Backend and data

- [Server functions and RPC](guide/06-server-functions.md)
- [Fetching data](guide/11-fetching-data.md)
- [Sharing the RPC: clients for any language](guide/13-sharing-the-rpc.md)
  - [Queries and mutations](guide/sharing-the-rpc/queries-and-mutations.md)
  - [Generating clients](guide/sharing-the-rpc/clients.md)
  - [Host CLI downloads with your app](guide/sharing-the-rpc/cli-downloads.md)
  - [Live updates in generated clients](guide/sharing-the-rpc/live-updates.md)
  - [How the wire protocol is spoken](guide/sharing-the-rpc/wire.md)
  - [RPCs beside plain Axum routers](guide/sharing-the-rpc/axum-routers.md)
- [The database](guide/22-database.md)
  - [A database while you develop](guide/database/development.md)
  - [Links between tables](guide/database/links.md)
  - [Who may see and change what](guide/database/policies.md)
  - [Run your own code when rows change](guide/database/hooks.md)
  - [Shared and computed columns](guide/database/columns.md)
  - [Views](guide/database/views.md)
  - [Search text](guide/database/search.md)
  - [Places and shapes](guide/database/places.md)
  - [Similar meaning](guide/database/similar-meaning.md)
  - [Refetch what changed](guide/database/live.md)
  - [Tables that come from a library](guide/database/packs.md)
  - [When two accounts merge](guide/database/account-merges.md)
  - [Migrations](guide/database/migrations.md)
- [Real-time screens](guide/24-real-time.md)
  - [Long lists, a page at a time](guide/real-time/pages.md)
  - [Streams](guide/real-time/streams.md)
  - [Sign-in on a live connection](guide/real-time/signing-in.md)
  - [Offline and reconnecting](guide/real-time/offline.md)
  - [Several servers and limits](guide/real-time/servers-and-limits.md)
  - [Channels and presence](guide/real-time/channels.md)
- [Background work](guide/24-background-work.md)
- [Secret management](guide/secrets.md)

# Sign-in and identity

- [Sign-in](guide/23-sign-in.md)
  - [Sessions](guide/auth/sessions.md)
  - [Rules about the signed-in person](guide/auth/rules.md)
  - [Test sign-in](guide/auth/testing.md)
  - [Serve sign-in](guide/auth/serving.md)
  - [Build the sign-in screen](guide/auth/screens.md)
  - [Sign-in in the native apps](guide/auth/native.md)
  - [Two-step verification](guide/auth/two-step.md)
  - [Passkeys](guide/auth/passkeys.md)
  - [Passwords](guide/auth/passwords.md)
  - [Sign in with other sites](guide/auth/providers/readme.md)
    - [Google](guide/auth/providers/google.md)
    - [Apple](guide/auth/providers/apple.md)
    - [Microsoft](guide/auth/providers/microsoft.md)
    - [GitHub](guide/auth/providers/github.md)
    - [Facebook](guide/auth/providers/facebook.md)
    - [X](guide/auth/providers/x.md)
    - [Discord](guide/auth/providers/discord.md)
    - [LinkedIn](guide/auth/providers/linkedin.md)
    - [GitLab](guide/auth/providers/gitlab.md)
    - [Slack](guide/auth/providers/slack.md)
    - [Twitch](guide/auth/providers/twitch.md)
    - [Spotify](guide/auth/providers/spotify.md)
    - [Reddit](guide/auth/providers/reddit.md)
    - [Amazon](guide/auth/providers/amazon.md)
    - [Dropbox](guide/auth/providers/dropbox.md)
    - [Bitbucket](guide/auth/providers/bitbucket.md)
    - [Notion](guide/auth/providers/notion.md)
    - [Zoom](guide/auth/providers/zoom.md)
    - [TikTok](guide/auth/providers/tiktok.md)
    - [Yahoo](guide/auth/providers/yahoo.md)
    - [Any OpenID Connect provider](guide/auth/providers/oidc.md)
    - [Another leptoskit app](guide/auth/providers/leptoskit.md)
  - [Solana wallets](guide/auth/wallets.md)
  - [Merging accounts](guide/auth/merging.md)
  - [Sign-ups, bots, and limits](guide/auth/limits.md)
  - [Operators](guide/auth/operators.md)
  - [Organizations](guide/auth/organizations.md)
  - [Single sign-on](guide/auth/single-sign-on.md)
- [Sign in with your app (OIDC IdP)](guide/25-sign-in-with-your-app.md)

# Services and notifications

- [Services](guide/32-services.md)
  - [Product analytics](guide/40-product-analytics.md)
- [Notifications](guide/notifications/readme.md)
  - [Sending](guide/notifications/sending.md)
  - [The inbox](guide/notifications/inbox.md)
  - [Audiences](guide/notifications/audiences.md)
  - [Shaping messages](guide/notifications/shaping-messages.md)
  - [Push setup](guide/notifications/push-setup.md)
  - [Receiving on the device](guide/notifications/receiving.md)
  - [Delivery and troubleshooting](guide/notifications/troubleshooting.md)
  - [Campaigns](guide/notifications/campaigns.md)
  - [Privacy and data retention](guide/notifications/privacy-and-retention.md)
  - [Notifications reference](guide/notifications/reference.md)

# AI and agents

- [Connect AI agents with MCP](guide/43-mcp.md)
- [Interfaces from agents](guide/31-agent-interfaces.md)

# Quality and debugging

- [Testing](guide/08-testing.md)
- [Controlling devices, apps, and browsers](guide/19-controlling-devices.md)
- [Debugging with DevTools](guide/26-devtools.md)
- [Guided reviews](guide/45-guided-reviews.md)
- [Reading the runtime's log](guide/37-reading-logs.md)
- [Replaying crashes with traces](guide/43-trace-replay.md)
- [Linting](guide/23-linting.md)
- [Formatting](guide/12-formatting.md)

# Shipping and production

- [Choosing how to deploy](guide/39-choosing-how-to-deploy.md)
- [LeptosKit Cloud](guide/41-leptoskit-cloud.md)
  - [Plans, invites, and billing](guide/cloud/billing.md)
  - [Managed Postgres](guide/cloud/postgres.md)
  - [Test & Seeding MCP](guide/cloud/test-mcp.md)
- [Self-hosting a server](guide/24-deploying.md)
  - [Exporting deployment files](guide/deploying/export.md)
- [Code push (over-the-air updates)](guide/05-code-push.md)
- [Signing a release](guide/24-signing.md)
- [Publishing to the stores](guide/24-publishing.md)
- [Verifying a release](guide/30-verifying-releases.md)
- [Small bundles](guide/09-small-bundles.md)
- [Application performance (APM)](guide/27-analytics.md)
- [Run an admin for your site](guide/32-admin.md)
- [Security and scale](guide/16-security-and-scale.md)

# Reference

- [Configuration](guide/03-configuration.md)
- [Component API reference](reference/components.md)
- [The crates](reference/crates.md)
- [Component macros](reference/view.md)
- [CSS and Tailwind coverage](reference/css-coverage.md)
- [Benchmarks](benchmarks.md)
- [Configuration schema](reference/schemas.md)
- [RPC wire (LKW v1 and JSON)](rpc/wire.md)

# Contributing

- [Writing docs](guide/14-writing-docs.md)
- [Brand](brand.md)
