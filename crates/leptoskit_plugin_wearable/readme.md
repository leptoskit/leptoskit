# `leptoskit_plugin_wearable`

<!-- {=crateBadges|replace:"CRATE_NAME":"leptoskit_plugin_wearable"} -->

<p align="center">
  <a href="https://crates.io/crates/leptoskit_plugin_wearable"><img alt="crates.io" src="https://img.shields.io/crates/v/leptoskit_plugin_wearable.svg"></a>
  <a href="https://docs.rs/leptoskit_plugin_wearable"><img alt="docs.rs" src="https://docs.rs/leptoskit_plugin_wearable/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/blob/main/Cargo.toml"><img alt="MSRV" src="https://img.shields.io/badge/MSRV-1.95.0-blue.svg"></a>
  <a href="https://opensource.org/license/unlicense"><img alt="License: Unlicense" src="https://img.shields.io/badge/license-Unlicense-blue.svg"></a>
</p>

<!-- {/crateBadges} -->

<!-- {=p_wearableSummary} -->

Add `leptoskit_plugin_wearable` as a direct dependency and select the `wearable` plugin in `native.plugins`; guests enable the `guest` feature and reuse `guest::Wearable`. Provides direct on-watch live and passive biometric sensors across Wear OS (Health Services and Android `SensorManager`), watchOS (`HKWorkoutSession` and `CMPedometer`), and HarmonyOS Wearable.

<!-- {/p_wearableSummary} -->

Direct on-watch live and passive biometric sensors for Wear OS (Pixel Watch, Samsung Galaxy Watch / One UI Watch, and other Wear OS devices), Apple Watch (watchOS), and Huawei Watch (HarmonyOS Wearable).

- **Wear OS**: Wear Health Services (`PassiveMonitoringClient`, `MeasureClient`, `ExerciseClient`), Android `SensorManager` (`TYPE_HEART_RATE`, `TYPE_STEP_COUNTER`, `TYPE_LOW_LATENCY_OFFBODY_DETECT`), and an optional runtime-checked hook for the Samsung Health Sensor SDK when present on Galaxy Watch hardware. Heart rate asks for `BODY_SENSORS`, or for `health.READ_HEART_RATE` on [Wear OS 6](https://developer.android.com/training/wearables/versions/6/changes).
- **watchOS**: `HKWorkoutSession` + `HKLiveWorkoutBuilder` for live wrist metrics, `HKObserverQuery` + background delivery for passive updates, and `CMPedometer`.
- **HarmonyOS Wearable**: `@kit.SensorServiceKit` (`HEART_RATE`, `PEDOMETER`, `WEAR_DETECTION`) with `@kit.BackgroundTasksKit`.
