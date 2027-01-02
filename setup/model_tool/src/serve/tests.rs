use super::{MAX_LINE, serve};
use crate::{
	FIXED, PIGMENT_FILES, cli,
	digest::sha256,
	failure::envelope,
	query::{self, Query, Shot},
	recipe_tests::{Bench, WALL, files, parsed, untextured},
	session::Session,
	store::Store,
	studio::Studio,
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
	cell::Cell,
	fs,
	io::{self, BufReader, Read, Write},
	path::Path,
};

fn replies(requests: &[u8]) -> Result<Vec<Value>> {
	let mut said = Vec::new();
	cli::serve(&mut &*requests, &mut said, &[])?;
	let text = String::from_utf8(said)?;
	text.lines()
		.map(|line| Ok(serde_json::from_str(line)?))
		.collect()
}

fn request(id: impl Into<Value>, args: &[&str]) -> String {
	json!({"id": id.into(), "args": args}).to_string() + "\n"
}

// What a process of its own prints for the same words.
fn alone(args: &[&str]) -> Result<Value> {
	let args: Vec<_> = args.iter().map(|&arg| arg.to_owned()).collect();
	let outcome = cli::reply(&args, &[], &FIXED).context("a recipe command")?;
	Ok(envelope(&outcome))
}

fn without_id(reply: &Value) -> Value {
	let mut reply = reply.clone();
	reply.as_object_mut().expect("an object").remove("id");
	reply
}

// An edit, and then every kind of question about it, from one process. Each reply is the
// one that a process of its own gives.
#[test]
fn a_reply_is_what_the_command_prints() -> Result<()> {
	let bench = Bench::new()?;
	let recipe = bench.recipe(&untextured(WALL))?;
	let (recipe, store) = (recipe.display().to_string(), bench.store());
	let store = store.to_str().context("a path in UTF-8")?;
	let run = ["run", &recipe, "--out", store];
	let first = replies(request("edit", &run).as_bytes())?;
	assert_eq!(first[0]["id"], json!("edit"));
	assert_eq!(first[0]["rebuilt"], json!(["earth[0]", "earth[1]"]));

	let asked: [&[&str]; 9] = [
		&["query", store, "status"],
		&["query", store, "summary"],
		&["query", store, "measure", "house_wall_right.glb"],
		&["query", store, "budget"],
		&["check", &recipe],
		&["describe", "revolve"],
		// Mistakes are answered in the same words too.
		&["query", store, "changes"],
		&["query", store, "sumary"],
		&["check", "no such recipe"],
	];
	let text: String = asked
		.iter()
		.enumerate()
		.map(|(index, args)| request(index, args))
		.collect();
	let served = replies(text.as_bytes())?;
	assert_eq!(served.len(), asked.len());

	for (index, (reply, args)) in served.iter().zip(asked).enumerate() {
		assert_eq!(reply["id"], json!(index));
		assert_eq!(without_id(reply), alone(args)?, "{args:?}");
	}

	Ok(())
}

// Whatever a line holds, it gets one reply, and the next line is read.
#[test]
fn a_mistake_takes_no_other_request_along() -> Result<()> {
	let long = "x".repeat(2 * MAX_LINE);
	let good = request(json!({"n": [7]}), &["describe", "revolve"]);
	let cases: [(&[u8], &str, Value); 11] = [
		(b"describe revolve", "usage", Value::Null),
		(b"{\"id\": 1, \"args\": [\"describe\"", "usage", Value::Null),
		(b"\xff\xfe", "usage", Value::Null),
		(b"[]", "usage", Value::Null),
		(b"{\"id\": 2}", "usage", json!(2)),
		(b"{\"id\": 3, \"args\": \"describe\"}", "usage", json!(3)),
		(
			b"{\"id\": 4, \"args\": [\"describe\"], \"cwd\": \"/\"}",
			"usage",
			json!(4),
		),
		(b"{\"id\": 5, \"args\": []}", "usage", json!(5)),
		// Commands that print something else, time this process, or read its requests.
		(b"{\"id\": 6, \"args\": [\"cube\"]}", "usage", json!(6)),
		(
			b"{\"id\": 7, \"args\": [\"describe\", \"--pretty\"]}",
			"usage",
			json!(7),
		),
		(long.as_bytes(), "limit-exceeded", Value::Null),
	];

	for (line, code, id) in cases {
		let what = String::from_utf8_lossy(&line[..line.len().min(60)]);
		let said = replies(&[line, b"\n\n  \n", good.as_bytes()].concat())?;
		assert_eq!(said.len(), 2, "{what}: blank lines ask nothing");
		assert_eq!(said[0]["ok"], json!(false), "{what}");
		assert_eq!(said[0]["error"]["code"], json!(code), "{what}");
		assert_eq!(said[0]["id"], id, "{what}");
		assert_eq!(said[1]["ok"], json!(true), "{what}");
		assert_eq!(said[1]["id"], json!({"n": [7]}), "{what}");
	}

	// The last line needs no end, and no request at all is no mistake.
	assert_eq!(replies(good.trim_end().as_bytes())?.len(), 1);
	assert_eq!(replies(b"")?, Vec::<Value>::new());
	Ok(())
}

// A line of exactly the limit is a request, and one byte more is not.
#[test]
fn a_line_is_as_long_as_it_may_be() -> Result<()> {
	let request = |length: usize| {
		let [start, end] = ["{\"args\": [\"describe\", \"", "\"]}"];
		let word = "x".repeat(length - start.len() - end.len());
		[start, &word, end, "\n"].concat()
	};
	let codes: Vec<_> = [MAX_LINE, MAX_LINE + 1]
		.into_iter()
		.map(|length| Ok(replies(request(length).as_bytes())?[0]["error"]["code"].clone()))
		.collect::<Result<_>>()?;
	assert_ne!(codes[0], json!("limit-exceeded"));
	assert_eq!(codes[1], json!("limit-exceeded"));
	Ok(())
}

// Sends a request only when every one before it has its reply.
struct Caller<'a> {
	sent: usize,
	replied: &'a Cell<usize>,
}

impl Read for Caller<'_> {
	fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
		if self.sent != self.replied.get() {
			return Err(io::Error::other("the last reply has not come"));
		}

		if self.sent == 3 {
			return Ok(0);
		}

		self.sent += 1;
		let mut request: &[u8] = b"{\"args\": [\"describe\"]}\n";
		request.read(into)
	}
}

// Keeps what it is given until it is told to pass it on, as a pipe's buffer does.
struct Line<'a> {
	held: Vec<u8>,
	replied: &'a Cell<usize>,
}

impl Write for Line<'_> {
	fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
		self.held.write(bytes)
	}

	fn flush(&mut self) -> io::Result<()> {
		let lines = self.held.drain(..).filter(|&byte| byte == b'\n').count();
		self.replied.set(self.replied.get() + lines);
		Ok(())
	}
}

#[test]
fn a_caller_may_wait_for_each_reply() -> Result<()> {
	let replied = &Cell::new(0);
	let mut requests = BufReader::new(Caller { sent: 0, replied });
	let held = Vec::new();
	serve(&mut requests, &mut Line { held, replied }, |_| {
		Ok(json!({}))
	})?;
	assert_eq!(replied.get(), 3);
	Ok(())
}

fn camera(folder: &Path, name: &str, edit: impl FnOnce(&mut Value)) -> Result<String> {
	let mut camera = json!({
		"version": 1, "name": name, "eyeM": [0.12, 0.1, 0.24], "targetM": [0, 0, 0],
		"fovYDeg": 30, "size": [160, 120],
	});
	edit(&mut camera);
	let path = folder.join(format!("{name}.camera.json"));
	fs::write(&path, camera.to_string())?;
	Ok(path.display().to_string())
}

// Pictures of two revisions from several cameras, in an order that leaves something of
// every kind behind for the next: models with and without textures, shadows, and frames
// that are mixed over time. Each reply and each file is the one of a fresh process.
#[test]
#[ignore = "needs a GPU or a software Vulkan adapter"]
fn what_is_kept_changes_no_picture() -> Result<()> {
	Studio::open().context("this test draws")?;
	let bench = Bench::new()?.with_pigment()?;
	let mut recipe = parsed(crate::recipe_tests::STONE);
	bench.run(&recipe)?;
	recipe["steps"][4]["roughness"] = json!(0.3);
	bench.run(&recipe)?;
	let store = bench.store();
	let folder = bench.root.path();
	let plain = camera(folder, "plain", |_| {})?;
	let ground = camera(folder, "ground", |camera| camera["ground"] = json!(true))?;
	let mixed = camera(folder, "mixed", |camera| {
		camera["ground"] = json!(true);
		camera["edges"] = json!("overTime");
		camera["size"] = json!([64, 48]);
	})?;
	let store = store.to_str().context("a path in UTF-8")?;
	let (near, far) = ("beach_stone.glb", "beach_stone_lod1.glb");
	let asked: [&[&str]; 11] = [
		&["query", store, "picture", near, "--camera", &ground],
		&["query", store, "silhouette", far, "--camera", &plain],
		&["query", store, "picture", near, "--camera", &mixed],
		&[
			"query", store, "picture", near, "--camera", &plain, "--clay",
		],
		&["query", store, "picture", near, "--camera", &plain],
		&["query", store, "difference", near, "--camera", &ground],
		&["query", store, "picture", near, "--camera", &ground],
		&["query", store, "picture", near, "--camera", &mixed],
		&[
			"query",
			store,
			"turntable",
			near,
			"--camera",
			&ground,
			"--views",
			"3",
		],
		&["query", store, "picture", far, "--camera", &ground],
		&["query", store, "silhouette", near, "--camera", &plain],
	];
	let pictures = bench.store().join("pictures");
	let mut expected = Vec::new();

	for args in asked {
		expected.push(alone(args)?);
	}

	let drawn = files(&pictures)?;
	fs::remove_dir_all(&pictures)?;
	let text: String = asked.iter().map(|args| request(0, args)).collect();
	let served = replies([text.as_str(), &text].concat().as_bytes())?;

	for (index, reply) in served.iter().enumerate() {
		let turn = index % asked.len();
		ensure!(reply["ok"] == json!(true), "{reply}");
		ensure!(without_id(reply) == expected[turn], "{:?}", asked[turn]);
	}

	ensure!(served.len() == 2 * asked.len());
	ensure!(files(&pictures)? == drawn, "the files differ");
	Ok(())
}

// A picture that is still in memory is no answer about files that are no longer the ones
// it was drawn from.
#[test]
#[ignore = "needs a GPU or a software Vulkan adapter"]
fn what_is_kept_does_not_hide_a_file_that_changed() -> Result<()> {
	Studio::open().context("this test draws")?;
	let bench = Bench::new()?.with_pigment()?;
	let reply = bench.run(&parsed(crate::recipe_tests::STONE))?;
	let folder = bench.store().join("revisions").join(
		reply["revision"]
			.as_str()
			.context("a revision under its name")?,
	);
	let shot = || Shot {
		part: "beach_stone.glb".into(),
		camera: bench.root.path().join("plain.camera.json"),
		clay: true,
	};
	camera(bench.root.path(), "plain", |_| {})?;
	let mut session = Session::default();
	let mut ask = |query: &Query| -> Result<Value> {
		let store = Store::open(&bench.store())?;
		Ok(query::answer(&store, None, query, &mut session)?)
	};
	let first = ask(&Query::Picture(shot()))?;
	ensure!(ask(&Query::Picture(shot()))? == first);

	// One that clay does not even read: the revision is proved as a whole.
	let texture = folder.join("beach_stone_colour.ktx2");
	let good = fs::read(&texture)?;
	fs::remove_file(&texture)?;
	fs::write(&texture, "changed")?;
	ensure!(ask(&Query::Picture(shot())).is_err());
	ensure!(ask(&Query::Silhouette(shot())).is_err());
	fs::write(&texture, good)?;
	ensure!(ask(&Query::Picture(shot()))? == first);
	Ok(())
}

// A model names its textures and does not hold them. So the same model can look different
// in two revisions, and a picture of one must not be given for the other.
#[test]
#[ignore = "needs a GPU or a software Vulkan adapter"]
fn what_is_kept_goes_by_the_textures_too() -> Result<()> {
	Studio::open().context("this test draws")?;
	let bench = Bench::new()?.with_pigment()?;
	let recipe = parsed(crate::recipe_tests::STONE);
	let first = bench.run(&recipe)?;
	let lock = bench.root.path().join("inputs.lock.json");
	let pigment = bench.root.path().join(PIGMENT_FILES[0]);
	let pixels = fs::read(&pigment)?;
	let darker: Vec<_> = pixels.iter().map(|value| value / 2).collect();
	let named = fs::read_to_string(&lock)?.replace(&sha256(&pixels), &sha256(&darker));
	fs::write(&lock, named)?;
	fs::write(&pigment, darker)?;
	let second = bench.run(&recipe)?;

	let store = bench.store();
	let models = [&first, &second].map(|reply| {
		let folder = store.join("revisions");
		let name = reply["revision"].as_str().expect("a name");
		fs::read(folder.join(name).join("beach_stone.glb"))
	});
	let [old, new] = models;
	ensure!(old? == new?, "this is about one model under two textures");

	let camera = camera(bench.root.path(), "plain", |_| {})?;
	let store = store.to_str().context("a path in UTF-8")?;
	let (part, flag) = ("beach_stone.glb", "--camera");
	let asked = [&first, &second].map(|reply| {
		let revision = reply["revision"].as_str().expect("a name");
		[
			"query",
			store,
			"picture",
			part,
			flag,
			&camera,
			"--revision",
			revision,
		]
	});
	let text: String = asked.iter().map(|args| request(0, args)).collect();
	let served = replies(text.as_bytes())?;
	let pixels = |reply: &Value| reply["picture"]["rgbaSha256"].clone();
	ensure!(pixels(&served[0]) != pixels(&served[1]));

	for (reply, args) in served.iter().zip(asked) {
		ensure!(without_id(reply) == alone(&args)?);
	}

	Ok(())
}
