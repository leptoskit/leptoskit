//! The few pages and pictures the review makes itself.

use std::fmt::Write as _;

use axum::http::StatusCode;
use axum::http::header;
use axum::response::IntoResponse;
use axum::response::Response;

/// A page with a heading and a sentence, in HTML. It can load itself again
/// until what it waits for is there.
pub(super) fn notice(status: StatusCode, title: &str, text: &str, again: bool) -> Response {
	let refresh = if again {
		"<meta http-equiv=\"refresh\" content=\"2\">"
	} else {
		""
	};
	let page = format!(
		"<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" \
		 content=\"width=device-width,initial-scale=1\">{refresh}<title>{title}</title><style>\
		 :root{{color-scheme:light dark}}body{{margin:0;min-height:100vh;display:grid;\
		 place-items:center;font:17px/1.5 system-ui,sans-serif;padding:24px;box-sizing:border-box}}\
		 main{{max-width:26rem}}h1{{font-size:22px;margin:0 0 8px}}p{{margin:0}}</style></head>\
		 <body><main><h1>{title}</h1><p>{text}</p></main></body></html>"
	);
	(
		status,
		[
			(header::CONTENT_TYPE, "text/html; charset=utf-8"),
			(header::CACHE_CONTROL, "no-store"),
		],
		page,
	)
		.into_response()
}

/// A code to scan, as an SVG with the quiet border scanners need.
pub(super) fn code(text: &str) -> Option<String> {
	const BORDER: usize = 4;
	let code = qrcode::QrCode::new(text).ok()?;
	let width = code.width();
	let mut path = String::new();

	for (index, color) in code.to_colors().into_iter().enumerate() {
		if color == qrcode::Color::Dark {
			let _ = write!(
				path,
				"M{} {}h1v1h-1z",
				index % width + BORDER,
				index / width + BORDER
			);
		}
	}

	let size = width + 2 * BORDER;
	Some(format!(
		"<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {size} {size}\" \
		 shape-rendering=\"crispEdges\"><path fill=\"#fff\" d=\"M0 0h{size}v{size}H0z\"/><path \
		 d=\"{path}\"/></svg>"
	))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_code_has_a_border_and_a_picture_for_every_link() {
		let short = code("http://192.168.1.20:7350/r/abc").unwrap();
		assert!(short.starts_with("<svg"));
		// The first corner of a code is always dark, right after the border.
		assert!(short.contains("d=\"M4 4h1v1h-1z"), "{short}");
		assert_eq!(code(&"x".repeat(8_000)), None);
	}
}
