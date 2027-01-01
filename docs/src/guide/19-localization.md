# Localization

An app that speaks several languages needs more than a dictionary. "1 item" and "2 items" differ in English; Polish has four forms, Arabic six, and Japanese one. A price and a date are written differently in every country. A message with a name in it is a method with a parameter, not a string with a hole. And when the user switches language, every piece of text on screen has to follow.

leptoskit handles this the way Flutter's `gen_l10n` does. Your messages live in one ARB file per locale, and `leptoskit l10n` writes `src/l10n.rs` from them: a `Messages` trait with one method per message, typed by the message's placeholders, implemented once per locale. A component reads its text through a reactive handle, so this is all a translated, pluralised, re-rendering label takes:

```rust
let l10n = use_l10n();
Text(move || l10n.cart_items(count.get()))
```

A message that does not exist, a placeholder that is missing, or a number passed where a name belongs is a compile error, not a blank label in production. The module is ordinary Rust, so the same code runs on web, iOS, Android, macOS, Windows, Linux, and HarmonyOS (experimental); only where the user's preferred locales come from differs per platform, and that is covered below.

```text
my_app/
├── leptoskit.toml          [l10n]
├── locales/
│   ├── en.arb              the template: every message, with its placeholders
│   ├── pt-BR.arb           a translation; missing messages fall back to en
│   └── ar.arb
└── src/
    ├── lib.rs              mod l10n;
    └── l10n.rs             generated, committed
```

[`examples/postcard`](https://github.com/leptoskit/leptoskit/tree/main/examples/postcard) is a complete app built this way: a postcard in English, Polish, Arabic laid out right to left, Japanese, and a half-translated Brazilian Portuguese, with a gauge that shows the plural form each language picks for the same number.

## Set up translations

<Steps>

### Add the runtime crate

The generated module calls into `leptoskit_l10n`, so the app depends on it directly, the way it depends on `leptoskit_router` for file routes. Turn on its `web` feature in web builds to read the browser's languages.

```toml
[dependencies]
leptoskit_l10n = "0.5.2"

[features]
web = ["leptoskit/web", "leptoskit_l10n/web"]
```

The `leptoskit` meta crate also re-exports the runtime as `leptoskit::l10n` behind its `l10n` feature, but the generated module names `leptoskit_l10n` itself, so keep the direct dependency.

### Turn it on

An `[l10n]` table in `leptoskit.toml` enables message generation, even when it is empty. These are the defaults:

```toml
[l10n]
dir = "locales" # the ARB files, one per locale
output = "src/l10n.rs" # the generated module
template = "en" # the locale whose file defines every message
```

### Write the template

Create `locales/en.arb`. The template defines every message the app has and, through `@key` entries, what each placeholder is. Keys are written the way Flutter writes them, in camel case, and become snake case methods.

```json
{
	"@@locale": "en",
	"appTitle": "Field Notes",
	"greeting": "Hello, {name}!",
	"@greeting": {
		"description": "Shown at the top of the home screen.",
		"placeholders": {
			"name": { "type": "String", "example": "Ana" }
		}
	},
	"cartItems": "{count, plural, =0 {Your cart is empty} one {# item in your cart} other {# items in your cart}}",
	"@cartItems": {
		"placeholders": {
			"count": { "type": "int" }
		}
	},
	"pronoun": "{gender, select, female {she} male {he} other {they}}"
}
```

### Generate the module

```bash
leptoskit l10n
```

It writes `src/l10n.rs` and lists every locale with how complete it is, then every message with the method it became:

```text
wrote src/l10n.rs
   en     en.arb     template, 4 messages
   pt-BR  pt-BR.arb  3 of 4 translated; missing pronoun
   appTitle   app_title() -> &'static str
   cartItems  cart_items(count: i64) -> String
   greeting   greeting(name: &str) -> String
   pronoun    pronoun(gender: &str) -> String
```

Declare the module in `src/lib.rs` and commit it. A fresh clone compiles with plain `cargo build`, and rust-analyzer sees the methods and their documentation, which carries each message's text.

```rust
mod l10n;
```

`leptoskit dev`, `leptoskit build`, and native builds regenerate the module before compiling and write it only when the messages changed, so after editing an ARB file you only run `leptoskit l10n` yourself when you want to see the listing. In CI, fail when someone forgot to commit the result:

```bash
leptoskit l10n --check
```

### Provide the translations

Where the app starts, create an `L10n` from the locales the user prefers and provide it to the tree. `L10n::new` picks the supported locale that serves those preferences best and falls back to the template when none does.

```rust
use leptoskit::prelude::*;
use leptoskit_l10n::Locale;

use crate::l10n::L10n;

#[component]
pub fn App(preferred: Vec<Locale>) -> Element {
	L10n::new(&preferred).provide();
	Home::builder().build()
}
```

The preferred locales come from the platform:

<Tabs>
<Tab label="Browser">

With the `web` feature, `browser_locales` reads `navigator.languages`, best first. Without the feature, and outside a browser, it returns an empty list, so shared code can call it on every platform. Turn `web` on for browser builds only: a native app's wasm guest has no browser to ask.

```rust
let preferred = leptoskit_l10n::browser_locales();
```

</Tab>
<Tab label="Server">

A server-rendered page should come out in the language the browser will hydrate it in. `accept_language` turns the request's `Accept-Language` header into the same ordered list the browser would give:

```rust
use leptoskit::reactive::use_context;
use leptoskit_l10n::accept_language;

let preferred = use_context::<http::request::Parts>()
	.and_then(|parts| {
		let header = parts.headers.get(http::header::ACCEPT_LANGUAGE)?;
		Some(accept_language(header.to_str().ok()?))
	})
	.unwrap_or_default();
```

</Tab>
<Tab label="Native">

Turn on `leptoskit_l10n`'s `native` feature, which `leptoskit`'s `guest` feature does for you, and select the `localization` plugin as described in [runtime plugins](../platforms/plugins.md). Every generated app registers it: iOS, Android, macOS, Windows, Linux, the terminal, and HarmonyOS.

`native_locales` then asks the device, best first. The answer comes just after the app starts, so start on the template locale and switch when it arrives:

```rust
use leptoskit_l10n::native_locales;

use crate::l10n::L10n;

#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_main() {
	let l10n = L10n::new(&[]);
	leptoskit::guest::mount(move || {
		l10n.provide();
		Home::builder().build()
	});
	leptoskit::guest::spawn(async move {
		l10n.set_preferred_locales(&native_locales().await);
	});
}
```

The list is empty in a host you wrote yourself that doesn't register the plugin, and an empty list changes nothing. For the time zone, 24-hour clock, and first day of the week, read `leptoskit_plugin_localization::guest::Localization` yourself.

</Tab>
</Tabs>

An empty list starts the app on the template locale, which is also the right choice when the app remembers the user's own pick and sets it afterwards.

### Read messages in components

`use_l10n` returns the handle an ancestor provided. It is `Copy`, like a signal, and every message is a method on it. Reading a message inside a closure tracks the locale, so the view renders again when the locale changes.

```rust
use leptoskit::prelude::*;

use crate::l10n::use_l10n;

#[component]
pub fn Cart(count: RwSignal<i64>) -> Element {
	let l10n = use_l10n();
	View()
		.class("gap-2 p-4")
		.child(
			Text(move || l10n.app_title()).class("text-2xl font-bold"),
		)
		.child(Text(move || l10n.greeting("Ana")))
		.child(Text(move || l10n.cart_items(count.get())))
}
```

Read every message inside a closure, even one without placeholders: `Text(l10n.app_title())` reads the title once when the view is built and keeps showing the old language after a switch.

A message without placeholders returns `&'static str`; one with placeholders returns a `String`. `Text` takes a closure that returns either. Rust infers `3` as the `i64` that `cart_items` takes, so counts read as plainly as `l10n.cart_items(3)`.

### Let the user switch

`set_locale` switches to the supported locale that best serves the one given, `set_preferred_locales` does the same for a whole list, and `supported_locales` lists every locale with a file, the template first: everything a language menu needs.

```rust
use leptoskit::prelude::*;

use crate::l10n::use_l10n;

#[component]
pub fn LanguageMenu() -> Element {
	let l10n = use_l10n();
	View().class("flex-row gap-2").children(
		l10n.supported_locales()
			.iter()
			.map(|locale| {
				let tag = locale.to_string();
				let choice = locale.clone();
				Button(tag).on_press(move || l10n.set_locale(&choice))
			})
			.collect::<Vec<_>>(),
	)
}
```

To remember the choice, store the tag with the `store` runtime plugin or `leptoskit_use`'s storage hooks and pass it as the preferred locale at the next start.

### Translate the built-in components

A few components say a word you don't pass them: the buttons of a `Pagination`, the one that closes a `Sheet`, the names screen readers use for a `Breadcrumb` and for toasts, what a `ComboBox` says of its list, what screen readers say of an `ActivityIndicator` without a label, and what TalkBack calls a link, a tab and a half-ticked `Checkbox`. They are English until the app provides its own, next to its translations:

```rust
use leptoskit::prelude::*;

use crate::l10n::use_l10n;

#[component]
pub fn Home() -> Element {
	let l10n = use_l10n();
	provide_component_labels(move || ComponentLabels {
		previous: l10n.previous().to_owned(),
		next: l10n.next().to_owned(),
		close: l10n.close().to_owned(),
		..ComponentLabels::default()
	});
	Screens::builder().build()
}
```

The closure runs whenever one of these components is built, so one that sits inside a closure of the view changes with the language.

Other components take their words where you use them: `TableLabels` for a table, `back_title` and `menu_title` on the router's navigators, and the `Messages` trait of `leptoskit_auth_ui` for the sign-in screens.

### Say which language the screen is in

A screen reader needs to know the language to pick a voice, or it reads Arabic with an English one. Name it on the outermost element, along with the way it runs:

```rust
use leptoskit::prelude::*;

use crate::l10n::use_l10n;

#[component]
pub fn App() -> Element {
	let l10n = use_l10n();
	View()
		.language(l10n.locale())
		.direction(l10n.locale().direction())
		.child(Home::builder().build())
}
```

On the web the element gets HTML's `lang` attribute, which also picks the quotation marks, the hyphenation and the shapes of Chinese and Japanese characters. If it is the outermost element of a server-rendered page, `<html>` gets the same language, so set `ShellOptions::lang` only for pages that name none. In generated iOS and Android apps VoiceOver and TalkBack get it, also for what a dialog or a menu holds. The screen readers of macOS, Windows and Linux choose a voice themselves.

Words in another language name their own: `Text("Per aspera ad astra").language("la")`.

### Lay out right-to-left languages

Arabic, Hebrew, Persian and Urdu run from right to left: a row starts at the right edge, and so does a line of text. The `direction` of the outermost element says which way, and everything inside follows.

`Locale::direction` knows every language written right to left, and that a language such as Punjabi changes script with its region. On the web the element gets HTML's `dir` attribute; on native platforms leptoskit passes the direction down to the layout, the text and the platform's own controls.

Some styles should mirror with the text and some should not. Name an edge by where a line starts or ends when it should:

| Mirrors                                         | Stays put                                       |
| ----------------------------------------------- | ----------------------------------------------- |
| `ms-4`, `me-4`                                  | `ml-4`, `mr-4`                                  |
| `ps-4`, `pe-4`                                  | `pl-4`, `pr-4`                                  |
| `start-0`, `end-0`                              | `left-0`, `right-0`                             |
| `border-s`, `border-e`                          | `border-l`, `border-r`                          |
| `rounded-s-lg`, `rounded-e-lg`, `rounded-ss-lg` | `rounded-l-lg`, `rounded-r-lg`, `rounded-tl-lg` |
| `text-start`, `text-end`                        |                                                 |

`rtl:` and `ltr:` cover what no edge describes. Arabic letters join up, for example, so a heading with wide letter spacing should drop it:

```rust
Text(l10n.title()).class("tracking-widest rtl:tracking-normal")
```

A picture never mirrors by itself. For an arrow that should point the other way, choose the image from `l10n.locale().direction().is_rtl()`.

Something inside that always runs one way sets its own direction. An email address or a phone number in an Arabic screen reads left to right: `Text(email).direction(Direction::Ltr)`.

</Steps>

## Writing messages

A message is text with placeholders, plurals, and selects, in the subset of ICU MessageFormat that ARB files use.

### Placeholders

`{name}` in a message becomes a parameter. Its type comes from the template's `@key` entry, or from how the message uses it:

| In `@key` → `placeholders` | Parameter  | When it is the default                                         |
| -------------------------- | ---------- | -------------------------------------------------------------- |
| `"type": "String"`         | `&str`     | a placeholder that is shown or matched                         |
| `"type": "int"`            | `i64`      | a placeholder that is counted by a plural, or `{n, number}`    |
| `"type": "num"`, `double`  | `f64`      | a price, a percentage, or a number with digits after the point |
| `"type": "DateTime"`       | `DateTime` | `{when, date}` and `{when, time}`                              |

The `description` of an `@key` entry becomes the method's documentation, above the message's text. Other keys there, such as `example`, are for translators and translation tools; leptoskit leaves them alone. Parameters follow the order in which the template first uses them.

### Numbers, money, and dates

`1,234.5` in English is `1.234,5` in German, `1 234,5` in French, and `١٬٢٣٤٫٥` in Egypt. Say what a placeholder is, and each language writes it its own way:

```json
"total": "Total: {amount, number, ::currency/EUR}",
"renews": "Renews on {when, date, long}"
```

```rust
l10n.total(1234.5); // "Total: €1,234.50", or "Summe: 1.234,50 €" in German
l10n.renews(DateTime::new(2026, 12, 23).unwrap()); // "Renews on December 23, 2026"
```

These are the number formats:

| In the message                                    | English        | German         |
| ------------------------------------------------- | -------------- | -------------- |
| `{n, number}`                                     | `1,234.5`      | `1.234,5`      |
| `{n, number, integer}`                            | `1,235`        | `1.235`        |
| `{n, number, ::.00}`                              | `1,234.50`     | `1.234,50`     |
| `{n, number, percent}`, for `0.25`                | `25%`          | `25 %`         |
| `{n, number, ::currency/USD}`                     | `$1,234.50`    | `1.234,50 $`   |
| `{n, number, ::currency/USD unit-width-iso-code}` | `USD 1,234.50` | `1.234,50 USD` |
| `{n, number, ::compact-short}`                    | `1.2K`         | `1235`         |
| `{n, number, ::compact-long}`                     | `1.2 thousand` | `1,2 Tausend`  |

The part after `::` is a [number skeleton](https://unicode-org.github.io/icu/userguide/format_parse/numbers/skeletons.html), and its words combine: `::currency/JPY compact-short`, or `::.0# group-off`. leptoskit reads `currency/…`, `percent`, `scale/100`, `compact-short`, `compact-long`, `group-off`, `unit-width-narrow`, `unit-width-iso-code`, and digits such as `.00` or `.0#`; anything else is an error that says so. A currency has as many digits as it is counted in, so yen have none.

A plain `{n}` stays the number as Rust writes it, which is what a year, an order number, or a code needs.

And these are the dates and times, for 23 December 2026 at five past three in the afternoon:

| In the message                           | English                        | German                        |
| ---------------------------------------- | ------------------------------ | ----------------------------- |
| `{when, date, short}`                    | `12/23/26`                     | `23.12.26`                    |
| `{when, date}` or `{when, date, medium}` | `Dec 23, 2026`                 | `23.12.2026`                  |
| `{when, date, long}`                     | `December 23, 2026`            | `23. Dezember 2026`           |
| `{when, date, full}`                     | `Wednesday, December 23, 2026` | `Mittwoch, 23. Dezember 2026` |
| `{when, time, short}`                    | `3:05 PM`                      | `15:05`                       |
| `{when, date, ::MMMMd}`                  | `December 23`                  | `23. Dezember`                |
| `{when, date, ::yMMMMdjm}`               | `December 23, 2026 at 3:05 PM` | `23. Dezember 2026 um 15:05`  |

After `::` come the fields to show: `y` year, `M` month, `E` weekday, `d` day, `j` hour, `m` minute, `s` second, and `Q` quarter. `M` and `d` are numbers, `MMM` is a short month, and `MMMM` a whole one, and `E` and `EEEE` do the same for the weekday. Their order does not matter, since each language has its own. `j` is the clock people there read; `h` and `H` ask for 12 or 24 hours.

A `DateTime` is a date and a time on somebody's clock, without a time zone:

```rust
use leptoskit_l10n::DateTime;

let day = DateTime::new(2026, 12, 23).unwrap();
let meeting = day.at(15, 5, 0).unwrap();
// From a timestamp, on a clock one hour ahead of UTC.
let sent = DateTime::from_unix_seconds(1_798_000_000, 3_600);
```

With the crate's `chrono` feature, `NaiveDate`, `NaiveDateTime`, and `DateTime<Tz>` convert with `.into()`. Dates use the common (Gregorian) calendar in every language.

Files written for Flutter work as they are. Flutter puts the format beside the type, and leptoskit reads that too: every one of its number formats, and its date skeletons, joined with `+` when there are two.

```json
"total": "Total: {amount}",
"@total": {
	"placeholders": {
		"amount": {
			"type": "double",
			"format": "currency",
			"optionalParameters": { "name": "EUR", "decimalDigits": 2 }
		}
	}
},
"renews": "Renews on {when}",
"@renews": {
	"placeholders": { "when": { "type": "DateTime", "format": "yMMMMd" } }
}
```

A translation can choose a format of its own by writing one in its message, such as `{when, date, short}`. The names and patterns are Unicode's, for more than 600 locales, and only the ones your messages use are written into the module.

### Plurals

`{count, plural, ...}` picks a form by the number's CLDR plural category in the message's language. Name the forms the language has, `zero`, `one`, `two`, `few`, `many`, and always `other`; a number whose category has no form takes `other`. `=0`, `=1`, and so on match an exact number first, and `#` is the number, grouped the way the language groups it: `1,500 items`. An exact number must fit the placeholder's type: up to 9223372036854775807 for an `int`, and up to 9007199254740992 (2^53) for a `num`, past which a float can no longer tell neighbouring whole numbers apart.

```json
"cartItems": "{count, plural, =0 {Your cart is empty} one {# item in your cart} other {# items in your cart}}"
```

The template's `one` and `other` are English's two forms. A Polish translation writes `one`, `few`, `many`, and `other`, and gets each at the right numbers, because the generated code asks the rules of the translation's own locale, not the template's:

```json
"cartItems": "{count, plural, =0 {Koszyk jest pusty} one {# przedmiot w koszyku} few {# przedmioty w koszyku} many {# przedmiotów w koszyku} other {# przedmiotu w koszyku}}"
```

The rules are CLDR's, for every language it covers; `pt-BR` uses the `pt` rules while `pt-PT` has its own. Floats count by their shortest decimal form, so `1.0` is `one` in English and `1.5` is `other`. French, Italian, Spanish, Catalan, and Portuguese also have `many`, for whole millions: `1 000 000 de messages`.

`{place, selectordinal, ...}` is for places in an order, which languages form differently from counts:

```json
"place": "{n, selectordinal, one {#st} two {#nd} few {#rd} other {#th}} place"
```

`offset:` takes a number away before `#` and the categories look at it, for people the message already names. `=N` forms still see the whole number:

```json
"guests": "{count, plural, offset:1 =0 {Nobody is coming} =1 {{host} is coming} one {{host} and # other are coming} other {{host} and # others are coming}}"
```

### Selects

`{gender, select, ...}` picks a form by a word. Name the words the message distinguishes, and always `other`, for every value the message does not name. A select's placeholder is a `&str`.

```json
"pronoun": "{gender, select, female {she} male {he} other {they}}"
```

Plurals and selects nest: `{who, select, you {You have {count, plural, one {# message} other {# messages}}} other {{who} has {count, plural, one {# message} other {# messages}}}}` is one message with two parameters.

### Quoting

Quoting follows ICU. `''` is an apostrophe. A `'` before `{` or `}` quotes literal text up to the next `'`, so `'{'` is a brace; inside a plural, where `#` is the number, `'#'` is a hash. Any other `'` is itself: `don't` needs no care, and outside a plural `'#'` stays as written.

Quoting something that reads as a placeholder, such as `'{name}'`, is an error, because it is easy to mean the opposite. Write `''{name}''` for the placeholder between apostrophes, or quote each brace, `'{'name'}'`, for the text `{name}`.

### Keys and methods

`cartItems` becomes `cart_items`; `URLLabel` becomes `url_label`. Messages are listed by method name in the module, so `appTitle` and `URLLabel` sit where `app_title` and `url_label` sort.

A key is an error, reported with its file and line, when its method would be:

- a Rust keyword, such as `type` or `gen`, or not a Rust name at all, such as `x²`;
- the same method as another key's, such as `helloWorld` and `hello_world`;
- a method the handle has itself: `locale`, `set_locale`, `set_preferred_locales`, `supported_locales`, `messages`, and `provide`, and the `clone`, `clone_from`, `clone_into`, `to_owned`, `into`, and `try_into` every type has. `l10n.locale()` calls the handle's method, so a message named `locale` could never be read.

## Adding a language

Add `locales/<tag>.arb`, named after the locale's language tag: `pt-BR.arb`, `zh-Hant.arb`, `ar.arb`, `ca-ES-valencia.arb`. The tag names a language, and optionally a script, a region, and variants, as BCP 47 writes them; `@@locale` inside the file is checked against the name, and two files with the same tag, such as `pt-BR.arb` and `pt_BR.arb`, are an error. Translate the messages you have, and leave out the ones you do not: an untranslated message falls back to the template's text, and `leptoskit l10n` lists what each file is missing, so a translation can land in pieces without a blank label anywhere.

Every translation must use the template's placeholders, each in a way its type allows: a count stays a number, and a translation cannot invent `{surprise}`. A key that the template does not have is an error, so a message is always added to the template first.

### How a locale is chosen

`L10n::new` and `set_locale` resolve the user's preferences in a way based on Flutter's `basicLocaleListResolution`. For each preferred locale in turn, they look for a supported locale with the same tag; then one with the same language and script; then one with the same language and region; and last one with the same language alone. For a language written in more than one script, a tag without one gets the script CLDR expects for its region, so `zh-TW` matches `zh-Hant` and `zh-CN` matches `zh-Hans`. A language-only match is held back only while the next preferred locale has the same language, since that one might match a region exactly: `[en-GB, en-US]` picks `en-US` from `[en, en-US]`. When several supported locales match at one step, the one with the user's region goes first, then one without a region, which stands in for the whole language, so `pt-PT` gets `pt` from `[pt-BR, pt]`. When nothing matches, the template serves. `leptoskit_l10n::negotiate` is this step on its own, for code that wants to show the user what it chose.

Flutter chooses differently in four cases:

| Preferred       | Supported          | Flutter   | leptoskit | Why                                                                                  |
| --------------- | ------------------ | --------- | --------- | ------------------------------------------------------------------------------------ |
| `de, fr-CA, en` | `en, fr`           | `en`      | `fr`      | The user ranked French above English; Flutter holds `fr` back for one more turn.     |
| `pt-PT`         | `pt-BR, pt`        | `pt-BR`   | `pt`      | A locale without a region stands in for its language.                                |
| `zh-TW`         | `zh-Hans, zh-Hant` | `zh-Hans` | `zh-Hant` | Taiwan writes Traditional Chinese; Flutter takes the first listed.                   |
| `de-CH`         | `en, fr-CH`        | `fr-CH`   | `en`      | Flutter falls back to the same region in another language; here the template serves. |

## What the generated module holds

`src/l10n.rs` is ordinary Rust, formatted by your own rustfmt like any other file: formatting is not a change, so `leptoskit l10n --check` stays green after `leptoskit format`.

```rust
/// One method per message in `locales/en.arb`, typed by its placeholders.
pub trait Messages: Send + Sync {
	/// `Field Notes`
	fn app_title(&self) -> &'static str;
	/// `{count, plural, =0 {Your cart is empty} one {# item in your cart} other {# items in your cart}}`
	fn cart_items(&self, count: i64) -> String;
	/// Shown at the top of the home screen.
	///
	/// `Hello, {name}!`
	fn greeting(&self, name: &str) -> String;
	/// `{gender, select, female {she} male {he} other {they}}`
	fn pronoun(&self, gender: &str) -> String;
}

/// The `pt-BR` messages, from `locales/pt-BR.arb`. Messages it leaves out
/// fall back to `En`: `pronoun`.
pub struct PtBr;

/// How this locale writes `{…, number}`.
static PT_BR_NUMBER: NumberPattern = NumberPattern {
	zero: '0',
	decimal: ",",
	group: ".",
	grouping: [3, 3, 1],
	fraction: [0, 3],
	scale: 0,
	positive: ["", ""],
	negative: ["-", ""],
};

impl Messages for PtBr {
	fn app_title(&self) -> &'static str {
		"Notas de Campo"
	}

	fn cart_items(&self, count: i64) -> String {
		if count == 0 {
			"Seu carrinho está vazio".to_owned()
		} else if count.unsigned_abs() <= 1 {
			let count_text = PT_BR_NUMBER.format(count);
			format!("{count_text} item no carrinho")
		} else {
			let count_text = PT_BR_NUMBER.format(count);
			format!("{count_text} itens no carrinho")
		}
	}

	fn greeting(&self, name: &str) -> String {
		format!("Olá, {name}!")
	}

	fn pronoun(&self, gender: &str) -> String {
		En.pronoun(gender)
	}
}
```

A language with simple rules, such as Portuguese, has them written into the message. One such as Polish asks `PluralRules`, which know every language. Alongside these, the module declares `L10n`, the handle for this app's messages; `use_l10n`, which returns the one an ancestor provided; and `AppTranslations`, which tells the runtime which locale has which messages. Every locale has its own struct and messages, so `ca-ES-valencia.arb` and `ca-ES.arb` can sit side by side. leptoskit never overwrites an `l10n.rs` it did not write.

## ARB format notes

Standard ICU `.arb` files work directly. Keep three details in mind when authoring or importing them:

- **Apostrophes.** leptoskit follows ICU quoting rules: a lone apostrophe (`don't`) stays literal, while a quote before `{` starts an escaped literal. To show curly-brace placeholders inside apostrophes, double the apostrophes (`"Delete ''{name}''?"`).
- **Choosing a locale.** Resolution follows the matching rules [above](#how-a-locale-is-chosen).
- **Formats.** Both ICU's formats in the message and Flutter's in the `@key` entry work, as [above](#numbers-money-and-dates). ICU's `spellout`, `ordinal`, and `duration`, and its older number patterns such as `{n, number, #,##0}`, do not.

## What is not here yet

- Times have no time zone names, and relative times ("3 minutes ago"), lists ("a, b, and c"), and units ("5 km") have no format. Write them as messages with plurals.
- Dates use the Gregorian calendar, also where another one is common.
- The locale is not saved or carried from server to client for you. Pass the same preferences on both sides, as the server and browser tabs above do, and store a user's own choice with the storage of your choice.
