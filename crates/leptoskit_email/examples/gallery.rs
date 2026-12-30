//! Writes every email template to a web page, in two brands:
//!
//! ```sh
//! cargo run -p leptoskit_email --example gallery -- target/emails
//! ```

use std::error::Error;
use std::path::PathBuf;

use leptoskit_email::Brand;
use leptoskit_email::Color;
use leptoskit_email::Palette;
use leptoskit_email::Shape;
use leptoskit_email::WebUrl;
use leptoskit_email::gallery;

/// A name, a colour and where to write: everything else is the default.
fn harbor() -> Result<Brand, Box<dyn Error>> {
	Ok(Brand::new("Harbor", Color::hex(0x1f_5f8b))
		.url(WebUrl::parse("https://harbor.example")?)
		.support("help@harbor.example")
		.footer(["Harbor Ltd, 1 Quay Street, Bristol"]))
}

/// Colours of its own, drawn with a pen.
fn sundial() -> Result<Brand, Box<dyn Error>> {
	let (sun, night) = (Color::hex(0xff_c93c), Color::hex(0x2b_1b3d));
	let light = Palette {
		page: Color::hex(0xff_f3e6),
		card: Color::hex(0xff_fdf8),
		well: Color::hex(0xff_e3d6),
		line: Color::hex(0xe9_bfae),
		edge: night,
		ink: night,
		..Palette::light(sun)
	};
	let dark = Palette {
		page: Color::hex(0x17_0f22),
		card: Color::hex(0x22_1733),
		well: Color::hex(0x35_2549),
		edge: Color::hex(0xff_f3e6),
		..Palette::dark(sun)
	};
	Ok(Brand::new("Sundial", sun)
		.url(WebUrl::parse("https://sundial.example")?)
		.palette(light, dark)
		.shape(Shape::DRAWN)
		.footer(["You can turn reminders off in Sundial's settings."]))
}

fn main() -> Result<(), Box<dyn Error>> {
	let folder: PathBuf = std::env::args_os()
		.nth(1)
		.ok_or("say which folder to write the pages to")?
		.into();
	std::fs::create_dir_all(&folder)?;

	for (file, brand) in [("harbor.html", harbor()?), ("sundial.html", sundial()?)] {
		let path = folder.join(file);
		std::fs::write(&path, gallery(&brand))?;
		println!("{}", path.display());
	}

	Ok(())
}
