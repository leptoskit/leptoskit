---
"leptoskit_web": patch
---

# Show bold, italic and coloured runs under a strict style policy

Runs of a paragraph, `Text("").spans([…])`, looked plain in a browser when the site's policy has `style-src-attr 'none'`, because they carried a `style` attribute and that policy ignores those. A styled run now has a class with a rule in the page's stylesheet, as every other element does, and runs that look the same share one rule. Links in a run and the check of their addresses are as they were.

A stylesheet of your own that is more specific than one class, such as `.article a { color: … }`, now wins over the colour of a run, as it does for any other element.
