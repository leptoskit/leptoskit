---
"leptoskit_admin_pages": minor
---

# The composer's audience card and operations

`Draft` gains `audience` (`AudienceFields`: the kind, the topic, a `Sentence` of `Clause`s, the condition written by hand, and pasted ids), `offered` (the first topics and attribute keys as `Choice`s), `estimate` (an `Estimate`, counted as a `Reach` or why not) and `most_people`.

`audience` holds the card's pure half: `write` renders a `Sentence` exactly as the service's `Condition` displays and parses it back, keeping the parser's byte offset; `sentence_of` maps a parsed condition back onto the builder when it fits; `target_of` and `fields_of` go between the card and a `SendTarget`; `people_of` checks pasted ids.

`ops` adds `ComposeEstimate` and `ComposeChoices`, and `ComposeSave` takes an optional `audience`, which saves the draft's target; without one, the draft keeps the target it has. `Compose` gains `estimate` and `choices`, and its `save` takes the audience. The crate now depends on `leptoskit_notifications` for the shared target and condition types.
