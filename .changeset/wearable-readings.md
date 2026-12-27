---
"leptoskit_plugin_wearable": patch
---

# Correct what watches report

- On Wear OS 6, heart rate asks for `health.READ_HEART_RATE` instead of `BODY_SENSORS`, which apps that target Android 16 are no longer granted.
- Passive heart rates on Wear OS carry the time they were measured rather than the time the watch handed them over, which can be many minutes later.
- Live sessions on Apple Watch report the steps, floors, calories and distance added since the last reading, instead of the running total each time, and only the sensors that were asked for.
- Passive monitoring on Apple Watch passes on every new sample instead of the newest one, and keeps going in the foreground when background delivery is refused.
