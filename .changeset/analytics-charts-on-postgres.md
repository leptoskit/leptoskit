---
"leptoskit_analytics": patch
---

# Analytics charts work on Postgres

An analytics service on Postgres stored events but answered most questions about them with "the database couldn't run a query": trends, funnels, retention, the web overview, the next page of events, and the people behind a chart. They now answer as they do on SQLite, and so do filters on properties and sessions.

Three mistakes are fixed on SQLite too. The web overview can be filtered by an event's property. The events list shows a person's id as a UUID, and its next page no longer skips events that share an instant with the last one.
