---
"leptoskit_cloud": patch
---

# Redeeming a cloud invite needs a live owner's membership

`redeem_cloud_invite` found a personal organisation through its `personal_owner` marker alone, which outlives the membership: someone a co-owner had removed, or demoted below owner, still got the organisation's summary with a fabricated owner role, and a plan-carrying invite was applied to it. Redemption now checks the caller's membership and its role as they stand, and is refused — naming nothing of the organisation — when they are no longer its live owner. An organisation left without any owner stays out of reach this way.
