---
"leptoskit_cloud": patch
---

# A scale edit can no longer wake a suspended environment

An environment the spend cap or the plan's limits put to sleep stays asleep: editing its scale while it is suspended is refused with the same answer `wake_environment` gives, instead of queueing a release that restarted the environment's workload and cleared the suspension. A build that finishes after its environment was suspended fails the deployment instead of releasing past the suspension, and an applied release clears a suspension only when the release was allowed to end it (an idle hibernation). Raising the spend cap, upgrading the plan, or `wake_environment` remain the ways to bring a suspended environment back.
