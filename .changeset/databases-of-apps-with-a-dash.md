---
"leptoskit_cli": patch
---

# `lk db` finds the tables of an app with a dash

`lk new my-app --db` makes the crate `my-app_db`, but `lk db migration create` and the other database commands asked cargo for `my_app_db` and stopped with "cannot specify features for packages outside of workspace". They now use the crate that's there. Setting `crate = "my-app_db"` under `[db]` is no longer needed.
