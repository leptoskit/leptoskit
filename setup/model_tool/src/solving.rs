//! The fits and warps of a recipe as an evaluation runs them: what they read, what names
//! their results, what a store keeps of them, and what a reply says.
//!
//! A fit is kept as the few numbers that it found. They are enough to build its surface in
//! a moment, so a warp that is edited starts from them and nothing is fitted again.
use crate::{
	basis::Basis,
	evaluate::{Kind, Outside, SOLVE, key},
	failure::{Code, Failure, Result},
	fit::{self, Solved},
	package::Buffers,
	pins::Pins,
	recipe::{Fit, Op, Recipe, Resolved, Shape, Solve},
	store::Writer,
	strict::{Fault, join},
	trace::Traces,
	warp::{self, Warped},
};
use glam::DVec3;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// Points that one core takes through one view of one pass in a second, rounded down.
const POINTS_PER_SECOND: f64 = 2_000_000.;

/// What fits rest on, by the name that the lock gives it.
#[derive(Default)]
pub struct Evidence {
	bases: BTreeMap<String, Basis>,
	traces: BTreeMap<String, Traces>,
}

/// What the fitted surfaces of a recipe cost beside the others.
pub struct Effort {
	pub meshes: Vec<Value>,
	pub points: usize,
	pub seconds: f64,
}

/// What the solving steps of one evaluation found.
#[derive(Default)]
pub struct Solves {
	fits: BTreeMap<String, Solved>,
	/// A warp that came from the store has no points until somebody asks for them.
	warps: BTreeMap<String, (Warped, Option<Vec<DVec3>>)>,
}

/// The steps that solve something, in order, each with where it is and its id.
pub fn steps(recipe: &Recipe) -> impl Iterator<Item = (usize, &str)> {
	let steps = recipe.steps.iter().enumerate();
	steps
		.filter(|(_, step)| matches!(step.op, Op::Fit(_) | Op::Warp(_)))
		.map(|(index, step)| (index, step.id.as_str()))
}

/// The name of the packed surface of a fit or a warp. The pin of either holds what its
/// surface packs to, so that of the kernel is in it too.
pub fn surface_key(solve: &str) -> String {
	key(&json!(["surface", solve]))
}

fn found<'a>(
	inputs: &'a BTreeMap<String, Outside>,
	name: &str,
	kind: Kind,
	field: &str,
) -> Result<&'a Outside> {
	if let Some(file) = inputs.get(name).filter(|file| file.kind == kind) {
		return Ok(file);
	}

	let known: Vec<_> = inputs
		.iter()
		.filter(|(_, file)| file.kind == kind)
		.map(|(name, _)| name)
		.collect();
	let kind = if kind == Kind::Basis {
		"basis"
	} else {
		"traces"
	};
	Err(Failure::new(
		Code::UnknownReference,
		format!("`{field}` names input `{name}`, which the lock does not list as {kind}"),
		format!("name a locked input of kind `{kind}`, or add this one to the lock file"),
	)
	.field(field)
	.allowed(json!(known)))
}

// Reads an input into `known` unless an earlier step did.
fn learn<T>(
	known: &mut BTreeMap<String, T>,
	(name, file): (&str, &Outside),
	read: impl Fn(&[u8]) -> std::result::Result<T, Fault>,
) -> Result<()> {
	if known.contains_key(name) {
		return Ok(());
	}

	let value = read(&file.read()?).map_err(|Fault { path, message }| {
		Failure::new(
			Code::InvalidInput,
			format!("input `{name}` does not read: {message}"),
			"correct the file at that place and lock it again; `describe fit` has its format",
		)
		.field(join(&format!("inputs.{name}"), &path))
	})?;
	known.insert(name.to_owned(), value);
	Ok(())
}

// A fault of the step at `index`, whose field was named without the step.
fn of_step(failure: Failure, index: usize, id: &str) -> Failure {
	failure.step(id).within(&format!("steps[{index}]"))
}

impl Evidence {
	/// Reads what the fits name, and holds each to the other and every warp to its basis.
	pub fn read(recipe: &Recipe, inputs: &BTreeMap<String, Outside>) -> Result<Self> {
		let mut evidence = Self::default();

		for (index, step) in recipe.steps.iter().enumerate() {
			if let Op::Fit(fit) = &step.op {
				let of = |failure| of_step(failure, index, &step.id);
				let basis = found(inputs, &fit.mesh, Kind::Basis, "mesh").map_err(of)?;
				let traces = found(inputs, &fit.views, Kind::Traces, "views").map_err(of)?;
				learn(&mut evidence.bases, (&fit.mesh, basis), Basis::read)?;
				learn(&mut evidence.traces, (&fit.views, traces), Traces::read)?;
				evidence
					.agree(fit, index)
					.map_err(|failure| failure.step(&step.id))?;
			}

			if let Some(Shape::Solved(solve)) = recipe.shape(index)?
				&& let Some(warp) = solve.warp
			{
				warp::check(&evidence.bases[&solve.fit.mesh], warp)
					.map_err(|failure| of_step(failure, index, &step.id))?;
			}
		}

		Ok(evidence)
	}

	fn of(&self, fit: &Fit) -> (&Basis, &Traces) {
		(&self.bases[&fit.mesh], &self.traces[&fit.views])
	}

	fn agree(&self, fit: &Fit, step: usize) -> Result<()> {
		let (basis, traces) = self.of(fit);
		let marks = basis.marks.len();
		let uneven = traces
			.paths()
			.find(|(_, view)| view.marks_px.len() != marks);

		if let Some((path, view)) = uneven {
			return Err(Failure::new(
				Code::InvalidInput,
				format!(
					"view `{}` lists {} marks, and the basis has {marks}",
					view.name,
					view.marks_px.len()
				),
				"give one entry for each mark of the basis, null where it is hidden",
			)
			.field(format!("inputs.{}.{path}.marksPx", fit.views))
			.measured(view.marks_px.len())
			.allowed(marks));
		}

		let (views, weights) = (traces.views.len(), fit.weights.as_ref().map(Vec::len));

		match weights {
			Some(count) if count != views => Err(Failure::new(
				Code::InvalidRecipe,
				format!("`weights` has {count} entries for {views} views"),
				"give one weight for each view of the traces, in their order, or leave it out",
			)
			.field(format!("steps[{step}].weights"))
			.measured(count)
			.allowed(views)),
			_ => Ok(()),
		}
	}

	/// The name of what a fit or a warp finds: everything that decides it.
	pub fn key(inputs: &BTreeMap<String, Outside>, pins: Pins, solve: &Solve) -> String {
		let input = |name: &String| &inputs[name].input;
		let fit = key(&json!([
			"fit",
			pins.fit,
			solve.fit,
			input(&solve.fit.mesh),
			input(&solve.fit.views)
		]));

		match solve.warp {
			Some(warp) => key(&json!(["warp", pins.warp, warp, fit])),
			None => fit,
		}
	}

	/// What the fitted surfaces among `parts` hold and take.
	pub fn effort(&self, parts: &[Resolved]) -> Effort {
		let mut effort = Effort {
			meshes: Vec::new(),
			points: 0,
			seconds: 0.,
		};

		for part in parts {
			let Shape::Solved(solve) = part.shape else {
				continue;
			};
			let (basis, traces) = self.of(solve.fit);
			let work = basis.points.len() * traces.views.len() * solve.fit.iterations;
			effort.meshes.push(json!({
				"step": part.node.mesh, "level": 0, "triangles": basis.faces.len(),
				"points": basis.points.len(), "modes": basis.modes.len(),
				"views": traces.views.len(), "heldOut": traces.held_out.len()
			}));
			effort.points += basis.points.len();
			effort.seconds += work as f64 / POINTS_PER_SECOND;
		}

		effort
	}
}

// What the store holds under that name, as it was written. Damage is the store's to report.
fn kept<T: DeserializeOwned>(writer: &Writer, key: &str) -> Result<Option<T>> {
	let Some(bytes) = writer.cached(SOLVE, key)? else {
		return Ok(None);
	};
	serde_json::from_slice(&bytes)
		.map(Some)
		.map_err(|_| writer.damaged(SOLVE, key))
}

fn keep<T: Serialize>(writer: &Writer, key: &str, value: &T) -> Result<()> {
	let bytes = serde_json::to_vec(value).expect("what a step finds serialises to JSON");
	writer.cache(SOLVE, key, &bytes)
}

fn broken(step: &str, why: &str) -> Failure {
	Failure::new(
		Code::InvalidGeometry,
		format!("step `{step}` gives no valid surface: {why}"),
		"lower `maxSigma` of the fit, or `maxMm` of the warp, or raise its `spreadMm`, so that \
		 neighbouring points do not pass each other",
	)
	.step(step)
}

impl Solves {
	/// Solves one step, or takes it from the store. Says whether the store had it.
	pub fn take(
		&mut self,
		evidence: &Evidence,
		(id, key): (&str, &str),
		solve: &Solve,
		writer: &Writer,
	) -> Result<bool> {
		let (basis, traces) = evidence.of(solve.fit);
		let of = |failure: Failure| failure.step(id);

		if solve.warp.is_none() {
			let kept = kept(writer, key)?;
			let cached = kept.is_some();
			let solved = match kept {
				Some(solved) => solved,
				None => fit::solve(basis, traces, solve.fit).map_err(of)?,
			};

			if !cached {
				keep(writer, key, &solved)?;
			}

			self.fits.insert(id.to_owned(), solved);
			return Ok(cached);
		}

		if let Some(warped) = kept(writer, key)? {
			self.warps.insert(id.to_owned(), (warped, None));
			return Ok(true);
		}

		let (points, warped) = self.warp(evidence, solve).map_err(of)?;
		keep(writer, key, &warped)?;
		self.warps.insert(id.to_owned(), (warped, Some(points)));
		Ok(false)
	}

	fn warp(&self, evidence: &Evidence, solve: &Solve) -> Result<(Vec<DVec3>, Warped)> {
		let (basis, traces) = evidence.of(solve.fit);
		let warp = solve.warp.expect("the caller found a warp");
		warp::apply(basis, traces, solve.fit, warp, &self.fits[solve.id])
	}

	/// The surface of the step `id`, ready to export.
	pub fn surface(&self, evidence: &Evidence, id: &str, solve: &Solve) -> Result<Buffers> {
		let (basis, _) = evidence.of(solve.fit);
		let shaped;
		let points = match self.warps.get(id) {
			Some((_, Some(points))) => points,
			Some((_, None)) => {
				shaped = self.warp(evidence, solve)?.0;
				&shaped
			}
			None => {
				shaped = basis.shape(&self.fits[id].amounts);
				&shaped
			}
		};
		basis.pack(points).map_err(|why| broken(id, &why))
	}

	/// What a record says of every step.
	pub fn told(self) -> BTreeMap<String, Value> {
		let fits = self.fits.into_iter().map(|(id, solved)| {
			let told = json!({"op": "fit", "amounts": solved.amounts, "report": solved.report});
			(id, told)
		});
		let warps = self.warps.into_iter().map(|(id, (warped, _))| {
			let mut told = json!(warped);
			told["op"] = json!("warp");
			(id, told)
		});
		fits.chain(warps).collect()
	}
}

/// The numbers that decide whether to go on, out of all that a record holds.
pub fn brief(solves: &BTreeMap<String, Value>) -> Value {
	let views = |list: &Value| -> Vec<Value> {
		let list = list.as_array().into_iter().flatten();
		list.map(|seen| {
			json!({
				"view": seen["view"],
				"markErrorPercent": seen["markErrorPercent"]["mean"],
				"outlineErrorPercent": seen["outlineErrorPercent"]["mean"],
				"iou": seen["iou"],
			})
		})
		.collect()
	};
	let told = solves.iter().map(|(id, solve)| {
		let report = &solve["report"];
		let mut told = json!({
			"step": id, "op": solve["op"], "views": views(&report["views"]),
			"heldOut": views(&report["heldOut"])
		});

		for field in ["maxMoveMm", "pinDriftM"] {
			if let Some(value) = solve.get(field) {
				told[field] = value.clone();
			}
		}

		told
	});
	told.collect()
}

#[cfg(test)]
mod tests;
