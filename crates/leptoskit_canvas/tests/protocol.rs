//! Tests for the retained `LK2D` binary protocol, `RetainedCanvas`, and
//! `CanvasHub` security bounds and GPU integration.

use leptoskit_canvas::*;

#[test]
fn lk2d_round_trips_every_op_and_command() {
	let gradient = Paint::LinearGradient {
		start: Point::new(0.0, 0.0),
		end: Point::new(40.0, 20.0),
		stops: vec![
			GradientStop::new(0.0, Color::rgb8(255, 0, 0)),
			GradientStop::new(1.0, Color::rgb8(0, 0, 255)),
		],
	};
	let radial = Paint::RadialGradient {
		center: Point::new(10.0, 10.0),
		radius: 15.0,
		stops: vec![
			GradientStop::new(0.0, Color::WHITE),
			GradientStop::new(1.0, Color::BLACK),
		],
	};
	let path = Path::new()
		.move_to(0.0, 0.0)
		.line_to(10.0, 0.0)
		.quad_to(15.0, 5.0, 10.0, 10.0)
		.cubic_to(
			Point::new(8.0, 12.0),
			Point::new(2.0, 12.0),
			Point::new(0.0, 10.0),
		)
		.close();
	let scene = Scene::new()
		.box_shadow(
			Rect::new(2.0, 2.0, 16.0, 16.0),
			CornerRadii::all(4.0),
			BoxShadow {
				offset_x: 1.0,
				offset_y: 2.0,
				blur: 4.0,
				spread: 1.0,
				color: Color::rgba(0.0, 0.0, 0.0, 0.4),
			},
		)
		.with(Command::FillRect {
			rect: Rect::new(2.0, 2.0, 16.0, 16.0),
			radii: CornerRadii::all(4.0),
			paint: gradient.clone(),
			border: Some(Border {
				width: 1.5,
				color: Color::BLACK,
			}),
		})
		.push_transform(Affine::translate(4.0, 5.0))
		.push_clip(Rect::new(0.0, 0.0, 20.0, 20.0), 0.0)
		.push_clip_path(path.clone(), FillRule::EvenOdd)
		.push_layer(0.75)
		.fill_path(path.clone(), FillRule::NonZero, radial.clone())
		.stroke_path(
			path.clone(),
			Stroke::new(2.5).cap(LineCap::Round).join(LineJoin::Bevel),
			Color::BLACK,
		)
		.pop_layer()
		.pop_clip()
		.pop_clip()
		.pop_transform();

	let ops = vec![
		CanvasOp::Clear,
		CanvasOp::DefinePath {
			id: PathId(7),
			path: path.clone(),
		},
		CanvasOp::DefinePicture {
			id: PictureId(3),
			scene: scene.clone(),
		},
		CanvasOp::SetScene { scene },
		CanvasOp::Append(Command::PopTransform),
		CanvasOp::FillRetainedPath {
			id: PathId(7),
			rule: FillRule::EvenOdd,
			paint: gradient,
		},
		CanvasOp::StrokeRetainedPath {
			id: PathId(7),
			stroke: Stroke::new(3.0).cap(LineCap::Square).join(LineJoin::Round),
			paint: radial,
		},
		CanvasOp::PushClipRetainedPath {
			id: PathId(7),
			rule: FillRule::NonZero,
		},
		CanvasOp::DrawPicture { id: PictureId(3) },
		CanvasOp::RemovePath { id: PathId(7) },
		CanvasOp::RemovePicture { id: PictureId(3) },
	];

	let bytes = encode_ops(&ops);
	let decoded = decode_ops(&bytes).expect("valid LK2D batch");
	assert_eq!(decoded, ops);
}

#[test]
fn lk2d_decoder_rejects_malformed_truncated_trailing_and_overlimit_batches() {
	assert!(decode_ops(b"").is_err());
	assert!(decode_ops(b"BAD!\x01\x00\x00\x00\x00").is_err());
	assert!(decode_ops(b"LK2D\x02\x00\x00\x00\x00").is_err());

	let valid = encode_ops(&[CanvasOp::Clear]);
	// Every truncated prefix must fail cleanly.
	for len in 0..valid.len() {
		assert!(decode_ops(&valid[..len]).is_err(), "len={len}");
	}

	// Trailing garbage must fail cleanly.
	let mut with_trailing = valid.clone();
	with_trailing.push(0xAA);
	assert!(decode_ops(&with_trailing).is_err());

	// Unknown op tag must fail cleanly.
	let mut bad_tag = b"LK2D\x01".to_vec();
	bad_tag.extend_from_slice(&1_u32.to_le_bytes());
	bad_tag.push(250);
	assert!(decode_ops(&bad_tag).is_err());

	// Over-limit op count must fail before allocation.
	let mut too_many = b"LK2D\x01".to_vec();
	too_many.extend_from_slice(&((MAX_OPS as u32) + 1).to_le_bytes());
	assert!(decode_ops(&too_many).is_err());
}

#[test]
fn retained_canvas_resolves_paths_and_pictures_and_tracks_generation() {
	let mut canvas = RetainedCanvas::new();
	assert_eq!(canvas.generation(), 0);

	let box_path = Path::new().rect(Rect::new(4.0, 4.0, 12.0, 12.0));
	let badge = Scene::new().fill_rect(Rect::new(0.0, 0.0, 4.0, 4.0), Color::rgb8(0, 255, 0));

	let bytes = encode_ops(&[
		CanvasOp::DefinePath {
			id: PathId(1),
			path: box_path,
		},
		CanvasOp::DefinePicture {
			id: PictureId(2),
			scene: badge,
		},
		CanvasOp::FillRetainedPath {
			id: PathId(1),
			rule: FillRule::NonZero,
			paint: Color::rgb8(255, 0, 0).into(),
		},
		CanvasOp::DrawPicture { id: PictureId(2) },
	]);
	canvas.apply_binary(&bytes).expect("apply binary");
	assert_eq!(canvas.generation(), 1);
	assert_eq!(canvas.path_count(), 1);
	assert_eq!(canvas.picture_count(), 1);
	assert_eq!(canvas.scene().commands.len(), 2);

	// Updating the retained path updates subsequent scene resolution without
	// re-sending the draw command.
	canvas.apply(&[CanvasOp::DefinePath {
		id: PathId(1),
		path: Path::new().circle(10.0, 10.0, 6.0),
	}]);
	assert_eq!(canvas.generation(), 2);
	match &canvas.scene().commands[0] {
		Command::FillPath { path, .. } => assert!(path.commands.len() > 5),
		other => panic!("expected FillPath, got {other:?}"),
	}
}

#[cfg(all(feature = "renderer", not(target_arch = "wasm32")))]
#[test]
fn canvas_hub_enforces_bounds_and_renders_retained_canvas() {
	let hub = CanvasHub::new();

	for id in 0..MAX_CANVASES as u32 {
		hub.set_scene(CanvasId(id), Scene::new())
			.expect("within canvas bound");
	}
	assert!(matches!(
		hub.set_scene(CanvasId(MAX_CANVASES as u32), Scene::new()),
		Err(HubError::TooManyCanvases)
	));

	let ops = encode_ops(&[
		CanvasOp::DefinePath {
			id: PathId(1),
			path: Path::new().rect(Rect::new(4.0, 4.0, 12.0, 12.0)),
		},
		CanvasOp::Clear,
		CanvasOp::FillRetainedPath {
			id: PathId(1),
			rule: FillRule::NonZero,
			paint: Color::rgb8(255, 0, 0).into(),
		},
	]);
	hub.apply_binary(CanvasId(0), &ops).expect("apply ops");

	match hub.render_to_rgba(CanvasId(0), 20, 20, 1.0) {
		Ok(pixels) => {
			assert_eq!(pixels.len(), 20 * 20 * 4);
			let center = ((10 * 20 + 10) * 4) as usize;
			assert_eq!(&pixels[center..center + 4], &[255, 0, 0, 255]);
			assert_eq!(&pixels[0..4], &[0, 0, 0, 0]);
		}
		Err(HubError::Render(err)) if err.is_unavailable() => {
			eprintln!("skipping GPU assertion: {err}");
		}
		Err(err) => panic!("unexpected hub render error: {err}"),
	}
}
