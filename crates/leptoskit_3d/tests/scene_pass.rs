//! The default scene must keep its old graph and pixels without a scene pass.
#![cfg(all(feature = "renderer", not(target_arch = "wasm32")))]

use leptoskit_3d::*;

#[test]
fn ordinary_frames_keep_their_pixels_and_passes() {
	let gpu = match Gpu::headless() {
		Ok(gpu) => gpu,
		Err(e) if e.is_unavailable() => return,
		Err(e) => panic!("{e}"),
	};
	let mut r = Renderer::new(&gpu);
	r.world_mut()
		.apply([Op::SetBackdrop(Backdrop::Color([0., 0., 0., 1.]))]);
	let black = [0, 0, 0, 255].repeat(16 * 16);
	assert_eq!(r.render_to_rgba(16, 16).unwrap(), black);
	assert!(r.last_frame_profile().pass_names.is_empty());
	if gpu.capabilities().is_modern() && gpu.capabilities().supports_hdr_rgba16f_render {
		r.world_mut().apply([Op::SetPostProcess(PostProcessConfig {
			hdr: true,
			..Default::default()
		})]);
		assert_eq!(r.render_to_rgba(16, 16).unwrap(), black);
		assert_eq!(
			r.last_frame_profile().pass_names,
			["scene_hdr", "hdr_composite"]
		);
		assert_eq!(r.last_frame_profile().physical_textures, 1);
	}
}
