---
"leptoskit_admin_pages": patch
"leptoskit_analytics": minor
"leptoskit_router": minor
---

# Page views no longer store the page's address

Product analytics kept the full address of every page view, with its query, its title, and the full address of the page someone came from. Those can hold ids, names, and what someone searched for. Now a view says which route was shown, such as `/notes/:note`, and nothing about which note.

Name the route when the client starts:

```rust
web::init(web::Options {
	route: leptoskit_router::page_pattern::<Route>,
	..web::Options::default()
});
```

Until an app does that, its views are counted without a page. The service also drops addresses that arrive from older clients and scripts, so updating the service is enough to stop storing them. A script that records pages sends the route's pattern as `$lk_route`. It is stored as `$pathname`, so saved insights and filters keep working.

**Addresses that are already stored stay as they are.** To remove them, run this on the analytics database. It can't be undone, and top pages from before then are lost. On SQLite:

```sql
UPDATE events SET properties = json_remove(properties, '$."$current_url"', '$."$pathname"', '$."$title"', '$."$referrer"');
UPDATE sessions SET entry_url = '', exit_url = '', entry_pathname = '', exit_pathname = '';
```

On Postgres:

```sql
UPDATE events SET properties = (properties::jsonb - '{$current_url,$pathname,$title,$referrer}'::text[])::text;
UPDATE sessions SET entry_url = '', exit_url = '', entry_pathname = '', exit_pathname = '';
```

One load of a page also counted as two views in an app that uses `leptoskit_router`, because the router rewrites the page's history entry when it starts. A view now counts when the path changes, so changing only the query is no longer a view either. Expect page view counts to fall by about half for such apps, and bounce rates to rise to what they really are.

`Href::pattern` and `leptoskit_router::page_pattern` name a route without its parameters.
