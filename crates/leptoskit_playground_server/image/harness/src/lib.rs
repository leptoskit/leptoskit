use wasm_bindgen::prelude::*;
mod user;

#[wasm_bindgen(start)]
pub fn start() {
	leptoskit::reactive::Executor::init_wasm_bindgen();
	let owner = leptoskit::reactive::Owner::new_root(None);
	let app = owner.with(user::app);
	leptoskit::web::mount_element_to_body(move || {
		let screen = leptoskit::reactive::use_context::<leptoskit::remember::ScreenState>();
		owner.with(|| {
			if let Some(screen) = screen
				&& leptoskit::reactive::use_context::<leptoskit::remember::ScreenState>().is_none()
			{
				screen.provide();
			}
			app()
		})
	})
	.forget();
}
