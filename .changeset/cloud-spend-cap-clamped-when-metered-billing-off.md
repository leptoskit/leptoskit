---
"leptoskit_cloud": patch
---

# A cap past the plan's holds only while metering is on

When metered billing is off for an organisation's billing provider (no Stripe meter events configured, or Solana overages disabled), the spend cap in force never exceeds its plan's own, even if a higher cap was stored while metered billing was on. Until now such a stored cap stayed in force after metered billing was turned off, letting usage run uninvoiced past the plan's ceiling. The stored cap is untouched: it applies again if metered billing comes back on.
