---
"leptoskit_native": patch
"leptoskit_reactive": minor
---

# Preserve custom local executors when mounting native guests

`leptoskit_native::guest::mount` now installs the runtime's built-in local pool only when the guest has not already installed a custom thread-local executor, using the new `leptoskit_reactive::Executor::try_init_local_custom_executor`. Guests that install and poll their own local executor before mounting — such as the database and auth scaffolds' `tasks` pool — no longer lose query refetches, mutations, or sign-in tasks into the unpolled runtime pool.
