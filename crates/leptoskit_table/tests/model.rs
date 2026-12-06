//! The row pipeline and its reducers: sort cycles, filtering, pagination.

use std::num::NonZeroUsize;

use leptoskit_table::Column;
use leptoskit_table::SortDirection;
use leptoskit_table::SortSpec;
use leptoskit_table::TableState;
use leptoskit_table::for_filter;
use leptoskit_table::for_header_press;
use leptoskit_table::for_page;
use leptoskit_table::page_count;
use leptoskit_table::rows;

struct Planet {
	name: &'static str,
	moons: u8,
}

fn columns() -> Vec<Column<Planet>> {
	vec![
		Column::new("name", "Name", |planet: &Planet| planet.name.to_owned()).sortable(),
		Column::new("moons", "Moons", |planet: &Planet| planet.moons.to_string())
			.sort_by(|a, b| a.moons.cmp(&b.moons)),
	]
}

fn data() -> Vec<Planet> {
	vec![
		Planet {
			name: "Jupiter",
			moons: 95,
		},
		Planet {
			name: "Mars",
			moons: 2,
		},
		Planet {
			name: "Saturn",
			moons: 146,
		},
		Planet {
			name: "Venus",
			moons: 0,
		},
	]
}

fn names(state: &TableState) -> Vec<&'static str> {
	rows(&data(), &columns(), state)
		.rows
		.iter()
		.map(|planet| planet.name)
		.collect()
}

#[test]
fn a_header_press_cycles_none_ascending_descending_none() {
	let mut state = TableState::new();

	state = for_header_press(&state, "moons");
	assert_eq!(
		state.sorting,
		Some(SortSpec {
			column: "moons".to_owned(),
			direction: SortDirection::Ascending,
		})
	);

	state = for_header_press(&state, "moons");
	assert_eq!(
		state.sorting,
		Some(SortSpec {
			column: "moons".to_owned(),
			direction: SortDirection::Descending,
		})
	);

	state = for_header_press(&state, "moons");
	assert_eq!(state.sorting, None);
}

#[test]
fn sorting_orders_rows_by_the_active_column() {
	let ascending = TableState {
		sorting: Some(SortSpec {
			column: "moons".to_owned(),
			direction: SortDirection::Ascending,
		}),
		..TableState::new()
	};
	assert_eq!(names(&ascending), ["Venus", "Mars", "Jupiter", "Saturn"]);

	let descending = TableState {
		sorting: Some(SortSpec {
			column: "moons".to_owned(),
			direction: SortDirection::Descending,
		}),
		..TableState::new()
	};
	assert_eq!(names(&descending), ["Saturn", "Jupiter", "Mars", "Venus"]);

	// The text sort reads the cell, not the row.
	let by_name = TableState {
		sorting: Some(SortSpec {
			column: "name".to_owned(),
			direction: SortDirection::Ascending,
		}),
		..TableState::new()
	};
	assert_eq!(names(&by_name), ["Jupiter", "Mars", "Saturn", "Venus"]);

	// A sort on an id no column carries leaves the source order.
	let ghost = TableState {
		sorting: Some(SortSpec {
			column: "distance".to_owned(),
			direction: SortDirection::Ascending,
		}),
		..TableState::new()
	};
	assert_eq!(names(&ghost), ["Jupiter", "Mars", "Saturn", "Venus"]);
}

#[test]
fn the_global_filter_matches_any_cells_text_case_insensitively() {
	let state = for_filter(&TableState::new(), "mars");
	assert_eq!(names(&state), ["Mars"]);

	let state = for_filter(&TableState::new(), "s");
	assert_eq!(names(&state), ["Mars", "Saturn", "Venus"]);

	let state = for_filter(&TableState::new(), "146");
	assert_eq!(names(&state), ["Saturn"]);

	// A filter that keeps nothing still resolves to a page of nothing.
	let state = for_filter(&TableState::new(), "pluto");
	let (data, columns) = (data(), columns());
	let page = rows(&data, &columns, &state);
	assert_eq!(page.total, 0);
	assert!(page.rows.is_empty());
	assert_eq!(page.pages, 1);
}

#[test]
fn a_column_can_define_its_own_filter() {
	let columns = vec![
		Column::new("name", "Name", |planet: &Planet| planet.name.to_owned()),
		Column::new("many", "Many moons", |planet: &Planet| {
			(planet.moons > 50).to_string()
		})
		.filter_by(|planet, query| query.eq_ignore_ascii_case("many") == (planet.moons > 50)),
	];
	let state = for_filter(&TableState::new(), "many");
	let data = data();
	let page = rows(&data, &columns, &state);
	assert_eq!(
		page.rows
			.iter()
			.map(|planet| planet.name)
			.collect::<Vec<_>>(),
		["Jupiter", "Saturn"]
	);
}

#[test]
fn pagination_slices_the_filtered_rows_and_clamps() {
	let state = TableState::new().with_page_size(2);
	let (data, columns_) = (data(), columns());
	let page = rows(&data, &columns_, &state);
	assert_eq!(page.pages, 2);
	assert_eq!(page.total, 4);
	assert_eq!(
		page.rows
			.iter()
			.map(|planet| planet.name)
			.collect::<Vec<_>>(),
		["Jupiter", "Mars"]
	);
	assert_eq!(page.page, 0);
	assert_eq!(page.page_number(), 1);

	let next = for_page(&state, page.total, 1);
	let page = rows(&data, &columns_, &next);
	assert_eq!(
		page.rows
			.iter()
			.map(|planet| planet.name)
			.collect::<Vec<_>>(),
		["Saturn", "Venus"]
	);

	// Page turns clamp to the last real page, and filtering restarts at one.
	let jumped = for_page(&state, page.total, 99);
	assert_eq!(jumped.page, 1);
	let filtered = for_filter(&state, "mars");
	assert_eq!(filtered.page, 0);

	// A page size of zero is no pagination, the same as `None`.
	assert_eq!(TableState::new().with_page_size(0).page_size, None);
	assert_eq!(page_count(4, None), 1);
	assert_eq!(page_count(0, NonZeroUsize::new(2)), 1);
	assert_eq!(page_count(5, NonZeroUsize::new(2)), 3);
}

#[test]
fn sorting_is_stable_for_equal_keys_in_both_directions() {
	struct Moon {
		name: &'static str,
		planet: &'static str,
	}
	let moons = [
		Moon {
			name: "Io",
			planet: "Jupiter",
		},
		Moon {
			name: "Phobos",
			planet: "Mars",
		},
		Moon {
			name: "Europa",
			planet: "Jupiter",
		},
		Moon {
			name: "Deimos",
			planet: "Mars",
		},
		Moon {
			name: "Ganymede",
			planet: "Jupiter",
		},
	];
	let by_text =
		[Column::new("planet", "Planet", |moon: &Moon| moon.planet.to_owned()).sortable()];
	let by_rows = [
		Column::new("planet", "Planet", |moon: &Moon| moon.planet.to_owned())
			.sort_by(|a, b| a.planet.cmp(b.planet)),
	];
	let sorted = |columns: &[Column<Moon>], direction| {
		let state = TableState {
			sorting: Some(SortSpec {
				column: "planet".to_owned(),
				direction,
			}),
			..TableState::new()
		};
		rows(&moons, columns, &state)
			.rows
			.iter()
			.map(|moon| moon.name)
			.collect::<Vec<_>>()
	};

	// Moons of one planet keep their source order whichever way the planets
	// run, for a text sort and a row comparison alike.
	for columns in [&by_text[..], &by_rows[..]] {
		assert_eq!(
			sorted(columns, SortDirection::Ascending),
			["Io", "Europa", "Ganymede", "Phobos", "Deimos"]
		);
		assert_eq!(
			sorted(columns, SortDirection::Descending),
			["Phobos", "Deimos", "Io", "Europa", "Ganymede"]
		);
	}
}

#[test]
fn pressing_another_column_starts_it_ascending() {
	let state = for_header_press(&TableState::new(), "moons");
	let state = for_header_press(&state, "name");
	assert_eq!(
		state.sorting,
		Some(SortSpec {
			column: "name".to_owned(),
			direction: SortDirection::Ascending,
		})
	);
}

#[test]
fn a_sort_on_an_unsortable_column_is_inert() {
	let columns = vec![
		Column::new("name", "Name", |planet: &Planet| planet.name.to_owned()),
		Column::new("moons", "Moons", |planet: &Planet| planet.moons.to_string()),
	];
	let state = for_header_press(&TableState::new(), "moons");
	let data = data();
	let page = rows(&data, &columns, &state);
	assert_eq!(
		page.rows
			.iter()
			.map(|planet| planet.name)
			.collect::<Vec<_>>(),
		["Jupiter", "Mars", "Saturn", "Venus"]
	);
	assert!(!columns[1].is_sortable());
}

#[test]
fn every_press_and_filter_restarts_at_the_first_page() {
	let deep = TableState {
		page: 3,
		..TableState::new().with_page_size(1)
	};
	assert_eq!(for_header_press(&deep, "name").page, 0);
	assert_eq!(for_filter(&deep, "a").page, 0);
	// A page turn keeps everything else.
	let turned = for_page(&for_filter(&deep, "a"), 3, 2);
	assert_eq!(turned.filter, "a");
	assert_eq!(turned.page, 2);
	assert_eq!(turned.page_size, NonZeroUsize::new(1));
}

#[test]
fn a_page_past_the_end_shows_the_last_page() {
	// The data shrank under the page the state remembers.
	let stale = TableState {
		page: 7,
		..TableState::new().with_page_size(3)
	};
	let (data, columns) = (data(), columns());
	let page = rows(&data, &columns, &stale);
	assert_eq!(page.page, 1);
	assert_eq!(page.page_number(), 2);
	assert_eq!(
		page.rows
			.iter()
			.map(|planet| planet.name)
			.collect::<Vec<_>>(),
		["Venus"]
	);
}

#[test]
fn a_page_turn_without_pagination_or_rows_stays_on_the_first_page() {
	assert_eq!(for_page(&TableState::new(), 40, 3).page, 0);
	assert_eq!(for_page(&TableState::new().with_page_size(5), 0, 3).page, 0);
}

#[test]
fn the_filter_folds_unicode_case_and_matches_whitespace_literally() {
	struct City {
		name: &'static str,
	}
	let cities = [City { name: "Évora" }, City { name: "São Paulo" }];
	let columns = [Column::new("name", "Name", |city: &City| {
		city.name.to_owned()
	})];
	let matching = |query: &str| {
		rows(&cities, &columns, &for_filter(&TableState::new(), query))
			.rows
			.iter()
			.map(|city| city.name)
			.collect::<Vec<_>>()
	};
	assert_eq!(matching("éVORA"), ["Évora"]);
	assert_eq!(matching("SÃO"), ["São Paulo"]);
	// Whitespace is part of the query, not trimmed away.
	assert_eq!(matching(" "), ["São Paulo"]);
}

#[test]
fn multi_column_sorting_breaks_ties_in_priority_order_and_promotes_on_removal() {
	use leptoskit_table::for_multi_header_press;

	struct Entry {
		dept: &'static str,
		score: u32,
		name: &'static str,
	}

	let entries = [
		Entry {
			dept: "Eng",
			score: 90,
			name: "Cara",
		},
		Entry {
			dept: "Art",
			score: 70,
			name: "Ben",
		},
		Entry {
			dept: "Eng",
			score: 95,
			name: "Ada",
		},
		Entry {
			dept: "Art",
			score: 95,
			name: "Zoe",
		},
		Entry {
			dept: "Eng",
			score: 90,
			name: "Dan",
		},
	];
	let columns = [
		Column::new("dept", "Dept", |e: &Entry| e.dept.to_owned()).sortable(),
		Column::new("score", "Score", |e: &Entry| e.score.to_string())
			.sort_by(|a, b| a.score.cmp(&b.score)),
		Column::new("name", "Name", |e: &Entry| e.name.to_owned()).sortable(),
	];

	// Primary: dept ascending; Secondary: score descending.
	let state = for_multi_header_press(&TableState::new(), "dept");
	let state = for_multi_header_press(&state, "score");
	let state = for_multi_header_press(&state, "score");
	assert_eq!(state.sort_priority("dept"), Some(0));
	assert_eq!(state.sort_priority("score"), Some(1));
	assert_eq!(
		state.sort_direction("score"),
		Some(SortDirection::Descending)
	);

	let ordered: Vec<_> = rows(&entries, &columns, &state)
		.rows
		.into_iter()
		.map(|e| e.name)
		.collect();
	assert_eq!(ordered, ["Zoe", "Ben", "Ada", "Cara", "Dan"]);

	// Removing primary (dept: Asc -> Desc -> None) promotes score to primary.
	let state = for_multi_header_press(&state, "dept");
	let state = for_multi_header_press(&state, "dept");
	assert_eq!(state.sort_priority("dept"), None);
	assert_eq!(state.sort_priority("score"), Some(0));
	assert_eq!(
		state.sorting,
		Some(SortSpec {
			column: "score".to_owned(),
			direction: SortDirection::Descending,
		})
	);
}

#[test]
fn fifty_thousand_rows_multi_sort_completes_quickly() {
	use std::time::Instant;

	use leptoskit_table::for_multi_header_press;

	struct Row {
		group: u8,
		value: u32,
	}

	let data: Vec<Row> = (0..50_000_u32)
		.map(|i| Row {
			group: (i % 16) as u8,
			value: (i.wrapping_mul(2_654_435_761)) % 100_000,
		})
		.collect();
	let columns = [
		Column::new("group", "Group", |r: &Row| r.group.to_string())
			.sort_by(|a, b| a.group.cmp(&b.group)),
		Column::new("value", "Value", |r: &Row| r.value.to_string())
			.sort_by(|a, b| a.value.cmp(&b.value)),
	];
	let state = for_multi_header_press(
		&for_multi_header_press(&TableState::new(), "group"),
		"value",
	);

	let start = Instant::now();
	let result = rows(&data, &columns, &state);
	let elapsed = start.elapsed();

	assert_eq!(result.total, 50_000);
	assert!(
		result
			.rows
			.windows(2)
			.all(|w| { (w[0].group, w[0].value) <= (w[1].group, w[1].value) })
	);
	assert!(
		elapsed.as_millis() < 2_000,
		"50k-row multi-column sort took {elapsed:?}"
	);
}
