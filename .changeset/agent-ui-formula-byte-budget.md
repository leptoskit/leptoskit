---
"leptoskit_agent_ui": patch
---

# Formulas are held to a total size, not just a step count

A formula such as `repeat(repeat(range(1000), 1000), 1000)` used to make the evaluator build each clone before any limit was checked, so a short formula in a document from an agent could ask the host for gigabytes of memory and crash the app. The evaluator now counts every value a formula builds against a total byte budget and refuses the formula, as a diagnostic, before anything is cloned or joined. The budget is the new `Limits::max_formula_bytes` field, 64 KiB by default (16× the largest value an input may hold), which you can raise or lower per `AgentUi`. Formulas that stay within the existing limits evaluate exactly as before.
