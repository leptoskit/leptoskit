# Solana Kit for `LeptosKit`

<!-- {=crateBadges|replace:"CRATE_NAME":"solana_kit_leptoskit"} -->

<p align="center">
  <a href="https://crates.io/crates/solana_kit_leptoskit"><img alt="crates.io" src="https://img.shields.io/crates/v/solana_kit_leptoskit.svg"></a>
  <a href="https://docs.rs/solana_kit_leptoskit"><img alt="docs.rs" src="https://docs.rs/solana_kit_leptoskit/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/blob/main/Cargo.toml"><img alt="MSRV" src="https://img.shields.io/badge/MSRV-1.95.0-blue.svg"></a>
  <a href="https://opensource.org/license/unlicense"><img alt="License: Unlicense" src="https://img.shields.io/badge/license-Unlicense-blue.svg"></a>
</p>

<!-- {/crateBadges} -->

<!-- {=solanaKitSummary} -->

Explicit leptoskit RPC transports and optional wallet controls for off-chain Solana Kit clients. Interpreted Wasm guests use typed clients while the native host owns network connections, signing sessions, and platform access; published in lockstep with leptoskit.

<!-- {/solanaKitSummary} -->

This adapter is published on crates.io in lockstep with `LeptosKit`, so use the version that matches your `LeptosKit` release. For a source build, scaffold your app with `leptoskit new --sdk-path /path/to/leptoskit my_app` and depend on `solana_kit_leptoskit` from that same checkout. If your app also depends directly on Solana Kit crates, use compatible crates.io versions matching the `LeptosKit` workspace so shared Rust types keep one Cargo identity.

Set `default-features = false` on direct dependencies on `solana_kit_client`, `solana_kit_native`, and `solana_kit_browser`. This keeps the SDK's `arbitrary-precision` feature off the app's shared `serde_json` dependency.

With these settings, transaction metadata exposes the exact `ui_amount` number token through `UiAmountNumber::as_str()`. Serializing that number to JSON writes the original token.

## HTTP, REST and WebSocket

Enable `guest` only for interpreted `LeptosKit` Wasm, never browser Wasm. Construct `GuestHttp::new("balance-service")`, then use the ordinary public Kit `Client`. The application owns its local executor, exports `leptoskit_poll`, and routes its single upstream `Events` receiver. The adapter never takes that receiver.

Enable `host` in the installed native application. `HttpDriver` borrows your actual `WasmHost` for construction, installation, draining and completion delivery. It owns service and task state; `next_completion().await` retains no interpreter borrow. `HttpHost` owns a host and this same driver for headless callers. Install named services using preconfigured `NativeHttp` values and explicit grants before starting the guest. Service names select fixed host destinations, TLS roots, authentication and deadlines. Guest bytes contain no endpoint or headers. Independent host ceilings bound concurrent work, request bytes and response bytes.

After every guest entry point, call `drain` and route its returned unrelated requests/cancellations. Await `next_completion` in the application's event loop, then pass the opaque owned `HttpCompletion` to `deliver` with a short host borrow. The owning `HttpHost` performs both operations together. This wakes the actual upstream registered guest wakers and application poll export. When `Routed::guest_woken` is true, drain again before awaiting native work. Keep other event sources in the same application-owned `select!` loop. Do not replace the bound host's plugin bridge. Driver operations check both the actual interpreter and Bridge identities, including after a Bridge transplant. An idle driver wait remains Pending. Joining releases job capacity before returning the completion; dropping that completion abandons delivery without retaining a job. `shutdown().await` closes admission, aborts and joins native work. The driver leaves your interpreter alive; `HttpHost` then unloads its interpreter. Drop aborts work as a last resort; only awaited shutdown proves that accounting and native resources have terminated.

The socket extension uses `GuestWebSocket` and `SocketDriver` with the same application-owned Events receiver and short host borrows. `GuestSubscriptionSocket` connects that actual socket to the client `Session`; route events through `Session::socket_mut().route` between polls. Incoming text and binary use the same bounded native parser and guest queue. Existing OPEN/SEND/CLOSE method IDs and OPENED/TEXT/ENDED events remain unchanged. Binary uses additive event kind 4. Outbound commands remain text. A complete close Call observes the native actor join; Drop cancels outstanding work and the host must still drain and join it.

The REST adapter provides `GuestRest<D>` and `HttpDriver::install_rest`. The application binds provider destinations to named host services. Each service owns a fixed `NativeRest<()>` root and caller policy. Additive method1 carries a bounded version1 REST request; original method0 and its wire remain unchanged. Guest bytes carry no endpoint or headers. REST shares existing call ownership, Events routing, completion identities, retained capacity through native join and awaited driver shutdown. The REST request cap includes its complete binary frame, while the existing RPC cap still applies to its JSON body.

## Optional wallet controls and Android platform

Enable `wallet-ui` for an accessible wallet picker/status view and bounded action channel. Native buttons provide the platform's keyboard semantics. The view uses opaque choice identities, actual account metadata and a 44-pixel minimum control height. Applications own focus restoration and must verify it on each platform.

Browser bundles can enable `wallet-browser-ui` and construct `BrowserWalletView` from real `WalletDiscovery`. Poll its short-borrow `poll_update` on the existing local executor and render each returned element. The owner observes registry and controller changes while wallet prompts remain pending; cancel invalidates local authority and disposal releases subscriptions. This browser feature requires a Window. It is not a wasmi wallet backend.

For Android interpreter bundles, enable `wallet-platform` in the guest. `GuestWalletPlatform` exposes actual availability, validated local-v1 association Intent launch and bounded host entropy. An already launched external Activity cannot be undone by local cancellation. The native plugin and immutable bridge reply own temporary entropy buffers; erasing the guest's copy does not promise bridge allocator erasure.

The Android platform plugin is unavailable on desktop and iOS. Select the local wallet explicitly there; no MWA capability is advertised.

Add the adapter alongside `leptoskit_bridge_ffi` in the native host's `Cargo.toml`, matching your `LeptosKit` version (or using `path = "/path/to/leptoskit/crates/solana_kit_leptoskit"` for a source checkout):

```toml
solana_kit_leptoskit = { version = "0.4", features = ["wallet-host"] }
```

In the interpreted guest's manifest, depend on the same version (or checkout path) with `wallet-session`, and add `wallet-ui` if your app uses the picker or signing approval views. Add the wallet service to the existing plugin list in `leptoskit.toml`.

```toml
[native]
plugins = ["solana-wallet"]
```

The generated Android host installs `wallet_service::from_app_dirs`, copies the Android Kotlin from both this crate and the resolved `solana_kit_native` dependency, and adds the `solana-wallet` intent query. The Rust service owns `solana-wallet-session`; the Kotlin wrapper owns `solana-wallet-platform`. The generated macOS and iOS hosts install the session service for the local wallet. Android's installed wallet handover is available only on Android.

`GuestMobileWallet::connect_android` retains a real pending bridge lease while it creates an association, waits for its correlated URI event, launches the Android wallet and connects the existing `NativeMobileWallet`. The application supplies its single Events receiver and forwards unrelated events intact. Dropping the lease cancels native state even between operations or during Android handover. No second WebSocket or MWA protocol implementation is added.

`GuestLocalWallet::create` selects real native entropy and creates an in-memory key. `load`, `save` and `backup` require explicit application actions. The guest never receives private bytes. `sign_with_approval` waits for the actual approval future before submitting signing work. `local_signing_approval` binds real native Approve/Reject button actions to a non-reused review identity. Persistence uses a canonical host-selected app sandbox root and a private `0700` child directory. Guest input never selects a file path. Loads reject leaf symlinks with `O_NOFOLLOW`, nonregular/oversized files and permissive modes. Saves reuse the private `0600`, atomic no-overwrite writer. The host must keep its sandbox root trusted; this is not a hostile same-user directory-race defense. Desktop Unix, Android and iOS use this path. Other systems fail explicitly rather than writing an insecure file. The separate private copy remains inside the app; it is not an off-device recovery backup and can be lost on uninstall. No automatic export or silent overwrite occurs.

`WalletService` owns one finite command mailbox, one native runtime thread and one session/key authority. Cancellation advances its generation, destroys active private state and rejects stale delivery. `AppService::close` stops admission and returns an owned future that joins the worker before Ready, including errors. Use the framework's `ClosingApp` scheduler for replacement/unload. Drop signals cancellation; it cannot itself await join. Original native causes remain in the bounded `WalletFailures` journal available to custom native owners. Bridge errors remain the framework's fixed codes; no secret or peer text enters UI diagnostics.

For a composite app, one `AppService` owns raw Bridge draining and a retained `ServiceWork` queue. Each turn appends fresh work after retained work, then passes that fixed batch through `HttpDriver::route`, `SocketDriver::route` and `WalletService::route`. Their leftovers have visited every SDK owner and can return to the framework in order. Drain requests created by guest wakes into the next turn. Bound the loop to 32 turns, retain its unprocessed next batch and wake the app before yielding. Poll native completion waits after admissions so new jobs register their wakers before the app waits.

Each route method consumes its supplied batch. Choose the composite loop or wallet-only `AppService::poll` as the draining owner for the service lifetime. The standalone poll owns its own bounded drain loop and retained overflow. The app's one `ServiceClose` must await every driver's shutdown before `ClosingApp` finishes, including when one shutdown reports an error.

This adapter is for off-chain clients. Use Pina or the official Solana program libraries for on-chain code.
