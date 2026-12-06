---
"leptoskit_auth": minor
"leptoskit": minor
"leptoskit_db": minor
---

# Operators page through accounts and see the app at a glance

`Operator::search_before` reads the next 50 accounts after the last one a search listed (`GET /auth/operator/accounts?q=&before=`). `Operator::sign_out_everywhere` ends every session an account has (`POST /auth/operator/accounts/{id}/sign-out`, `PlatformOperation::SignOut` for a platform). `Operator::summary` gives the app's sign-in at a glance (`GET /auth/operator/summary`, `AuthSummary`): its accounts, how many signed up and how many used a session in the last 30 days, and the ways in it offers.

`leptoskit_db` gains the `CountDistinct` total, `count(DISTINCT column)`, for `Query::aggregate`.
