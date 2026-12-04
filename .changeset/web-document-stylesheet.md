---
"leptoskit_native": patch
"leptoskit_testing_library": patch
---

# Adopt web scoped styles as constructed stylesheets

In a browser that adopts constructed stylesheets, the web renderer now adds each element's scoped styles to the document once, in stylesheets the document adopts, and selects them by a class the element carries. Before, every render wrote all the scopes it showed into its own `<style>` and named its root after that set, so a list that scrolled a row with a new look into view replaced the whole sheet, and the browser parsed it again and restyled every element. A render now builds the CSS of only the scopes the document has not seen, and puts them in a new small sheet: a rule added to a sheet the document already holds makes the browser analyse that whole sheet again and restyle the page, while a new sheet costs it only its own rules. Small sheets merge in pairs of like size, up to 256 scopes, so the document keeps a few dozen at most. The render's own `<style>` keeps the defaults, and adopted sheets come after it in the cascade, so the computed styles are the same as before on every arena screen.

In the arena's `autoscroll` scenario in headless Chromium, the page spends 21% less time in script and 72% less restyling than with one sheet that gains rules, and creating 1,000 cards in `mount` takes 3.9% less time. The `ticker` scenario is unchanged within noise.

A server render, and a browser without adopted stylesheets, writes every scope into the render's `<style>` as before. `leptoskit_testing_library` leaves the scope classes out of the markup it compares, as it already did for the scope attribute.
