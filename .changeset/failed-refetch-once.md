---
"leptoskit_query": patch
---

# Ask once when invalidated data can't be read again

A screen that shows a query's data or error is built again by each answer. When its data had been invalidated and the refetch failed, for example because the server was down or refused it, every rebuild fetched again, and the screen kept asking for as long as it stayed open. The two seconds in which a new mount reuses the last fetch now count from a failed refetch, too, if it began after the invalidation and asked for all of the data. Invalidating the query again still fetches at once.
