---
"leptoskit_notifications": minor
---

# Tell campaign sends from your server's, and count them

An admin listing what was sent needs to split the admin's campaigns from what your server sent itself, say how many sends a tab holds, and show each row's numbers without asking for a full report per send. All of it is computed from columns the service already has, so there's no migration.

- `SendFilter::from_origin(SendOrigin::Campaign)` lists only the sends a launched campaign made, and `SendOrigin::Server` only your server's own. A campaign's send is the one whose key starts with `campaign:`, the key `launch_campaign` gives it; `SendOrigin::of_key` says which a key is.
- `count_sends(filter)` counts the sends a filter matches, up to 10,000, with whether that's all of them.
- `send_counts(keys)` answers, for up to 100 idempotency keys at once, each send's progress and how many of its inbox rows were read, opened, dismissed or cancelled, in one query. Keys the service doesn't know are left out.
- `CampaignEntry` gains `launched_at` and `launched_by`, from the campaign's launch.

Both new operations are for your app's server only, like the rest of the history. Nothing existing changes.
