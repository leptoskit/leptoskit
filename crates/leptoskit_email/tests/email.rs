//! Integration tests for `leptoskit_email`.

use leptoskit_email::prelude::*;

#[test]
fn full_document_renders_cross_client_html_and_plain_text() {
	let email = Html()
		.child(Head().title("Welcome to LeptosKit").child(Font(
			"Inter",
			"Arial, sans-serif",
			Some(WebFont::new(
				"https://fonts.example.com/inter.woff2",
				FontFormat::Woff2,
			)),
			400,
			"normal",
		)))
		.child(Preview("Confirm your account to get started."))
		.child(
			Body()
				.class("bg-[#faf6f0] dark:bg-[#16111f] font-sans text-[#16111f] py-8 px-4")
				.child(
					Container()
						.class(
							"max-w-[560px] bg-[#fffdf8] dark:bg-[#1d1726] rounded-xl border \
							 border-[#e8e0d4] p-8",
						)
						.child(
							Section()
								.class("pb-4")
								.child(Badge("WELCOME").class("bg-[#e3f6ee] text-[#0a6e59]"))
								.child(
									Heading("Welcome aboard")
										.class("text-2xl font-semibold mt-3 mb-2"),
								)
								.child(
									Text("Thanks for joining ")
										.child(Strong("LeptosKit Cloud"))
										.child(". Click below to confirm your address."),
								),
						)
						.child(Section().class("py-2").child(
							Button("Confirm email", "https://cloud.leptoskit.dev/confirm").class(
								"bg-[#16111f] text-[#faf6f0] px-6 py-3 rounded-lg text-sm \
								 font-semibold",
							),
						))
						.child(Hr().class("my-6"))
						.child(
							Row()
								.child(
									Column()
										.stack_on_mobile()
										.width("50%")
										.child(Text("Left column").class("m-0 text-xs")),
								)
								.child(
									Column()
										.stack_on_mobile()
										.width("50%")
										.child(Text("Right column").class("m-0 text-xs")),
								),
						),
				),
		);

	let rendered = render(&email);

	assert!(rendered.html.starts_with(leptoskit_email::DOCTYPE));
	assert!(
		rendered
			.html
			.contains(r#"xmlns:v="urn:schemas-microsoft-com:vml""#)
	);
	assert!(rendered.html.contains("o:PixelsPerInch"));
	assert!(rendered.html.contains(r#"name="viewport""#));
	assert!(rendered.html.contains(r#"name="color-scheme""#));
	assert!(rendered.html.contains("@font-face"));
	assert!(rendered.html.contains("mso-font-alt:'Arial'"));
	assert!(rendered.html.contains("data-skip-in-text=\"true\""));
	assert!(
		rendered
			.html
			.contains("<!--[if mso]><table role=\"presentation\"")
	);
	assert!(rendered.html.contains("width=\"560\""));
	assert!(rendered.html.contains("mso-font-width:"));
	assert!(rendered.html.contains("mso-text-raise:"));
	assert!(
		rendered
			.html
			.contains("@media (prefers-color-scheme: dark)")
	);
	assert!(
		rendered
			.html
			.contains("background-color:#16111f !important;")
	);
	assert!(
		rendered
			.html
			.contains("background-color:#1d1726 !important;")
	);
	assert!(rendered.html.contains("class=\"lk-stack\""));

	// Plain-text fallback omits hidden Preview and Head, preserves content and
	// button URL.
	assert!(
		!rendered
			.text
			.contains("Confirm your account to get started.")
	);
	assert!(!rendered.text.contains("o:PixelsPerInch"));
	assert!(rendered.text.contains("WELCOME"));
	assert!(rendered.text.contains("Welcome aboard"));
	assert!(
		rendered
			.text
			.contains("Thanks for joining LeptosKit Cloud.")
	);
	assert!(
		rendered
			.text
			.contains("Confirm email: https://cloud.leptoskit.dev/confirm")
	);
	assert!(
		rendered
			.text
			.contains("----------------------------------------")
	);
	assert!(rendered.text.contains("Left column  |  Right column"));
}

#[test]
fn container_and_section_split_padding_onto_td_for_outlook() {
	let el = Container()
		.class("max-w-[600px] bg-white p-6 dark:p-4")
		.child(Section().class("bg-[#faf6f0] px-5 py-3").child(Text("Hi")));
	let html = render_html(&el);

	// Table carries background & max-width, while td carries padding.
	assert!(html.contains(
		r#"style="max-width:600px;background-color:#ffffff;margin-left:auto;margin-right:auto""#
	));
	assert!(html.contains(r#"style="padding:24px""#));
	assert!(html.contains(r#"style="background-color:#faf6f0""#));
	assert!(html.contains(
		r#"style="padding-left:20px;padding-right:20px;padding-top:12px;padding-bottom:12px""#
	));
}

#[test]
fn button_mso_padding_scales_above_max_font_width() {
	let btn = Button("Go", "https://example.com").style("padding", "14px 36px");
	let html = render_html(&btn);

	// 36px padding needs 4 spaces (36 / 4 / 2 = 4.5 <= 5.0 -> 450%).
	assert!(html.contains("mso-font-width:450%"));
	// (14 + 14) * 3 / 4 = 21pt.
	assert!(html.contains("mso-text-raise:21px"));
	// bottom 14 * 3 / 4 = 10.5pt.
	assert!(html.contains("mso-text-raise:10.5px"));
}

#[test]
fn escapes_untrusted_text_and_sanitizes_urls() {
	let email = Html().child(Head()).child(
		Body().child(
			Container()
				.child(Heading("<script>alert(1)</script>"))
				.child(Link("Click", "javascript:alert(1)"))
				.child(Button("Run", "vbscript:evil"))
				.child(Img("javascript:x", r#"a"b<c>"#))
				.child(Style("body{} </style><script>bad()</script>")),
		),
	);
	let html = render_html(&email);

	assert!(!html.contains("<script>alert(1)</script>"));
	assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
	assert!(!html.contains("javascript:"));
	assert!(!html.contains("vbscript:"));
	assert!(html.contains(r##"href="#""##));
	assert!(html.contains(r#"alt="a&quot;b&lt;c&gt;""#));
	assert!(html.contains(r"<\/style>"));
	assert!(!html.contains("</style><script>"));
}

#[test]
fn markdown_and_code_blocks_render_cleanly() {
	let md = Markdown(
		"## Release notes\n\nShipped **v2.0** with `leptoskit_email`.\n\n- Responsive tables\n- \
		 [Docs](https://leptoskit.dev)\n\n```rust\nfn main() {}\n```",
	);
	let rendered_html = render_html(&md);
	let rendered_text = render_text(&md);

	assert!(rendered_html.contains("<h2"));
	assert!(rendered_html.contains("<strong"));
	assert!(rendered_html.contains("<code"));
	assert!(rendered_html.contains("<pre"));
	assert!(rendered_html.contains("https://leptoskit.dev"));

	assert!(rendered_text.contains("Release notes"));
	assert!(rendered_text.contains("- Responsive tables"));
	assert!(rendered_text.contains("- Docs (https://leptoskit.dev)"));
	assert!(rendered_text.contains("fn main() {}"));

	let numbered = leptoskit_email::code_block_numbered("let a = 1;\n  let b = 2;");
	let numbered_html = render_html(&numbered);
	assert!(numbered_html.contains("1  "));
	assert!(numbered_html.contains("\u{00A0}\u{00A0}let b = 2;"));
}

#[test]
fn preview_pads_short_text_without_bidi_spam_marks() {
	let preview = Preview("Your sign-in code is 123456");
	let html = render_html(&preview);
	assert!(html.contains("Your sign-in code is 123456"));
	assert!(html.contains('\u{200C}'));
	assert!(!html.contains('\u{200E}'));
	assert!(!html.contains('\u{200F}'));
	assert_eq!(render_text(&preview), "");
}

#[test]
fn links_take_an_underline_colour_and_offset_and_blocks_a_hard_shadow() {
	let html = render_html(
		&Html().child(Head().title("Links")).child(
			Body().child(
				Section()
					.child(
						Link("Docs", "https://leptoskit.dev").class(
							"underline decoration-[#e2674d] dark:decoration-[#f08e76] \
							 underline-offset-[3px]",
						),
					)
					.child(
						Button("Go", "https://leptoskit.dev")
							.class("shadow-[4px_4px_0_#34283f] dark:shadow-[4px_4px_0_#f3ebdf]"),
					),
			),
		),
	);
	assert!(html.contains("text-decoration-color:#e2674d"));
	assert!(html.contains("text-underline-offset:3px"));
	assert!(html.contains("box-shadow:4px 4px 0 #34283f"));
	assert!(html.contains("text-decoration-color:#f08e76 !important"));
	assert!(html.contains("box-shadow:4px 4px 0 #f3ebdf !important"));
}
