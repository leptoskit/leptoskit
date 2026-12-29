//! The carousel in a page: the game in the canvas, its interface in the DOM.
//!
//! `?backend=webgl` draws with WebGL2 where the browser has WebGPU too, and
//! `?measure=600` prints what that many frames cost to the console.

use leptoskit::game::GameCanvas;
use leptoskit::game::Stage;
use leptoskit::game::World;
use leptoskit::game::leptoskit_3d::Backend;
use leptoskit::prelude::*;
use wasm_bindgen::JsCast as _;
use wasm_bindgen::prelude::wasm_bindgen;

use crate::Meter;

#[wasm_bindgen(start)]
pub fn start() {
	leptoskit_log::install();
	wasm_bindgen_futures::spawn_local(async {
		if let Err(error) = run().await {
			leptoskit_log::error!("the carousel could not start: {error}");
		}
	});
}

async fn run() -> Result<(), Box<dyn std::error::Error>> {
	let document = web_sys::window()
		.and_then(|window| window.document())
		.ok_or("there is no page")?;
	let canvas = document
		.get_element_by_id("game")
		.and_then(|element| element.dyn_into::<web_sys::HtmlCanvasElement>().ok())
		.ok_or("the page has no canvas")?;
	let over = document
		.get_element_by_id("hud")
		.ok_or("the page has nowhere to put the interface")?;

	let mut app = crate::app()?;

	// The interface is laid out again only when its numbers change.
	let meter = RwSignal::new(Meter::default());
	app.add_fn(Stage::Update, "show", move |world: &mut World| {
		if let Some(now) = world.get::<Meter>().copied()
			&& now != meter.get_untracked()
		{
			meter.set(now);
		}
	});

	if let Some(frames) = option("measure").and_then(|frames| frames.parse().ok()) {
		// Asked for, so printed whatever level the build logs at.
		crate::measure(&mut app, frames, |_, table| {
			web_sys::console::log_1(&table.into());
		});
	}

	let backend = option("backend")
		.and_then(|name| Backend::from_name(&name))
		.unwrap_or_default();
	let game = GameCanvas::new(app).backend(backend).attach(canvas).await?;

	// The page is the game, so both last as long as it does.
	let sender = game.sender();
	game.forget();
	leptoskit::web::mount_element_to(over, move || crate::hud(meter.get(), &sender)).forget();
	Ok(())
}

/// A setting from the page's address.
fn option(name: &str) -> Option<String> {
	let search = web_sys::window()?.location().search().ok()?;
	web_sys::UrlSearchParams::new_with_str(&search)
		.ok()?
		.get(name)
}
