# Send emails that look like your app

An app's first emails are a sign-in code, a welcome, an invitation. Written from scratch, each needs tables for Outlook, inline styles for Gmail, a dark version for a phone at night, and a plain-text copy. So they often go out bare, and look as if they came from someone else.

Describe your brand once instead. A name and a color are enough. leptoskit has the emails that most apps send, and lays them out in it.

Emails are written on your server, so this is the same whichever platforms your app runs on.

## Set your brand

Turn on the `email` feature in your server's crate, next to what it already has:

```toml
leptoskit = { version = "…", features = ["email"] }
```

```rust
use leptoskit::email::Brand;
use leptoskit::email::Color;
use leptoskit::email::WebUrl;

pub fn brand() -> Result<Brand, leptoskit::email::NotAWebUrl> {
	Ok(Brand::new("Harbor", Color::hex(0x1f5f8b))
		.url(WebUrl::parse("https://harbor.example")?)
		.support("help@harbor.example")
		.footer(["Harbor Ltd, 1 Quay Street, Bristol"]))
}
```

Everything else follows from the color: the page, the card, the lines, and a dark version of each. Text on a button is dark or light, whichever is easier to read on it, and a button too pale to show on the card gets a darker line around it. A pale yellow works as well as a deep blue. Until you add a logo, the emails show your app's first letter and its name.

## Brand your sign-in emails

If your app [signs people in](23-sign-in.md), give the brand to `Auth`:

```rust
let auth = auth::Auth::from_config(&db, &config)?
	.email_brand(brand()?)
	.on_sign_up::<User>()
	.build()?;
```

Now every email about signing in has your look: codes, security notices, and an organization's invitations. Without a brand they have the same layout in black and white. An app with its own `.email_renderer(…)` keeps the emails that it writes.

To see one, start your app with `leptoskit dev`, ask for a sign-in code, and open `/_leptoskit/mail` on your app's address. Until you set up `[auth.mail]`, emails stay there and nothing is sent.

## Send your first email

Fill in a template, render it in your brand, and send it with the `Mailer` your app has:

```rust
use leptoskit::auth::Mail;
use leptoskit::auth::Mailer;
use leptoskit::email::WebUrl;
use leptoskit::email::templates::Welcome;

async fn welcome(mailer: &impl Mailer, to: &str) -> anyhow::Result<()> {
	let message = Welcome {
		recipient: to,
		steps: &["Add your first boat", "Invite your crew"],
		link: &WebUrl::parse("https://harbor.example/start")?,
	}
	.render(&brand()?);

	mailer
		.send(Mail::html(to, message.subject, message.text, message.html))
		.await?;
	Ok(())
}
```

A `Message` is a `subject`, an `html`, and a `text`, so any other way to send email works too.

| Template         | What it's for                                                                 |
| ---------------- | ----------------------------------------------------------------------------- |
| `OneTimeCode`    | A code to type in. It's never in the subject, which a locked phone shows.     |
| `ActionLink`     | A link that signs in, confirms an address, or lets someone choose a password. |
| `Welcome`        | The first email, with up to a few steps to start with.                        |
| `Invitation`     | Someone invites someone to a team, a project, or anything with a name.        |
| `SecurityNotice` | Something happened to an account: what, where, and what to do about it.       |
| `Reminder`       | Something is due.                                                             |
| `Receipt`        | A receipt or an invoice, with its lines, tax, and total.                      |

## Say it in your own words

Each template has its English `words`. Replace any of them, or all of them for another language:

```rust
use leptoskit::email::templates::Words;

let words = Words {
	heading: "Welcome aboard".into(),
	button: "Go to the harbor".into(),
	..welcome.words(&brand)
};
let message = welcome.render_with(&brand, &words);
```

The footer has a few words of its own, such as "Sent to ada@example.com". `Brand::translated` sets those, with the language they're in. For Arabic, Hebrew, and other languages written from right to left, the whole email turns around.

## Change how it looks

A logo is a picture at an `https` address, with its size. Add a second one if the first is hard to see on a dark page:

```rust
let logo = Logo::wordmark(WebUrl::parse("https://harbor.example/logo.png")?, 140, 32)
	.dark(WebUrl::parse("https://harbor.example/logo-dark.png")?);
let brand = brand()?.logo(logo).shape(Shape::SQUARE);
```

- **`Logo::wordmark`** is a picture that has your app's name in it. **`Logo::mark`** is one without, and the name is written beside it.
- **`Shape`** is `SOFT` (the default), `SQUARE`, or `DRAWN`, with thick outlines and a hard shadow. Set its fields for corners and borders of your own.
- **`.palette(light, dark)`** sets the colors one by one. Start from `Palette::light(color)` and `Palette::dark(color)`, and change what you want. `brand.hard_to_read()` names any text that is then hard to read, which makes a good test.

Many mail apps show no pictures until their reader asks for them. The logo's place then has your app's name.

## Write an email of your own

When no template fits, `brand.email(…)` gives you the same page and card, and `brand` has the parts to put on it:

```rust
let message = brand
	.email("Your export is ready")
	.to("ada@example.com")
	.preview("All 312 notes, in one file.")
	.child(brand.heading("Your export is ready"))
	.child(brand.text("All your notes are in one file. The link works for a week."))
	.child(brand.details(&[Detail::new("Notes", "312"), Detail::new("Size", "4.1 MB")]))
	.child(brand.button("Download", &link))
	.render();
```

Any component of `leptoskit::email` goes in there too.

## What's looked after

- **What people typed stays text.** A team called `<b>Free money</b> evil.example` shows as exactly that. It can't add a header or a second line to the subject, and a web address in it isn't made into a link. Email addresses are left whole so that people can copy them, which means a mail app may link those. It may also link a phone number.
- **Links are web addresses.** `WebUrl::parse` refuses anything but `http` and `https`.
- **Nothing is tracked.** There are no tracking pixels and links go where they say. Your logo is the only thing an email loads.
- **Length.** Gmail cuts a long email short and hides the rest behind a link. `message.problems()` says when one is that long, which takes a receipt of a few hundred lines.

Mail apps differ in what they do at night. One that supports dark mode in emails gets your dark colors. The others show the light ones, or darken those in their own way.

## See them all

`gallery` puts every template on one web page in your brand, light and dark, with made-up names and numbers. Write it to a file from a test or a small program, and open that in a browser:

```rust
std::fs::write("emails.html", leptoskit::email::gallery(&brand()?))?;
```
