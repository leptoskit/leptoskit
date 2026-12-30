---
"leptoskit_cli": patch
"leptoskit_testing": patch
---

# Read and use web pages in the newest Chrome on Android

Since version 158, Chrome on Android keeps what is on a web page from every program but a screen reader. `lk device snapshot` showed only its toolbar there, and no step found a button or an input on the page. LeptosKit now asks the page itself, over the connection that `chrome://inspect` uses: it reads headings, texts, buttons, inputs, drop-downs, boxes, and sliders, and types into the page in any language. A page's own question, such as "Delete this project?", stays open meanwhile, and what a form says about a wrong input is there to read as well.

Before version 158, a page that was opened five seconds after the first look could show its title and nothing else. It is read the same way now, without a trip to the home screen. Where an app's web view has no such connection, LeptosKit still makes that trip, and it no longer fails on Android 10 to 13.

In the Chrome of 2021 that the emulators of Android 11 and 12 come with, an input went missing from the snapshot once it was tapped, and text such as "Zoë" could not be typed into one. Both work now, there and in the versions since.
