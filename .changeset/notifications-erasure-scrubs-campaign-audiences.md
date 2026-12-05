---
"leptoskit_notifications": patch
---

# An erasure takes the person out of stored campaigns too

`forget_person` now also takes an erased person out of the recipients stored in `campaigns.target`, the same way it already scrubbed stored recurrences: a campaign draft that named them stops naming them, so their identifier no longer sits in storage indefinitely and no later launch of that draft — or of a copy of it — writes them a fresh notification. The draft keeps its other recipients, and a campaign left with nobody to send to stays what it is: launching it writes nothing. Targets that resolve through the registry at launch, such as topics and conditions, are unchanged; the erasure already emptied the registry.
