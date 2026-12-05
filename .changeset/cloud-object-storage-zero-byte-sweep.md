---
"leptoskit_cloud": patch
---

# Zero-byte sweeps keep the object-storage meter moving

An organisation whose stored bytes reached zero — its source archives expired and its logs were pruned — had its object-storage meter cursor frozen for the whole gap. When it uploaded again, the next sweep billed the returned bytes for up to a month, no matter how briefly it had stored them. Sweeps now advance every organisation's cursor, including those storing nothing, as often as the storage tick, so a zero-byte period is skipped and reappeared bytes are billed only from the moment they reappeared. Organisations returning after a storage gap see smaller object-storage lines on their next bill.
