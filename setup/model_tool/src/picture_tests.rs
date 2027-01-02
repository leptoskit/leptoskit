//! Pictures of the two fixtures. The ones that draw need a GPU or a software
//! Vulkan adapter, and are ignored without `--include-ignored`.
use crate::{
	FIXED,
	camera::{CLIP, Camera, Edges, single},
	cli,
	digest::sha256,
	evaluate::{Part, Revision},
	failure::{Code, Failure},
	package::beside,
	picture::Subject,
	query::{Query, Shot},
	recipe_tests::{Bench, STONE, WALL, files, parsed, publish_edits, published, untextured},
	store::{REVISIONS_KEPT, Store, Writer},
	studio::{self, Difference, Frame, Pass, SHADOW_REACH, Studio},
};
use anyhow::{Context, Result, ensure};
use glam::{DVec3, Quat, Vec3};
use leptoskit_3d::{AntiAliasing, Backdrop, PostProcessConfig, ShadowConfig};
use leptoskit_game::{
	Camera3d, CameraCut, DirectionalLight3d, GameRenderer3d, Mesh3d, Render3dSettings, Transform3d,
	World, propagate_transforms,
};
use serde_json::{Value, json};
use std::{
	collections::BTreeMap,
	fs,
	path::{Path, PathBuf},
	sync::Arc,
};

const STONE_CAMERA: &str = include_str!("../recipes/beach_stone/review.camera.json");
const WALL_CAMERA: &str = include_str!("../recipes/house_wall/outside.camera.json");
const NEEDS_GPU: &str = "needs a GPU or a software Vulkan adapter";
/// One way for the light to travel, written four times.
const SAME_LIGHT: [[f64; 3]; 4] = [
	[1., -1., 0.],
	[1e39, -1e39, 0.],
	[1e300, -1e300, 0.],
	[1e-20, -1e-20, 0.],
];
// How often the game draws a still before it keeps one: `shot` in the RPG's
// `moment.rs` draws twice with four samples and 24 times when it mixes frames.
const GAME_SETTLES: [usize; 2] = [2, 24];

fn camera(text: &str, edit: impl FnOnce(&mut Value)) -> Camera {
	let mut document = parsed(text);
	edit(&mut document);
	Camera::parse(&document.to_string()).expect("a valid camera")
}

/// A small picture keeps the software adapter quick. It is wider than tall so that
/// a swapped width and height cannot pass.
fn small(text: &str, edit: impl FnOnce(&mut Value)) -> Camera {
	camera(text, |document| {
		document["size"] = json!([192, 128]);
		edit(document);
	})
}

impl Bench {
	fn camera_file(&self, camera: &Camera) -> Result<PathBuf> {
		let path = self
			.root
			.path()
			.join(format!("{}.camera.json", camera.name));
		fs::write(&path, camera.to_value().to_string())?;
		Ok(path)
	}

	fn shot(&self, part: &str, camera: &Camera) -> Result<Shot> {
		Ok(Shot {
			part: part.to_owned(),
			camera: self.camera_file(camera)?,
			clay: false,
		})
	}

	fn record(&self) -> Result<Revision> {
		let store = Store::open(&self.store())?;
		Ok(store.record(&store.resolve(None)?)?)
	}

	/// The first published file, as the preview draws it.
	fn preview(&self, studio: &Studio, camera: &Camera, pass: Pass) -> Result<Frame> {
		let record = self.record()?;
		let part = &record.outputs[0];
		let folder = Store::open(&self.store())?.folder(&record.id);
		let model = studio::model(&folder, &part.file, false)?;
		Ok(studio
			.stage(model, part.measured.bounds_m)?
			.draw(camera, pass)?)
	}

	/// The same file as a game draws a still of it: its own world, its own camera
	/// and light components, its own renderer, and as many frames as it takes. `light` is
	/// the way its light travels.
	fn game(&self, camera: &Camera, up: Vec3, light: [f64; 3]) -> Result<Frame> {
		let record = self.record()?;
		let part = &record.outputs[0];
		let folder = Store::open(&self.store())?.folder(&record.id);
		let model = studio::model(&folder, &part.file, false)?.shown;
		// A game holds a camera in single precision, so it narrows the file's numbers
		// first, as the preview does.
		let eye = Vec3::from(single(camera.eye_m));
		let target = Vec3::from(single(camera.target_m));
		let distance = (target - eye).length();
		let over_time = camera.edges == Edges::OverTime;
		let [red, green, blue] = single(camera.backdrop);
		let mut world = World::new();
		world.insert(Render3dSettings {
			backdrop: Backdrop::Color([red, green, blue, 1.]),
			shadows: ShadowConfig {
				enabled: camera.ground,
				max_distance: distance * SHADOW_REACH,
				..ShadowConfig::default()
			},
			post_process: PostProcessConfig {
				hdr: over_time,
				anti_aliasing: if over_time {
					AntiAliasing::OverTime
				} else {
					AntiAliasing::Samples
				},
				..PostProcessConfig::default()
			},
			exposure: camera.exposure as f32,
			sky: None,
			resolution: 1.,
		});
		world.spawn((
			Transform3d::from_xyz(eye.x, eye.y, eye.z).looking_at(target, up),
			Camera3d {
				fov_y: (camera.fov_y_deg as f32).to_radians(),
				near: distance * CLIP[0],
				far: distance * CLIP[1],
				active: true,
			},
		));
		world.spawn((DirectionalLight3d {
			color: single(camera.light.colour),
			intensity: camera.light.intensity as f32,
			direction: single(light),
			ambient: camera.light.ambient as f32,
		},));
		world.spawn((Transform3d::default(), Mesh3d::new(Arc::new(model))));

		if camera.ground {
			let (floor, [x, y, z]) = studio::floor(part.measured.bounds_m);
			world.spawn((Transform3d::from_xyz(x, y, z), Mesh3d::new(Arc::new(floor))));
		}

		world.insert(CameraCut);
		propagate_transforms(&mut world);
		let mut renderer = GameRenderer3d::new().context("the game's renderer")?;
		let [width, height] = camera.size;
		let mut rgba = Vec::new();

		for _ in 0..GAME_SETTLES[usize::from(over_time)] {
			rgba = renderer.render_frame(&mut world, None, width, height)?;
		}

		Ok(Frame {
			width,
			height,
			rgba,
		})
	}
}

fn stone() -> Result<Bench> {
	let bench = Bench::new()?;
	bench.run(&untextured(STONE))?;
	Ok(bench)
}

fn refused(document: &Value) -> Failure {
	Camera::parse(&document.to_string()).expect_err("the camera must be refused")
}

#[test]
fn cameras_refuse_what_they_do_not_know() {
	type Case = (&'static str, fn(&mut Value), Code, Option<&'static str>);
	let cases: [Case; 9] = [
		(
			"another version",
			|c| c["version"] = json!(2),
			Code::UnsupportedVersion,
			Some("version"),
		),
		(
			"a field nobody reads",
			|c| c["lens"] = json!("wide"),
			Code::InvalidCamera,
			Some("lens"),
		),
		(
			"a name that is a path",
			|c| c["name"] = json!("../review"),
			Code::InvalidCamera,
			Some("name"),
		),
		(
			"an eye on its target",
			|c| c["eyeM"] = c["targetM"].clone(),
			Code::InvalidCamera,
			Some("eyeM"),
		),
		(
			"no field of view",
			|c| c["fovYDeg"] = json!(0),
			Code::InvalidCamera,
			Some("fovYDeg"),
		),
		(
			"a picture of nothing",
			|c| c["size"] = json!([512, 0]),
			Code::InvalidCamera,
			Some("size[1]"),
		),
		(
			"a picture too large",
			|c| c["size"] = json!([8192, 512]),
			Code::InvalidCamera,
			Some("size[0]"),
		),
		(
			"a light that goes nowhere",
			|c| c["light"] = json!({"direction": [0, 0, 0]}),
			Code::InvalidCamera,
			Some("light.direction"),
		),
		(
			"a way to smooth edges that does not exist",
			|c| c["edges"] = json!("blurred"),
			Code::InvalidCamera,
			Some("edges"),
		),
	];

	for (what, edit, code, field) in cases {
		let mut document = parsed(STONE_CAMERA);
		edit(&mut document);
		let failure = refused(&document);
		let detail = failure.detail();
		assert_eq!(detail.code, code, "{what}: {failure}");
		assert_eq!(detail.field.as_deref(), field, "{what}: {failure}");
		assert!(!detail.next.is_empty(), "{what} says what to do next");
	}

	for text in [STONE_CAMERA, WALL_CAMERA] {
		let camera = Camera::parse(text).expect("a committed camera is valid");
		let again = Camera::parse(&camera.to_value().to_string()).expect("its full form too");
		assert_eq!(camera, again, "writing the defaults out changes nothing");
	}
}

#[test]
fn camera_looks_at_its_target_with_the_sky_up() {
	let level = camera(STONE_CAMERA, |c| {
		c["eyeM"] = json!([0, 0, 2]);
		c["targetM"] = json!([0, 0, 0]);
	});
	let view = level.view();
	assert!(
		view.rotation.angle_between(Quat::IDENTITY) < 1e-6,
		"the renderer's camera looks along -Z already"
	);
	assert_eq!([view.near, view.far], [2. * CLIP[0], 2. * CLIP[1]]);

	// An eye at the very middle has no side to look from, and still gets a camera.
	let inside = level.aimed(DVec3::new(0., 0., 2.), 0.1);
	assert!(inside.eye_m[2] > 2.1 && inside.eye_m[..2] == [0., 0.]);

	let down = camera(STONE_CAMERA, |c| {
		c["eyeM"] = json!([0, 3, 0]);
		c["targetM"] = json!([0, 0, 0]);
	});
	let view = down.view();
	assert!((view.rotation * Vec3::NEG_Z - Vec3::NEG_Y).length() < 1e-6);
	assert!(
		(view.up - Vec3::NEG_Z).length() < 1e-6,
		"a plan has -Z at its top"
	);

	let quarter = level.turned(90.);
	assert_eq!(quarter.eye_m, [2., 0., 0.], "kept to the micrometre");
	let lit = Vec3::from(single(level.light.travel()));
	let turned = Vec3::from(single(quarter.light.travel()));
	assert!(
		(turned - Quat::from_rotation_y(90_f32.to_radians()) * lit).length() < 2e-6,
		"the light turns with the eye, so every view is lit from the same side"
	);
	assert_eq!(level.turned(0.), level, "no turn is the camera itself");
}

fn lit(direction: [f64; 3]) -> Camera {
	small(STONE_CAMERA, |c| {
		c["light"] = json!({"direction": direction});
	})
}

// The renderer takes a direction in single precision, which holds no number as large or as
// small as these. They say the same way as [1, -1, 0], so they are the same light.
#[test]
fn a_light_has_a_way_and_no_length() {
	let drawn = |camera: &Camera| single(camera.light.travel());

	for degrees in [0., 90., 120., 252.] {
		let expected = drawn(&lit(SAME_LIGHT[0]).turned(degrees));
		let length = Vec3::from(expected).length();
		assert!((length - 1.).abs() < 1e-6, "{degrees}: {length}");

		for direction in SAME_LIGHT {
			let camera = lit(direction);
			assert_eq!(camera.light.direction, direction, "kept as it was written");
			assert_eq!(
				drawn(&camera.turned(degrees)),
				expected,
				"{direction:?} turned by {degrees}"
			);
		}
	}

	// The largest and the smallest numbers there are, and parts that are far apart.
	for (direction, way) in [
		([f64::MAX, f64::MIN, f64::MAX], Vec3::new(1., -1., 1.)),
		([5e-324, -5e-324, 0.], Vec3::new(1., -1., 0.)),
		([1e300, -1e-300, 0.], Vec3::X),
		([-0.4, -1., -0.6], Vec3::new(-0.4, -1., -0.6)),
	] {
		let found = Vec3::from(drawn(&lit(direction)));
		assert!(
			(found - way.normalize()).length() < 1e-6,
			"{direction:?} became {found}"
		);
	}

	let none = refused(&{
		let mut document = parsed(STONE_CAMERA);
		document["light"] = json!({"direction": [0, -0., 0]});
		document
	});
	assert_eq!(none.detail().field.as_deref(), Some("light.direction"));
}

// The game and a preview end in one renderer. What can drift is what each does
// before it, and the first of that is how an eye and a target become a rotation.
// This needs no GPU, so it holds wherever the tests run: the rotations are equal to
// the last bit, which is what makes the pictures equal to the last bit.
#[test]
fn the_game_turns_a_camera_the_same_way() {
	let eyes = [
		[0.076, 0.11, 0.23],
		[7.5, 1.7, 3.],
		[-3.3, 0.4, 1.7],
		[0.101, 2.5, -9.],
		[12.34, -5.6, 0.078],
		[-0.4, 0.21, -0.29],
	];

	for eye in eyes {
		let camera = camera(STONE_CAMERA, |c| {
			c["eyeM"] = json!(eye);
			c["targetM"] = json!([0.1, 0.2, -0.3]);
		});
		let [x, y, z] = single(camera.eye_m);
		let target = Vec3::from(single(camera.target_m));
		let game = Transform3d::from_xyz(x, y, z).looking_at(target, Vec3::Y);
		assert_eq!(
			game.rotation.to_array(),
			camera.view().rotation.to_array(),
			"from {eye:?}"
		);
	}
}

// Part names may hold dots, and camera names may be any of the words that end a file name.
#[test]
fn no_two_pictures_share_a_name() -> Result<()> {
	let bench = stone()?;
	let store = Store::open(&bench.store())?;
	let record = bench.record()?;
	let files = [
		"rock",
		"rock.lod1",
		"rock.clay",
		"rock.lod1.clay",
		"rock.turn-02.sheet",
		"rock-lod1",
	];
	let cameras = ["lod1", "clay", "turn-02", "sheet", "lod1-clay"];
	let endings = [
		"",
		".turn-01-of-02",
		".turn-02.sheet",
		".difference-0123456789abcdef",
	];
	let mut named: BTreeMap<String, String> = BTreeMap::new();

	for file in files {
		let part = Part {
			file: format!("{file}.glb"),
			..record.outputs[0].clone()
		};

		for name in cameras {
			let camera = small(STONE_CAMERA, |c| c["name"] = json!(name));

			for clay in [false, true] {
				let subject = Subject {
					store: &store,
					record: &record,
					part: &part.file,
					camera: Path::new("camera.json"),
					clay,
				};

				for ending in endings {
					let picture = format!("{}{ending}.png", subject.name(&part, &camera));
					let what = format!("{file}.glb --camera {name}, clay: {clay}, {ending}");

					if let Some(other) = named.insert(picture.clone(), what.clone()) {
						anyhow::bail!("{picture} is {other}, and {what}");
					}
				}
			}
		}
	}

	ensure!(named.contains_key("rock@lod1.clay.png"));
	ensure!(named.contains_key("rock.lod1@clay.png"));
	Ok(())
}

#[test]
fn the_described_camera_is_a_camera() -> Result<()> {
	let told = crate::describe::answer(Some("camera"), &[])?;
	let example = Camera::parse(&told["example"]["camera"].to_string())?;
	ensure!(example == Camera::parse(crate::describe::CAMERA_EXAMPLE)?);
	let fields = told["fields"].as_object().context("fields")?;
	let written = example.to_value();

	for field in written.as_object().context("a camera")?.keys() {
		ensure!(fields.contains_key(field), "`{field}` is not described");
	}

	ensure!(fields.len() == written.as_object().map_or(0, serde_json::Map::len));
	let failure = crate::describe::answer(Some("lens"), &[]).expect_err("no such topic");
	ensure!(failure.detail().code == Code::Usage);
	ensure!(failure.detail().allowed == Some(json!(["revolve", "texture", "material", "camera"])));
	Ok(())
}

// A picture shows what a recipe published. Files that changed since are refused
// before a renderer is looked for, so this needs none either.
#[test]
fn a_file_that_changed_is_not_drawn() -> Result<()> {
	let bench = stone()?;
	let camera = small(STONE_CAMERA, |_| {});
	let folder = Store::open(&bench.store())?.folder(&bench.record()?.id);
	// Not the file that is asked for: the revision is proved as a whole.
	fs::write(folder.join("beach_stone_lod1.glb"), b"changed")?;
	let turn = Query::Turntable {
		shot: bench.shot("beach_stone.glb", &camera)?,
		views: 4,
	};

	for query in [
		Query::Picture(bench.shot("beach_stone.glb", &camera)?),
		Query::Silhouette(bench.shot("beach_stone.glb", &camera)?),
		turn,
	] {
		let failure = bench.ask(&query).expect_err("a changed revision");
		ensure!(failure.detail().code == Code::InvalidStore, "{failure}");
	}

	ensure!(
		!bench.store().join("pictures").exists(),
		"and nothing is written"
	);
	Ok(())
}

// Half a question is not answered with a guess. None of these gets as far as a renderer.
#[test]
fn picture_questions_say_what_they_lack() -> Result<()> {
	let bench = stone()?;
	let camera = bench.camera_file(&small(STONE_CAMERA, |_| {}))?;
	let (store, camera) = (bench.store(), camera.display().to_string());
	let part = "beach_stone.glb";
	let cases: [(&str, Vec<&str>, Code, &str); 9] = [
		(
			"no camera",
			vec!["picture", part],
			Code::Usage,
			"`--camera` is required",
		),
		(
			"no part",
			vec!["picture", "--camera", &camera],
			Code::Usage,
			"missing the file",
		),
		(
			"no count of views",
			vec!["turntable", part, "--camera", &camera],
			Code::Usage,
			"`--views` is required",
		),
		(
			"one view",
			vec!["turntable", part, "--camera", &camera, "--views", "1"],
			Code::Usage,
			"turntable of 1 views",
		),
		(
			"more views than can be counted",
			vec![
				"turntable",
				part,
				"--camera",
				&camera,
				"--views",
				"18446744073709551615",
			],
			Code::Usage,
			"cannot be drawn",
		),
		(
			"clay, which changes no outline",
			vec!["silhouette", part, "--camera", &camera, "--clay"],
			Code::Usage,
			"`--clay` does not apply",
		),
		(
			"more than a channel can differ",
			vec![
				"difference",
				part,
				"--camera",
				&camera,
				"--threshold",
				"256",
			],
			Code::Usage,
			"`--threshold 256` is not a valid value",
		),
		(
			"nothing to compare with",
			vec!["difference", part, "--camera", &camera],
			Code::UnknownRevision,
			"",
		),
		(
			"a camera that is not there",
			vec!["picture", part, "--camera", "nowhere.json"],
			Code::Io,
			"nowhere.json",
		),
	];

	for (what, words, code, says) in cases {
		let mut args = vec!["query".to_owned(), store.display().to_string()];
		args.extend(words.into_iter().map(str::to_owned));
		let failure = cli::reply(&args, &[], &[])
			.context("a recipe command")?
			.expect_err(what);
		let detail = failure.detail();
		ensure!(detail.code == code, "{what}: {failure}");
		ensure!(detail.message.contains(says), "{what}: {failure}");
		ensure!(!detail.next.is_empty(), "{what} says what to do next");
	}

	Ok(())
}

fn frame(width: u32, height: u32, pixel: impl Fn(u32, u32) -> [u8; 4]) -> Frame {
	let rgba = (0..height)
		.flat_map(|y| (0..width).map(move |x| (x, y)))
		.flat_map(|(x, y)| pixel(x, y))
		.collect();
	Frame {
		width,
		height,
		rgba,
	}
}

#[test]
fn frames_are_measured_in_pixels() {
	// A block of 3 by 2 covered pixels with a half-covered edge on its left.
	let mask = frame(8, 6, |x, y| {
		let alpha = match (x, y) {
			(3..=5, 2..=3) => 255,
			(2, 2..=3) => 100,
			_ => 0,
		};
		[0, 0, 0, alpha]
	});
	let silhouette = mask.silhouette();
	assert_eq!(silhouette.covered_pixels, 6, "half a pixel or more counts");
	assert_eq!(
		silhouette.box_px,
		Some([2, 2, 4, 2]),
		"the box holds every touched pixel"
	);
	assert_eq!(silhouette.centre_px, Some([4.5, 3.]));
	assert!((silhouette.coverage - 6. / 48.).abs() < 1e-12);
	assert!(silhouette.cut_by.is_empty());

	let cut = frame(4, 4, |x, _| [0, 0, 0, if x >= 2 { 255 } else { 0 }]);
	assert_eq!(cut.silhouette().cut_by, ["top", "right", "bottom"]);
	assert_eq!(frame(4, 4, |_, _| [9; 4]).silhouette().cut_by.len(), 4);
	assert_eq!(frame(4, 4, |_, _| [0; 4]).silhouette().box_px, None);

	let before = frame(4, 2, |_, _| [10, 10, 10, 255]);
	let after = frame(4, 2, |x, y| match (x, y) {
		(1, 0) => [13, 10, 10, 255],
		(2, 1) => [10, 60, 10, 255],
		_ => [10, 10, 10, 255],
	});
	let (apart, picture, gain) = before.compare(&after, 8);
	assert_eq!(
		(apart.max, apart.different_pixels, apart.over_threshold),
		(50, 2, 1)
	);
	assert!((apart.mean - 53. / 32.).abs() < 1e-12);
	assert_eq!(apart.box_px, Some([1, 0, 2, 2]));
	let (at, ..) = before.compare(&after, 50);
	assert_eq!(
		at.over_threshold, 0,
		"a difference of the threshold is not over it"
	);
	assert_eq!(gain, 5);
	assert_eq!(picture.rgba[(4 + 2) * 4..(4 + 2) * 4 + 4], [0, 250, 0, 255]);
	let (same, _, _) = before.compare(&before, 0);
	assert_eq!((same.max, same.different_pixels, same.box_px), (0, 0, None));

	let sheet = Frame::sheet(&[before.clone(), after.clone(), before], 2);
	assert_eq!((sheet.width, sheet.height), (8, 4));
	assert_eq!(
		sheet.rgba[(4 + 1) * 4],
		13,
		"the second tile is to the right"
	);
	assert_eq!(
		sheet.rgba[(3 * 8 + 6) * 4 + 3],
		0,
		"a missing tile stays empty"
	);
}

#[test]
fn clay_needs_no_texture() -> Result<()> {
	let bench = Bench::new()?;
	let folder = bench.root.path();
	let surface = crate::package::Surface {
		name: "skin",
		roughness: 0.5,
		colour_factor: None,
		colour: Some("missing_colour.ktx2"),
		normal: None,
		visibility: None,
	};
	let mesh = crate::kernel::rings(14, 8, crate::stone::point)?;
	let glb = crate::package::Buffers::of(&mesh).glb("ball", &surface);
	fs::write(folder.join("ball.glb"), glb)?;

	assert_eq!(
		studio::model(folder, "ball.glb", false)
			.expect_err("the game's material asks for its texture")
			.detail()
			.code,
		Code::InvalidStore
	);
	let clay = studio::model(folder, "ball.glb", true)?;
	ensure!(clay.outline.is_none(), "clay is its own outline");
	let piece = clay.shown.pieces().next().context("clay keeps the mesh")?;
	ensure!(piece.triangles().count() == mesh.faces.len());
	ensure!(piece.material() == "skin", "and the name of its material");
	Ok(())
}

// A small picture as a query saves one, where a query would.
fn save(writer: &Writer, revision: &str, name: &str) -> Result<PathBuf> {
	let picture = frame(5, 3, |x, y| [x as u8 * 40, y as u8 * 80, 7, 255]);
	writer.save_picture(revision, name, &picture.png()?)?;
	Ok(writer.root().join("pictures").join(revision).join(name))
}

// A picture of a revision that went after it was drawn, as a run that died left it.
fn save_orphan(writer: &Writer, revision: &str, name: &str) -> Result<PathBuf> {
	let folder = writer.folder(revision);
	fs::create_dir(&folder)?;
	fs::write(folder.join("revision.json"), "{}")?;
	let picture = save(writer, revision, name)?;
	fs::remove_dir_all(folder)?;
	Ok(picture)
}

fn id(revision: &Path) -> Result<&str> {
	let name = revision.file_name().and_then(|name| name.to_str());
	name.context("a revision")
}

// What somebody may keep beside the pictures of a revision. Some of it looks like what a
// query drew, and some of it was that once. Returns what `files` has to find again.
fn keep_beside(writer: &Writer, revision: &str) -> Result<BTreeMap<PathBuf, String>> {
	let drawn = save(writer, revision, "wall@edited.png")?;
	let folder = drawn.parent().context("a folder")?.to_owned();
	let bytes = fs::read(&drawn)?;

	// A picture that somebody drew over, and one that they put aside under a new name.
	let mut edited = bytes.clone();
	*edited.last_mut().context("a picture")? ^= 1;
	fs::write(&drawn, edited)?;
	fs::write(folder.join("favourite.png"), &bytes)?;
	// Pictures of their own.
	let own = frame(4, 4, |_, _| [9, 9, 9, 255]).png()?;
	fs::write(folder.join("personal.png"), &own)?;
	fs::write(folder.join("wall@outside.png"), &own)?;
	fs::write(folder.join("empty.png"), "")?;

	for name in [
		"notes.md",
		"write-up.md",
		"write-abcdef",
		"scene.png/plan.md",
	] {
		let path = folder.join(name);
		fs::create_dir_all(path.parent().context("a folder")?)?;
		fs::write(path, format!("{name} is mine"))?;
	}

	files(&folder)
}

// Fails with the files that are gone or changed.
fn all_there(theirs: &BTreeMap<PathBuf, String>, store: &Path) -> Result<()> {
	let found = files(store)?;
	let lost: Vec<_> = theirs
		.iter()
		.filter(|(path, digest)| found.get(*path) != Some(digest))
		.map(|(path, _)| path.strip_prefix(store).unwrap_or(path))
		.collect();
	ensure!(lost.is_empty(), "lost or changed: {lost:?}");
	Ok(())
}

// Real runs push revisions out of a full store. The pictures that were drawn of them go in
// the same run, and nothing that somebody keeps beside them does, whether its revision is
// there, is gone, or never was.
#[test]
fn eviction_takes_only_pictures_that_were_drawn() -> Result<()> {
	let bench = Bench::new()?;
	let made = publish_edits(&bench, 0..REVISIONS_KEPT)?;
	let store = Store::open(&bench.store())?;
	let pictures = bench.store().join("pictures");
	let [mixed, plain, .., current] = made.as_slice() else {
		anyhow::bail!("a full store");
	};
	let writer = store.lock()?;
	let mut theirs = keep_beside(&writer, id(mixed)?)?;
	theirs.extend(keep_beside(&writer, id(current)?)?);

	// Folders that go with no revision: of another name, with the name of one that never
	// was, and a picture that was drawn of another revision.
	let stray = pictures.join("0123456789abcdef");
	fs::create_dir_all(&stray)?;
	fs::write(stray.join("personal.png"), "mine")?;
	let drawn = save(&writer, id(plain)?, "wall@outside.png")?;
	fs::copy(&drawn, stray.join("wall@outside.png"))?;
	fs::create_dir(pictures.join("00000000000000ab"))?;

	for path in [
		"reference/board.png",
		"write-plans/plan.md",
		"stage-set/a.png",
	] {
		let path = pictures.join(path);
		fs::create_dir_all(path.parent().context("a folder")?)?;
		fs::write(path, "mine")?;
	}

	fs::write(pictures.join("write-up.md"), "mine")?;
	fs::write(
		pictures.join("fedcba9876543210"),
		"a file with the name of a revision",
	)?;
	theirs.extend(files(&stray)?);
	theirs.extend(files(&pictures)?.into_iter().filter(|(path, _)| {
		let folder = path
			.strip_prefix(&pictures)
			.ok()
			.and_then(|path| path.iter().next());
		!made.iter().any(|made| made.file_name() == folder)
	}));

	let mixed_drawn = [
		save(&writer, id(mixed)?, "wall@front.png")?,
		save(&writer, id(mixed)?, "wall@front.turn-01-of-04.png")?,
	];
	let live = save(&writer, id(current)?, "wall@front.png")?;
	drop(writer);

	// While every revision is there, so is every picture.
	let all = files(&pictures)?;
	store.lock()?.sweep()?;
	assert_eq!(files(&pictures)?, all);

	// One run takes the place of the oldest revision, and the next of the one after it.
	publish_edits(&bench, REVISIONS_KEPT..REVISIONS_KEPT + 1)?;
	ensure!(!mixed.exists(), "the oldest revision goes");
	let left: Vec<_> = mixed_drawn.iter().filter(|path| path.exists()).collect();
	assert_eq!(
		left,
		Vec::<&PathBuf>::new(),
		"pictures of a revision that is gone"
	);
	all_there(&theirs, &bench.store())?;
	ensure!(drawn.is_file(), "the picture of a revision that is there");

	publish_edits(&bench, REVISIONS_KEPT + 1..REVISIONS_KEPT + 3)?;
	ensure!(!plain.exists(), "the next revision goes");
	ensure!(
		!pictures.join(id(plain)?).exists(),
		"a folder of nothing but drawn pictures goes with them"
	);
	all_there(&theirs, &bench.store())?;
	ensure!(pictures.join("00000000000000ab").is_dir());
	ensure!(live.is_file(), "the picture of a revision that is there");
	Ok(())
}

// A query or a run can die at any instruction. Half a picture never has the name of one,
// and pictures that a run did not get to go with the next.
#[test]
fn what_an_interrupted_picture_left_is_cleared() -> Result<()> {
	let bench = Bench::new()?;
	let made = publish_edits(&bench, 0..1)?;
	let before = published(&bench.store())?;
	let store = Store::open(&bench.store())?;
	let writer = store.lock()?;
	let kept = save(&writer, id(&made[0])?, "kept.png")?;
	// Killed once the revision was gone, and before its pictures were.
	let orphan = save_orphan(&writer, "0000000000000000", "orphan.png")?;
	drop(writer);
	ensure!(
		published(&bench.store())? == before,
		"a picture never lands inside a revision"
	);

	// Killed while it wrote. The store's mark is in the name, as in all that it writes.
	let mark = fs::read_to_string(bench.store().join("lock"))?;
	let half = bench.store().join(format!("write-{mark}-dead"));
	fs::write(&half, b"half")?;
	// The same word in a name says nothing by itself.
	let theirs = [
		kept.with_file_name("write-dead"),
		kept.with_file_name("write-0123456789abcdef0123456789abcdef-dead"),
	];

	for path in &theirs {
		fs::write(path, "mine")?;
	}

	publish_edits(&bench, 1..2)?;
	ensure!(!half.exists(), "half a picture is left");
	ensure!(!orphan.exists(), "a picture of no revision is left");
	ensure!(!orphan.with_file_name("").exists(), "and its folder");
	ensure!(kept.is_file(), "the picture of a living revision stays");

	for path in &theirs {
		assert_eq!(fs::read(path)?, b"mine", "{}", path.display());
	}

	Ok(())
}

// A query draws over the picture that it drew before, and over nothing else.
#[test]
fn a_picture_is_not_drawn_over_the_file_of_somebody() -> Result<()> {
	let bench = Bench::new()?;
	let made = publish_edits(&bench, 0..1)?;
	let store = Store::open(&bench.store())?;
	let writer = store.lock()?;
	let drawn = save(&writer, id(&made[0])?, "wall@front.png")?;
	let first = fs::read(&drawn)?;
	save(&writer, id(&made[0])?, "wall@front.png")?;
	assert_eq!(
		fs::read(&drawn)?,
		first,
		"the same picture is the same file"
	);

	let mut edited = first;
	*edited.last_mut().context("a picture")? ^= 1;

	for theirs in [edited, frame(4, 4, |_, _| [9; 4]).png()?, b"notes".to_vec()] {
		fs::write(&drawn, &theirs)?;
		let error =
			save(&writer, id(&made[0])?, "wall@front.png").expect_err("not a drawn picture");
		assert_eq!(fs::read(&drawn)?, theirs);
		let failure = error.downcast_ref::<Failure>().context("a failure")?;
		assert_eq!(failure.detail().code, Code::InvalidStore, "{failure}");
		let named = drawn.display().to_string();
		ensure!(failure.detail().next.contains(&named), "{failure}");
	}

	fs::rename(&drawn, drawn.with_file_name("mine.png"))?;
	save(&writer, id(&made[0])?, "wall@front.png")?;
	Ok(())
}

// Somebody may keep their pictures on another disk. What a link leads to is theirs.
#[cfg(unix)]
#[test]
fn a_link_among_pictures_is_left_there() -> Result<()> {
	use std::os::unix::fs::symlink;
	let bench = Bench::new()?;
	publish_edits(&bench, 0..1)?;
	let store = Store::open(&bench.store())?;
	let writer = store.lock()?;
	let elsewhere = bench.root.path().join("elsewhere");
	let pictures = bench.store().join("pictures");
	fs::create_dir(&elsewhere)?;
	// A linked file among the pictures of a revision that is gone, and a linked folder.
	let drawn = save_orphan(&writer, "0000000000000000", "linked.png")?;
	fs::rename(&drawn, elsewhere.join("linked.png"))?;
	symlink(elsewhere.join("linked.png"), &drawn)?;
	let gone = save_orphan(&writer, "0000000000000001", "moved.png")?;
	let folder = gone.parent().context("a folder")?;
	fs::rename(folder, elsewhere.join("folder"))?;
	symlink(elsewhere.join("folder"), folder)?;
	// And the picture of a revision on a disk that is not there now.
	let away = save_orphan(&writer, "0000000000000003", "away.png")?;
	symlink(
		elsewhere.join("unmounted"),
		store.folder("0000000000000003"),
	)?;
	let before = files(&elsewhere)?;
	assert_eq!(before.len(), 2);
	drop(writer);
	publish_edits(&bench, 1..2)?;
	assert_eq!(files(&elsewhere)?, before);
	ensure!(drawn.is_symlink() && folder.is_symlink());
	ensure!(away.is_file(), "its revision may be there again");

	// And with every picture elsewhere, a run looks at none of them.
	let writer = store.lock()?;
	save_orphan(&writer, "0000000000000002", "orphan.png")?;
	drop(writer);
	fs::rename(&pictures, elsewhere.join("pictures"))?;
	symlink(elsewhere.join("pictures"), &pictures)?;
	let before = files(&elsewhere)?;
	publish_edits(&bench, 2..3)?;
	assert_eq!(files(&elsewhere)?, before);
	Ok(())
}

// A revision goes, and then its pictures, one after another. What somebody puts beside them
// meanwhile stays, and so does a picture that they draw over before its turn comes: in that
// run, in the next, and when the first one dies on the way.
#[test]
fn what_comes_to_pictures_that_are_going_stays() -> Result<()> {
	for dies in [false, true] {
		let bench = Bench::new()?;
		let made = publish_edits(&bench, 0..3)?;
		let revision = id(&made[0])?;
		let store = Store::open(&bench.store())?;
		let writer = store.lock()?;
		let drawn = [
			save(&writer, revision, "wall@a.png")?,
			save(&writer, revision, "wall@b.png")?,
			save(&writer, revision, "wall@c.png")?,
		];
		let folder = drawn[0].with_file_name("");
		let edited = frame(4, 4, |_, _| [9; 4]).png()?;
		writer.clear(&writer.hide(&made[0])?)?;
		let mut taken = 0;
		let outcome = writer.drop_pictures(revision, |picture| {
			if taken == 0 {
				fs::write(folder.join("notes.md"), "mine").expect("a note");
				fs::write(folder.join("personal.png"), &edited).expect("a picture of theirs");
				fs::write(&drawn[1], &edited).expect("an edited picture");
			} else if dies {
				return Err(Failure::io(
					"remove",
					picture,
					&std::io::Error::other("died"),
				));
			}

			taken += 1;
			fs::remove_file(picture).map_err(|error| Failure::io("remove", picture, &error))
		});
		assert_eq!(outcome.is_err(), dies);
		assert_eq!(taken, if dies { 1 } else { 2 });
		drop(writer);
		let theirs: BTreeMap<_, _> = [
			(folder.join("notes.md"), sha256(b"mine")),
			(folder.join("personal.png"), sha256(&edited)),
			(drawn[1].clone(), sha256(&edited)),
		]
		.into();
		all_there(&theirs, &bench.store())?;
		ensure!(drawn[2].exists() == dies, "the last of the drawn ones");

		for edit in 3..5 {
			publish_edits(&bench, edit..edit + 1)?;
			assert_eq!(files(&folder)?, theirs, "after edit {edit}");
		}
	}

	Ok(())
}

// Pictures go with their revision and not before it. It may come back while it goes, when
// somebody changed its record, and then its pictures stay. When only their note comes back,
// the revision is gone, and so are its pictures.
#[test]
fn pictures_stay_for_as_long_as_their_revision() -> Result<()> {
	let bench = Bench::new()?;
	let made = publish_edits(&bench, 0..REVISIONS_KEPT)?;
	let store = Store::open(&bench.store())?;
	let writer = store.lock()?;
	let [changed, noted, ..] = made.as_slice() else {
		anyhow::bail!("a full store");
	};
	let stays = save(&writer, id(changed)?, "wall@front.png")?;
	let goes = save(&writer, id(noted)?, "wall@front.png")?;
	writer.make_room(|oldest| {
		if oldest == changed {
			let record = oldest.join("revision.json");
			let text = fs::read_to_string(&record).expect("a record");
			fs::write(record, format!("{text}\n")).expect("a changed record");
		} else {
			fs::write(oldest.join("notes.md"), "mine").expect("a note");
		}

		writer.clear(&writer.hide(oldest)?)
	})?;
	ensure!(changed.join("revision.json").is_file());
	ensure!(stays.is_file(), "its revision is there");
	assert_eq!(files(noted)?.len(), 1, "only the note");
	ensure!(!goes.exists(), "its revision is gone");
	drop(writer);
	publish_edits(&bench, REVISIONS_KEPT..REVISIONS_KEPT + 2)?;
	ensure!(stays.is_file(), "its revision is there, some runs later");
	Ok(())
}

// Every file and folder below this one.
#[cfg(unix)]
fn everything(folder: &Path) -> Result<BTreeMap<PathBuf, Option<String>>> {
	let mut found = BTreeMap::new();

	for entry in fs::read_dir(folder)? {
		let path = entry?.path();

		if path.is_dir() {
			found.extend(everything(&path)?);
			found.insert(path, None);
		} else {
			found.insert(path.clone(), Some(sha256(&fs::read(path)?)));
		}
	}

	Ok(found)
}

// A link in place of a folder for pictures leads out of the store. No query writes there and
// makes nothing there, and no run that drops the revision removes what is there, though
// queries drew it.
#[cfg(unix)]
#[test]
fn nothing_is_drawn_or_removed_through_a_link() -> Result<()> {
	use std::os::unix::fs::symlink;
	let bench = Bench::new()?;
	let made = publish_edits(&bench, 0..REVISIONS_KEPT)?;
	let store = Store::open(&bench.store())?;
	let pictures = bench.store().join("pictures");

	for (n, (whole, there)) in [(true, true), (true, false), (false, true), (false, false)]
		.into_iter()
		.enumerate()
	{
		let case = format!("whole: {whole}, there: {there}");
		let revision = id(&made[n])?;
		let writer = store.lock()?;
		save(&writer, revision, "wall@front.png")?;
		let link = if whole {
			pictures.clone()
		} else {
			pictures.join(revision)
		};
		let outside = bench.root.path().join(format!("outside-{n}"));
		let target = outside.join("deep");
		fs::create_dir(&outside)?;
		fs::write(outside.join("notes.md"), "mine")?;
		fs::rename(&link, &target)?;

		if !there {
			fs::remove_dir_all(&target)?;
		}

		symlink(&target, &link)?;
		let before = everything(&outside)?;

		for name in ["wall@front.png", "wall@new.png"] {
			let error = save(&writer, revision, name).expect_err("a folder that is a link");
			let failure = error.downcast_ref::<Failure>().context("a failure")?;
			assert_eq!(failure.detail().code, Code::InvalidStore, "{failure}");
			let advice = format!("move {} away", link.display());
			ensure!(failure.detail().next.contains(&advice), "{case}: {failure}");
		}

		assert_eq!(everything(&outside)?, before, "{case}, asked for a picture");

		// The advice, followed. Then the link is put back.
		let aside = bench.root.path().join(format!("link-{n}"));
		fs::rename(&link, &aside)?;
		let drawn = save(&writer, revision, "wall@new.png")?;
		ensure!(drawn.is_file(), "{case}, drawn in the store");
		assert_eq!(everything(&outside)?, before, "{case}, drawn in the store");
		fs::remove_dir_all(&link)?;
		fs::rename(&aside, &link)?;
		drop(writer);
		let edit = REVISIONS_KEPT + n;
		publish_edits(&bench, edit..edit + 1)?;
		ensure!(!made[n].exists(), "{case}: the oldest revision goes");
		publish_edits(&bench, edit..edit + 1)?;
		assert_eq!(everything(&outside)?, before, "{case}, after two runs");
		ensure!(link.is_symlink(), "{case}");
		fs::rename(&link, &aside)?;
	}

	Ok(())
}

// Drawing takes no turn, so a run can drop a revision while a query draws it. The picture
// would belong to nothing, and the answer would name a revision that is not there.
#[test]
fn a_picture_of_a_revision_that_went_is_not_written() -> Result<()> {
	let bench = Bench::new()?;
	let made = publish_edits(&bench, 0..REVISIONS_KEPT)?;
	let store = Store::open(&bench.store())?;
	let revision = id(&made[0])?;
	let kept = save(&store.lock()?, id(&made[2])?, "wall@front.png")?;
	// Drawn by now, and not yet written.
	publish_edits(&bench, REVISIONS_KEPT..REVISIONS_KEPT + 1)?;
	ensure!(!made[0].exists(), "the oldest revision goes");
	let before = files(&bench.store())?;
	let error = save(&store.lock()?, revision, "wall@front.png").expect_err("no revision");
	let failure = error.downcast_ref::<Failure>().context("a failure")?;
	assert_eq!(failure.detail().code, Code::UnknownRevision, "{failure}");
	ensure!(failure.detail().message.contains(revision), "{failure}");
	assert_eq!(failure.detail().allowed, Some(json!(store.known()?)));
	assert_eq!(files(&bench.store())?, before);
	ensure!(!bench.store().join("pictures").join(revision).exists());
	ensure!(kept.is_file());
	Ok(())
}

// Every path of a revision and of its pictures is made of names in files that anybody can
// edit. Here they lead to real files outside the store, with the bytes that the record asks
// for. Nothing asked of such a store reads or writes one of them.
#[test]
fn names_that_lead_out_of_the_store_are_refused() -> Result<()> {
	type Edit = fn(&mut Value);
	let cases: [(&str, &str, Edit); 14] = [
		("record", "a file above the store", |r| {
			r["outputs"][0]["file"] = json!("../../../escaped.glb");
		}),
		("record", "another name of the same file", |r| {
			r["outputs"][0]["file"] = json!("./house_wall_right.glb");
		}),
		("record", "a file in a folder", |r| {
			r["outputs"][0]["file"] = json!("deep/escaped.glb");
		}),
		("record", "a file in a folder of Windows", |r| {
			r["outputs"][0]["file"] = json!("..\\..\\..\\escaped.glb");
		}),
		("record", "a file from the root", |r| {
			r["outputs"][0]["file"] = json!("/escaped.glb");
		}),
		("record", "no name", |r| r["outputs"][0]["file"] = json!("")),
		("record", "the folder", |r| {
			r["outputs"][0]["file"] = json!(".");
		}),
		("record", "the folder above", |r| {
			r["outputs"][0]["file"] = json!("..");
		}),
		("record", "a hidden file", |r| {
			r["outputs"][0]["file"] = json!(".glb");
		}),
		("record", "a texture above the store", |r| {
			r["textures"] = json!([{
				"file": "../../../escaped.ktx2",
				"step": "colour",
				"sha256": sha256(b"texture"),
				"bytes": 7,
				"width": 4,
				"height": 4,
			}]);
		}),
		("record", "a revision outside", |r| {
			r["revision"] = json!("../../away/real");
		}),
		("record", "another revision", |r| {
			r["revision"] = json!("0123456789abcdef");
		}),
		("head", "a revision outside", |h| {
			h["revision"] = json!("../../away/real");
		}),
		("head", "an earlier revision outside", |h| {
			h["previous"] = json!("../../away/real");
		}),
	];

	for (file, what, edit) in cases {
		let case = format!("{file}: {what}");
		let bench = Bench::new()?;
		let made = publish_edits(&bench, 0..2)?;
		let current = made.last().context("a revision")?;
		let root = bench.root.path();
		let away = root.join("away/real");
		fs::create_dir_all(&away)?;

		for published in files(current)?.into_keys() {
			fs::copy(
				&published,
				away.join(published.file_name().context("a name")?),
			)?;
		}

		let real = bench.record()?;
		fs::copy(
			current.join(&real.outputs[0].file),
			root.join("escaped.glb"),
		)?;
		fs::write(root.join("escaped.ktx2"), "texture")?;
		let outside = away.join("revision.json");
		let mut record = parsed(&fs::read_to_string(&outside)?);
		record["revision"] = json!("../../away/real");
		fs::write(&outside, record.to_string())?;

		let target = if file == "head" {
			bench.store().join("head.json")
		} else {
			current.join("revision.json")
		};
		let mut document = parsed(&fs::read_to_string(&target)?);
		edit(&mut document);
		fs::write(&target, document.to_string())?;

		let part = document["outputs"][0]["file"]
			.as_str()
			.unwrap_or(&real.outputs[0].file)
			.to_owned();
		let camera = bench.camera_file(&small(WALL_CAMERA, |_| {}))?;
		let shot = || Shot {
			part: part.clone(),
			camera: camera.clone(),
			clay: false,
		};
		let before = files(root)?;
		let queries = [
			Query::Summary,
			Query::Budget,
			Query::Measure { part: part.clone() },
			Query::Section {
				part: part.clone(),
				axis: 1,
				at_mm: 100.,
			},
			Query::Changes { from: None },
			Query::Picture(shot()),
			Query::Silhouette(shot()),
			Query::Difference {
				shot: shot(),
				from: None,
				threshold: 8,
			},
			Query::Turntable {
				shot: shot(),
				views: 2,
			},
		];

		for (n, query) in queries.iter().enumerate() {
			let failure = bench.ask(query).expect_err(&format!("{case}, query {n}"));
			let detail = failure.detail();
			assert_eq!(detail.code, Code::InvalidStore, "{case}, {n}: {failure}");
			let named = target.display().to_string();
			ensure!(detail.message.contains(&named), "{case}, {n}: {failure}");
			assert_eq!(files(root)?, before, "{case}, query {n}");
		}

		// The same recipe again, which would answer with the revision that is there.
		let mut all = before.clone();
		let failure = bench.run(&parsed(&fs::read_to_string(root.join("recipe.json"))?));
		let failure = failure.expect_err(&case);
		assert_eq!(
			failure.detail().code,
			Code::InvalidStore,
			"{case}: {failure}"
		);
		let mut after = files(root)?;
		let report = bench.store().join("last-run.json");
		all.remove(&report);
		after.remove(&report);
		assert_eq!(after, all, "{case}, run again");
	}

	Ok(())
}

// A model names its textures itself. They are beside it, or they are not read.
#[test]
fn a_model_reads_no_texture_from_another_folder() -> Result<()> {
	let bench = Bench::new()?;
	let folder = bench.root.path().join("models");
	fs::create_dir(&folder)?;

	for path in [
		folder.join("skin.ktx2"),
		bench.root.path().join("skin.ktx2"),
	] {
		fs::write(path, "texture")?;
	}

	assert_eq!(beside(&folder, "skin.ktx2").as_deref(), Ok(&b"texture"[..]));
	let root = bench.root.path().join("skin.ktx2").display().to_string();

	for name in ["../skin.ktx2", "./skin.ktx2", &root, "", ".", ".."] {
		let why = beside(&folder, name).expect_err(name);
		ensure!(why.contains("not the name of a published texture"), "{why}");
	}

	Ok(())
}

/// The row's proof. The preview sends the renderer its own ops and draws once. The
/// game builds a world of components, lets its scene sync turn them into ops, and
/// draws as many frames as its own still does. Both end in the same renderer, so
/// what can drift is everything before it: the camera's rotation, the clip planes,
/// the light, the shadow maps, the post-processing and the device each one opens.
#[test]
#[ignore = "needs a GPU or a software Vulkan adapter"]
fn game_and_preview_draw_the_same_picture() -> Result<()> {
	let studio = Studio::open().context(NEEDS_GPU)?;
	let stone = stone()?;
	let wall = Bench::new()?;
	wall.run(&untextured(WALL))?;
	let cases = [
		("stone", &stone, small(STONE_CAMERA, |_| {}), Vec3::Y),
		(
			"stone on the ground, with shadow maps",
			&stone,
			small(STONE_CAMERA, |c| c["ground"] = json!(true)),
			Vec3::Y,
		),
		(
			"stone from above, brighter and under a blue light",
			&stone,
			small(STONE_CAMERA, |c| {
				c["eyeM"] = json!([0, 0.3, 0]);
				c["exposure"] = json!(1.5);
				c["light"] = json!({"colour": [0.5, 0.6, 1], "intensity": 2, "ambient": 0.4});
				c["backdrop"] = json!([0.3, 0.1, 0.1]);
			}),
			Vec3::NEG_Z,
		),
		(
			"stone with frames mixed over time",
			&stone,
			small(STONE_CAMERA, |c| {
				c["edges"] = json!("overTime");
				c["ground"] = json!(true);
				// 24 stills of 65 frames each are slow without a GPU.
				c["size"] = json!([96, 64]);
			}),
			Vec3::Y,
		),
		("wall", &wall, small(WALL_CAMERA, |_| {}), Vec3::Y),
	];

	for (what, bench, camera, up) in cases {
		let preview = bench.preview(&studio, &camera, Pass::Picture)?;
		let compared = |way: &str, light: [f64; 3]| -> Result<Difference> {
			let (apart, _, _) = bench.game(&camera, up, light)?.compare(&preview, 0);
			println!(
				"PROOF {what}, {way}: mean {:.4}, max {}, different pixels {} of {}",
				apart.mean,
				apart.max,
				apart.different_pixels,
				camera.size[0] * camera.size[1]
			);
			Ok(apart)
		};
		let apart = compared("the camera's light", camera.light.travel())?;
		// A game may hold the numbers of the file instead. It rounds them to single precision
		// before the renderer makes them one long, where a preview does it after, and that
		// can move a pixel by the smallest step there is.
		let as_written = compared("its light as written", camera.light.direction)?;
		ensure!(
			bench
				.preview(&studio, &camera, Pass::Mask)?
				.silhouette()
				.covered_pixels
				> 500,
			"{what}: the model is in the picture, so equal frames are not two empty ones"
		);
		ensure!(
			apart.max == 0,
			"{what}: the game and the preview differ: {apart:?}"
		);
		ensure!(
			as_written.max <= 1,
			"{what}: more than rounding parts them: {as_written:?}"
		);
	}

	Ok(())
}

#[test]
#[ignore = "needs a GPU or a software Vulkan adapter"]
fn picture_repeats_and_reports_what_the_model_covers() -> Result<()> {
	let bench = stone()?;
	let camera = small(STONE_CAMERA, |_| {});
	let shot = bench.shot("beach_stone.glb", &camera)?;
	let before = published(&bench.store())?;
	let first = bench.ask(&Query::Picture(shot))?;
	let again = bench.ask(&Query::Picture(bench.shot("beach_stone.glb", &camera)?))?;
	ensure!(
		first["picture"]["rgbaSha256"] == again["picture"]["rgbaSha256"],
		"a second process draws the same pixels"
	);
	ensure!(
		published(&bench.store())? == before,
		"a picture changes nothing that was published"
	);

	let file = PathBuf::from(first["picture"]["file"].as_str().context("a path")?);
	let decoder = png::Decoder::new(std::io::BufReader::new(fs::File::open(&file)?));
	let mut reader = decoder.read_info()?;
	let mut rgba = vec![0; reader.output_buffer_size()];
	let info = reader.next_frame(&mut rgba)?;
	let saved = Frame {
		width: info.width,
		height: info.height,
		rgba,
	};
	ensure!(
		json!(saved.sha256()) == first["picture"]["rgbaSha256"],
		"the digest is of the pixels in the file"
	);

	let covers = &first["silhouette"];
	let [left, top, width, height] = serde_json::from_value::<[u32; 4]>(covers["boxPx"].clone())?;
	ensure!(left > 0 && top > 0 && left + width < 192 && top + height < 128);
	ensure!(covers["cutBy"] == json!([]), "the whole stone is in view");
	ensure!(
		width > height,
		"the stone is wider than it is tall from here"
	);
	let share = covers["coverage"].as_f64().context("a number")?;
	ensure!(
		(0.1..0.6).contains(&share),
		"it covers {share} of the picture"
	);
	ensure!(
		bench.ask(&Query::Silhouette(bench.shot("beach_stone.glb", &camera)?))?["silhouette"]
			== *covers,
		"the silhouette alone is the same answer"
	);

	let near = small(STONE_CAMERA, |c| c["eyeM"] = json!([0.02, 0.03, 0.06]));
	let cut = bench.ask(&Query::Silhouette(bench.shot("beach_stone.glb", &near)?))?;
	ensure!(
		cut["silhouette"]["cutBy"].as_array().map(Vec::len) == Some(4),
		"too close, and the picture cuts the stone off on every side"
	);
	Ok(())
}

// The whole way, in the words that an agent types: a picture is asked for, somebody puts
// their own beside it, and edits push its revision out.
#[test]
#[ignore = "needs a GPU or a software Vulkan adapter"]
fn a_picture_asked_for_goes_and_the_one_beside_it_stays() -> Result<()> {
	let bench = Bench::new()?;
	let made = publish_edits(&bench, 0..1)?;
	let camera = bench.camera_file(&small(WALL_CAMERA, |_| {}))?;
	let words = [
		"query",
		&bench.store().display().to_string(),
		"turntable",
		"house_wall_right.glb",
		"--camera",
		&camera.display().to_string(),
		"--views",
		"2",
	]
	.map(str::to_owned);
	let ask = || cli::reply(&words, &[], &FIXED).context("`query` is a recipe command");
	let answer = ask()??;
	let drawn = [
		&answer["views"][0]["picture"],
		&answer["views"][1]["picture"],
		&answer["sheet"]["picture"],
	];
	let mut shown = Vec::new();

	for picture in drawn {
		let path = PathBuf::from(picture["file"].as_str().context("a file")?);
		let bytes = fs::read(&path)?;
		assert_eq!(picture["bytes"], bytes.len());
		// Any reader of PNG files reads it, and finds the pixels that were drawn.
		let mut reader = png::Decoder::new(std::io::Cursor::new(&bytes)).read_info()?;
		let mut rgba = vec![0; reader.output_buffer_size()];
		reader.next_frame(&mut rgba)?;
		assert_eq!(picture["rgbaSha256"], sha256(&rgba).as_str());
		shown.push((path, bytes));
	}

	ensure!(ask()?? == answer, "asked again, it is the same answer");
	let personal = shown[0].0.with_file_name("personal.png");
	fs::write(&personal, &shown[0].1)?;
	let notes = shown[0].0.with_file_name("write-up.md");
	fs::write(&notes, "mine")?;
	publish_edits(&bench, 1..REVISIONS_KEPT)?;
	ensure!(shown.iter().all(|(path, _)| path.is_file()));
	publish_edits(&bench, REVISIONS_KEPT..REVISIONS_KEPT + 2)?;
	ensure!(!made[0].exists(), "its revision is gone");
	let left: Vec<_> = shown.iter().filter(|(path, _)| path.exists()).collect();
	ensure!(left.is_empty(), "{} drawn pictures are left", left.len());
	assert_eq!(fs::read(personal)?, shown[0].1);
	assert_eq!(fs::read(notes)?, b"mine");
	Ok(())
}

// One way for the light is one light, however long it was written.
#[test]
#[ignore = "needs a GPU or a software Vulkan adapter"]
fn a_light_of_any_length_draws_one_picture() -> Result<()> {
	let bench = stone()?;
	let drawn = |direction: [f64; 3]| -> Result<Vec<Value>> {
		let shot = || bench.shot("beach_stone.glb", &lit(direction));
		let picture = bench.ask(&Query::Picture(shot()?))?;
		let table = bench.ask(&Query::Turntable {
			shot: shot()?,
			views: 3,
		})?;
		let views = table["views"].as_array().context("views")?;
		Ok([&picture["picture"]]
			.into_iter()
			.chain(views.iter().map(|view| &view["picture"]))
			.chain([&table["sheet"]["picture"]])
			.map(|picture| picture["rgbaSha256"].clone())
			.collect())
	};
	let expected = drawn(SAME_LIGHT[0])?;
	assert_eq!(expected.len(), 5);

	for direction in SAME_LIGHT {
		assert_eq!(drawn(direction)?, expected, "{direction:?}");
	}

	ensure!(
		drawn([-1., -1., 0.])?[0] != expected[0],
		"light from the other side is another picture"
	);
	Ok(())
}

// The two asked for one after the other, as an agent types them. Each had the name of the
// other, and the second took its place.
#[test]
#[ignore = "needs a GPU or a software Vulkan adapter"]
fn two_pictures_asked_for_are_two_files() -> Result<()> {
	let bench = Bench::new()?;
	let mut recipe = untextured(STONE);
	recipe["outputs"][0]["file"] = json!("rock.glb");
	recipe["outputs"][1]["file"] = json!("rock.lod1.glb");
	bench.run(&recipe)?;
	let ask = |part: &str, camera: &str, clay: bool| -> Result<Value> {
		let camera = bench.camera_file(&small(STONE_CAMERA, |c| c["name"] = json!(camera)))?;
		let mut words = vec![
			"query".to_owned(),
			bench.store().display().to_string(),
			"picture".to_owned(),
			part.to_owned(),
			"--camera".to_owned(),
			camera.display().to_string(),
		];
		words.extend(clay.then(|| "--clay".to_owned()));
		let reply = cli::reply(&words, &[], &FIXED).context("`query` is a recipe command")?;
		Ok(reply?["picture"].clone())
	};
	let pictures = [
		ask("rock.glb", "lod1", true)?,
		ask("rock.lod1.glb", "clay", false)?,
	];

	for (picture, name) in pictures
		.iter()
		.zip(["rock@lod1.clay.png", "rock.lod1@clay.png"])
	{
		let file = PathBuf::from(picture["file"].as_str().context("a file")?);
		assert_eq!(file.file_name().and_then(|name| name.to_str()), Some(name));
		let mut reader = png::Decoder::new(std::io::Cursor::new(fs::read(file)?)).read_info()?;
		let mut rgba = vec![0; reader.output_buffer_size()];
		reader.next_frame(&mut rgba)?;
		assert_eq!(picture["rgbaSha256"], sha256(&rgba).as_str(), "{name}");
	}

	Ok(())
}

// The same for what an agent types.
#[cfg(unix)]
#[test]
#[ignore = "needs a GPU or a software Vulkan adapter"]
fn a_picture_asked_for_is_not_drawn_through_a_link() -> Result<()> {
	let bench = Bench::new()?;
	publish_edits(&bench, 0..1)?;
	let outside = bench.root.path().join("outside");
	fs::create_dir(&outside)?;
	std::os::unix::fs::symlink(&outside, bench.store().join("pictures"))?;
	let camera = bench.camera_file(&small(WALL_CAMERA, |_| {}))?;
	let words = [
		"query",
		&bench.store().display().to_string(),
		"picture",
		"house_wall_right.glb",
		"--camera",
		&camera.display().to_string(),
	]
	.map(str::to_owned);
	let failure = cli::reply(&words, &[], &FIXED)
		.context("`query` is a recipe command")?
		.expect_err("a folder that is a link");
	assert_eq!(failure.detail().code, Code::InvalidStore, "{failure}");
	assert_eq!(everything(&outside)?, BTreeMap::new());
	Ok(())
}

#[test]
#[ignore = "needs a GPU or a software Vulkan adapter"]
fn a_camera_that_misses_is_told_where_to_look() -> Result<()> {
	let bench = stone()?;
	let away = small(STONE_CAMERA, |c| c["targetM"] = json!([0.3, 0.5, 0.9]));
	let failure = bench
		.ask(&Query::Picture(bench.shot("beach_stone.glb", &away)?))
		.expect_err("nothing of the stone is in view");
	let detail = failure.detail();
	ensure!(detail.code == Code::OutOfView && detail.field.as_deref() == Some("eyeM"));
	// The advice is followed as it is written, and shows the whole stone from the side
	// the eye was on.
	let advised = |field: &str| -> Result<Value> {
		let (_, rest) = detail
			.next
			.split_once(&format!("`{field}` to "))
			.context("the field is named")?;
		let end = rest.find(']').context("three numbers")?;
		Ok(serde_json::from_str(&rest[..=end])?)
	};
	let aimed = small(STONE_CAMERA, |c| {
		c["targetM"] = advised("targetM").expect("a target");
		c["eyeM"] = advised("eyeM").expect("an eye");
	});
	let found = bench.ask(&Query::Silhouette(bench.shot("beach_stone.glb", &aimed)?))?;
	ensure!(found["silhouette"]["cutBy"] == json!([]));
	ensure!(found["silhouette"]["coverage"].as_f64() > Some(0.05));
	ensure!(
		aimed.eye_m[1] > 0.05 && aimed.eye_m[2] > 0.,
		"above the stone and in front of it, as before: {:?}",
		aimed.eye_m
	);

	// Two pictures of nothing are equal. That is no answer about the stone.
	let blind = bench
		.ask(&Query::Difference {
			shot: bench.shot("beach_stone.glb", &away)?,
			from: Some(bench.record()?.id),
			threshold: 0,
		})
		.expect_err("neither revision is in view");
	ensure!(blind.detail().code == Code::OutOfView);

	let both = bench
		.ask(&Query::Picture(bench.shot("beach_stone", &aimed)?))
		.expect_err("the node has two levels");
	ensure!(both.detail().code == Code::UnknownPart);
	ensure!(both.detail().allowed == Some(json!(["beach_stone.glb", "beach_stone_lod1.glb"])));
	Ok(())
}

#[test]
#[ignore = "needs a GPU or a software Vulkan adapter"]
fn difference_sees_an_edit_and_nothing_else() -> Result<()> {
	let bench = stone()?;
	let camera = small(STONE_CAMERA, |_| {});
	let first = bench.record()?.id;
	let mut recipe = untextured(STONE);
	recipe["steps"][0]["profile"]["halfSizeM"][1] = json!(0.016);
	bench.run(&recipe)?;
	let asked = |from: Option<&str>, threshold: u8| -> Result<Value> {
		Ok(bench.ask(&Query::Difference {
			shot: bench.shot("beach_stone.glb", &camera)?,
			from: from.map(str::to_owned),
			threshold,
		})?)
	};

	let taller = asked(None, 8)?;
	ensure!(taller["from"] == json!(first) && taller["identical"] == json!(false));
	let apart = &taller["difference"];
	ensure!(
		apart["max"].as_u64() > Some(8),
		"a taller stone moves its outline"
	);
	let (any, over) = (
		apart["differentPixels"].as_u64(),
		apart["overThreshold"].as_u64(),
	);
	ensure!(over > Some(0) && over <= any && any < Some(192 * 128 / 2));
	let grew = |side: &str| taller["silhouettes"][side]["boxPx"][3].as_u64();
	ensure!(
		grew("to") > grew("from"),
		"and covers more rows than before"
	);

	for side in ["from", "to", "difference"] {
		let file = taller["pictures"][side]["file"]
			.as_str()
			.context("a path")?;
		ensure!(PathBuf::from(file).is_file(), "{side} is written");
	}

	let same = asked(Some(&bench.record()?.id), 0)?;
	ensure!(same["identical"] == json!(true) && same["difference"]["max"] == json!(0));
	ensure!(same["difference"]["boxPx"] == Value::Null);

	recipe["outputs"][0]["file"] = json!("renamed.glb");
	bench.run(&recipe)?;
	let renamed = bench
		.ask(&Query::Difference {
			shot: bench.shot("renamed.glb", &camera)?,
			from: Some(first),
			threshold: 8,
		})
		.expect_err("the first revision has no such file");
	ensure!(renamed.detail().code == Code::UnknownPart);
	Ok(())
}

#[test]
#[ignore = "needs a GPU or a software Vulkan adapter"]
fn turntable_views_are_cameras_of_their_own() -> Result<()> {
	let bench = stone()?;
	let camera = small(STONE_CAMERA, |_| {});
	let file = bench.camera_file(&camera)?;
	let turn = |views: usize| {
		bench.ask(&Query::Turntable {
			shot: Shot {
				part: "beach_stone.glb".to_owned(),
				camera: file.clone(),
				clay: false,
			},
			views,
		})
	};
	let table = turn(4)?;
	let views = table["views"].as_array().context("views")?;
	ensure!(views.len() == 4);
	let digest = |view: &Value| view["picture"]["rgbaSha256"].clone();
	let plain = bench.ask(&Query::Picture(bench.shot("beach_stone.glb", &camera)?))?;
	ensure!(
		digest(&views[0]) == digest(&plain),
		"the first view is the camera itself"
	);
	let distinct: std::collections::BTreeSet<_> =
		views.iter().map(|view| digest(view).to_string()).collect();
	ensure!(
		distinct.len() == 4,
		"a stone looks different from each side"
	);

	// Any view can be kept as a camera file of its own.
	let third = small(STONE_CAMERA, |c| {
		c["name"] = json!("third");
		c["eyeM"] = views[2]["eyeM"].clone();
		c["light"]["direction"] = views[2]["lightDirection"].clone();
	});
	let kept = bench.ask(&Query::Picture(bench.shot("beach_stone.glb", &third)?))?;
	ensure!(digest(&kept) == digest(&views[2]));

	let sheet = &table["sheet"];
	ensure!(sheet["columns"] == json!(2) && sheet["rows"] == json!(2));
	ensure!(sheet["picture"]["width"] == json!(384) && sheet["picture"]["height"] == json!(256));

	ensure!(turn(1).expect_err("one view is a picture").detail().code == Code::Usage);
	let large = camera_sized(&camera, [4096, 4096]);
	let failure = bench
		.ask(&Query::Turntable {
			shot: bench.shot("beach_stone.glb", &large)?,
			views: 9,
		})
		.expect_err("nine views of that size make a sheet too large");
	ensure!(failure.detail().code == Code::LimitExceeded);
	ensure!(failure.detail().field.as_deref() == Some("size"));
	Ok(())
}

fn camera_sized(camera: &Camera, size: [u32; 2]) -> Camera {
	let mut sized = camera.clone();
	sized.size = size;
	sized
}

// A mask is drawn from clay, and says what the textured model would: every sample of every
// edge is covered by the same geometry.
#[test]
#[ignore = "needs a GPU or a software Vulkan adapter"]
fn a_mask_is_the_same_without_the_textures() -> Result<()> {
	let bench = stone()?;
	let record = bench.record()?;
	let folder = Store::open(&bench.store())?.folder(&record.id);
	let studio = Studio::open().context(NEEDS_GPU)?;
	let alpha = |frame: &Frame| -> Vec<u8> {
		let pixels = frame.rgba.as_chunks::<4>().0;
		pixels.iter().map(|[_, _, _, alpha]| *alpha).collect()
	};

	for part in &record.outputs {
		let model = || studio::model(&folder, &part.file, false);
		let mut textured = model()?;
		ensure!(textured.outline.take().is_some(), "clay stands in for it");
		let mut whole = studio.stage(textured, part.measured.bounds_m)?;
		let mut plain = studio.stage(model()?, part.measured.bounds_m)?;

		for turn in [0., 50., 100., 220.] {
			let camera = small(STONE_CAMERA, |_| {}).turned(turn);
			let [whole, plain] = [
				whole.draw(&camera, Pass::Mask)?,
				plain.draw(&camera, Pass::Mask)?,
			];
			ensure!(alpha(&whole) == alpha(&plain), "{} at {turn}", part.file);
			ensure!(whole.silhouette() == plain.silhouette());
			ensure!(
				alpha(&plain).iter().any(|&share| share > 0 && share < 255),
				"some edge covers part of a pixel"
			);
		}
	}

	Ok(())
}

#[test]
#[ignore = "needs a GPU or a software Vulkan adapter"]
fn clay_shows_the_form_without_the_material() -> Result<()> {
	let bench = stone()?;
	let camera = small(STONE_CAMERA, |_| {});
	let game = bench.ask(&Query::Picture(bench.shot("beach_stone.glb", &camera)?))?;
	let mut shot = bench.shot("beach_stone.glb", &camera)?;
	shot.clay = true;
	let clay = bench.ask(&Query::Picture(shot))?;
	ensure!(clay["surface"] == json!("clay") && game["surface"] == json!("game"));
	ensure!(
		clay["silhouette"] == game["silhouette"],
		"clay changes no outline"
	);
	ensure!(clay["picture"]["rgbaSha256"] != game["picture"]["rgbaSha256"]);
	ensure!(clay["picture"]["file"] != game["picture"]["file"]);
	Ok(())
}
