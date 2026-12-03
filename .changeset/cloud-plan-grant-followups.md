---
"leptoskit_cloud": patch
---

# Show no plan charge on a granted plan nobody pays

The usage report's plan charge is now the one in force. On a granted plan with no subscription, `plan_price` is `0` and isn't added to `total`, so the billing page no longer shows the plan's monthly price on a trial or other grant nobody pays for. With a subscription beside a grant on another plan, `plan_price` is the price of the plan the subscription pays for. Usage beyond the plan (`over`, and its part of `total`) is reported exactly as before.

A Solana collection reserved from a quote with overage in it is now refused as `stale_collection_quote` when a plan was granted for that month while the reservation waited on the chain, so overage a grant waives is never collected.

A grant put as a month turns is recorded for the month its row was made in: a grant whose mutation read the time just before midnight and wrote its row just after no longer waives the month before, and a sweep that read the time before midnight no longer records that month for a grant made after it.
