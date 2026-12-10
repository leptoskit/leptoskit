# `leptoskit_plugin_ble`

<!-- {=crateBadges|replace:"CRATE_NAME":"leptoskit_plugin_ble"} -->

<p align="center">
  <a href="https://crates.io/crates/leptoskit_plugin_ble"><img alt="crates.io" src="https://img.shields.io/crates/v/leptoskit_plugin_ble.svg"></a>
  <a href="https://docs.rs/leptoskit_plugin_ble"><img alt="docs.rs" src="https://docs.rs/leptoskit_plugin_ble/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/blob/main/Cargo.toml"><img alt="MSRV" src="https://img.shields.io/badge/MSRV-1.95.0-blue.svg"></a>
  <a href="https://opensource.org/license/unlicense"><img alt="License: Unlicense" src="https://img.shields.io/badge/license-Unlicense-blue.svg"></a>
</p>

<!-- {/crateBadges} -->

<!-- {=p_bleSummary} -->

Add `leptoskit_plugin_ble` as a direct dependency and select the `ble` plugin in `native.plugins`; supported generated hosts discover it from Cargo metadata. Provides Bluetooth Low Energy GATT central scanning, characteristic subscriptions, and standard wearable sensor decoders (heart rate, HRV/RR-intervals, `SpO2`, temperature, cadence, cycling power) on iOS, watchOS, macOS, Android, Wear OS, and HarmonyOS.

<!-- {/p_bleSummary} -->

Bluetooth Low Energy (BLE) GATT central scanning, characteristic subscriptions, and pure-Rust standard Bluetooth SIG wearable decoders:

- Heart Rate Measurement (`0x180D` / `0x2A37`), including 8-bit/16-bit BPM, sensor contact, energy expended, and RR-interval series (1/1024 s resolution) with RMSSD calculation.
- Pulse Oximeter (`0x1822` / `0x2A5E`, `0x2A5F`) — `SpO2` % and pulse rate.
- Health Thermometer (`0x1809` / `0x2A1C`) — IEEE-11073 FLOAT temperature.
- Battery Level (`0x180F` / `0x2A19`).
- Running Speed & Cadence (`0x1814` / `0x2A53`).
- Cycling Power (`0x1818` / `0x2A63`).

Runs on iOS, watchOS, macOS (`CoreBluetooth`), Android and Wear OS (`BluetoothGatt`), and HarmonyOS / Huawei Watch (`@kit.ConnectivityKit`).
