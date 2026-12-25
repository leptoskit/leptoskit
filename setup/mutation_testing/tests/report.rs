//! Reports written from results in the shape that cargo-mutants 27 leaves
//! them.

use std::fs;
use std::path::Path;

use mutation_testing::report::Report;
use mutation_testing::report::Source;
use serde_json::Value;
use serde_json::json;
use tempfile::TempDir;

fn mutant(summary: &str, line: usize, change: &str) -> Value {
	let file = "crates/a/src/lib.rs";

	json!({
		"scenario": { "Mutant": {
			"name": format!("{file}:{line}:3: {change}"),
			"package": "a",
			"file": file,
			"function": null,
			"span": { "start": { "line": line, "column": 3 }, "end": { "line": line, "column": 4 } },
			"replacement": "",
			"genre": "BinaryOperator",
		}},
		"summary": summary,
		"log_path": "log/a.log",
		"diff_path": null,
		"phase_results": [],
	})
}

fn baseline(summary: &str) -> Value {
	json!({
		"scenario": "Baseline",
		"summary": summary,
		"log_path": "log/baseline.log",
		"diff_path": null,
		"phase_results": [],
	})
}

/// One run's directory, with a plan and the results of the package `a`.
fn run(plan: &Value, outcomes: &[Value]) -> TempDir {
	let directory = TempDir::new().unwrap();
	write(
		directory.path(),
		"plan.json",
		&json!({ "packages": [plan] }),
	);

	if !outcomes.is_empty() {
		write(
			&directory.path().join("a/mutants.out"),
			"outcomes.json",
			&json!({ "outcomes": outcomes, "total_mutants": outcomes.len() }),
		);
	}

	directory
}

fn write(directory: &Path, name: &str, json: &Value) {
	fs::create_dir_all(directory).unwrap();
	fs::write(directory.join(name), json.to_string()).unwrap();
}

fn report(runs: &[TempDir]) -> Report {
	let mut report = Report::default();

	for run in runs {
		report.add(run.path()).unwrap();
	}

	report
}

#[test]
fn unnoticed_changes_come_with_links() {
	let runs = [run(
		&json!({ "name": "a", "planned": 5, "candidates": 5, "left_out": 7 }),
		&[
			baseline("Success"),
			mutant("CaughtMutant", 1, "replace + with -"),
			mutant("MissedMutant", 2, "replace f -> bool with true"),
			mutant("Timeout", 3, "replace < with >"),
			mutant("Unviable", 4, "replace g -> T with Default::default()"),
			mutant("CaughtMutant", 5, "replace && with ||"),
		],
	)];
	let report = report(&runs);

	assert!(!report.is_clean());
	assert_eq!(
		report.markdown(Some(&Source("https://github.com/o/r/blob/abc".into()))),
		"## Mutation testing\n\n\
		 **1 change to the code went unnoticed by the tests.**\n\n\
		 | Package | Noticed | Unnoticed | Hung | Didn't compile | Tested | Score |\n\
		 | --- | ---: | ---: | ---: | ---: | ---: | ---: |\n\
		 | `a` | 2 | 1 | 1 | 1 | 5 of 5 | 75% |\n\n\
		 - `a` has 7 more in tests or in code that this machine doesn't build, so they weren't tried.\n\n\
		 <details><summary>Unnoticed in <code>a</code></summary>\n\n\
		 - [`crates/a/src/lib.rs:2`](https://github.com/o/r/blob/abc/crates/a/src/lib.rs#L2) `replace f -> bool with true`\n\n\
		 </details>\n\n"
	);
}

#[test]
fn shards_add_up() {
	let plan = json!({ "name": "a", "planned": 1, "candidates": 2, "left_out": 0 });
	let runs = [
		run(
			&plan,
			&[baseline("Success"), mutant("CaughtMutant", 1, "one")],
		),
		run(
			&plan,
			&[baseline("Success"), mutant("CaughtMutant", 2, "two")],
		),
	];
	let report = report(&runs);

	assert!(report.is_clean());
	let markdown = report.markdown(None);
	assert!(markdown.contains("The tests noticed every change that was tried."));
	assert!(markdown.contains("| `a` | 2 | 0 | 0 | 0 | 2 of 2 | 100% |"));
}

#[test]
fn a_run_that_stopped_early_says_so() {
	let runs = [run(
		&json!({ "name": "a", "planned": 3, "candidates": 3, "left_out": 0 }),
		&[baseline("Success"), mutant("CaughtMutant", 1, "one")],
	)];
	let report = report(&runs);

	assert!(!report.is_clean());
	assert!(
		report
			.markdown(None)
			.contains("- `a` stopped after 1 of the 3 mutants it was going to test.")
	);
}

#[test]
fn failing_tests_are_not_a_result() {
	let runs = [run(
		&json!({ "name": "a", "planned": 3, "candidates": 3, "left_out": 0 }),
		&[baseline("Failure")],
	)];
	let report = report(&runs);

	assert!(!report.is_clean());
	let markdown = report.markdown(None);
	assert!(markdown.contains("Nothing was tested."));
	assert!(markdown.contains("its tests fail before anything is changed"));
	assert!(markdown.contains("| `a` | 0 | 0 | 0 | 0 | 0 of 3 | – |"));
}

#[test]
fn nothing_to_test_is_one_sentence() {
	let runs = [run(
		&json!({ "name": "a", "planned": 0, "candidates": 0, "left_out": 4 }),
		&[],
	)];
	let report = report(&runs);

	assert!(report.is_clean());
	assert_eq!(
		report.markdown(None),
		"## Mutation testing\n\nNo code to test: nothing changed that this machine builds.\n"
	);
}

#[test]
fn a_package_left_out_by_choice_says_why() {
	let runs = [run(
		&json!({ "name": "a", "planned": 9, "candidates": 9, "left_out": 0, "skipped": "it is slow" }),
		&[],
	)];
	let report = report(&runs);

	assert!(report.is_clean());
	let markdown = report.markdown(None);
	assert!(markdown.contains("- `a` wasn't tested, because it is slow."));
	assert!(!markdown.contains("| `a` |"));
}

#[test]
fn a_run_without_a_plan_is_an_error() {
	let directory = TempDir::new().unwrap();

	assert!(Report::default().add(directory.path()).is_err());
}

#[test]
fn a_long_list_is_cut_short() {
	let named = |count: usize| {
		let mut outcomes = vec![baseline("Success")];
		outcomes.extend((1..=count).map(|line| mutant("MissedMutant", line, "one")));
		let plan = json!({ "name": "a", "planned": count, "candidates": count, "left_out": 0 });

		report(&[run(&plan, &outcomes)]).markdown(None)
	};

	assert!(!named(50).contains("more"));
	let long = named(53);
	assert!(long.contains("- and 3 more, in the run's results"));
	assert_eq!(long.matches("`one`").count(), 50);
}
