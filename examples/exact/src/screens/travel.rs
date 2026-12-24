//! Caltrain, Weatherlight, and the map demo.

use leptoskit::prelude::*;

use crate::frame::Card;
use crate::frame::Choices;
use crate::frame::Frame;
use crate::frame::Note;

fn fill(data: &str, rgba: u32) -> VectorPath {
	VectorPath::new(PathData::parse(data).expect("valid illustration path"))
		.fill(Paint::Color(Color(rgba)))
}

fn route(index: usize) -> Element {
	View()
		.aria_hidden(true)
		.class("flex-row items-center")
		.children(
			["SF", "PA", "MV", "SJ"]
				.into_iter()
				.enumerate()
				.map(|(i, code)| {
					let color = if i == index {
						"bg-indigo-700 border-indigo-200"
					} else {
						"bg-white border-indigo-700"
					};

					View()
						.class("flex-1 items-center gap-1")
						.child(
							View()
								.class("w-full h-6 justify-center items-center")
								.child(View().class("absolute h-1 w-full bg-indigo-700"))
								.child(
									View().class(format!("size-5 rounded-full border-4 {color}")),
								),
						)
						.child(Text(code).class("text-xs font-semibold text-slate-600"))
				})
				.collect::<Fragment>(),
		)
}

const STATIONS: [&str; 4] = ["San Francisco", "Palo Alto", "Mountain View", "San Jose"];

/// Nearby stations, a picked stop, and the next two trains.
#[component]
pub fn Caltrain() -> Element {
	let station = remember(|| 1_usize);
	let index = station.get();
	let name = STATIONS[index];
	Frame::builder()
		.title("Caltrain")
		.children(
			Fragment::new()
				.with(
					Note::builder()
						.text("Choose a station to see the next two trains.")
						.build(),
				)
				.with(Choices(&STATIONS, station))
				.with(
					Card()
						.child(
							Text(format!("{name} departures"))
								.class("text-base font-semibold text-slate-900"),
						)
						.child(route(index))
						.child(Text("Northbound · 12 min").class("text-sm text-slate-700"))
						.child(Text("Southbound · 19 min").class("text-sm text-slate-700")),
				),
		)
		.build()
}

const HOURS: [(&str, &str); 4] = [
	("Morning", "Clear, 14°"),
	("Noon", "Bright, 19°"),
	("Evening", "Wind off the bay, 16°"),
	("Night", "Fog, 13°"),
];

fn bay(hour: usize) -> Element {
	let (sky, orb, hills) = match hour {
		0 => (
			0xffe4_baff,
			"M40 46A18 18 0 1 1 76 46A18 18 0 1 1 40 46Z",
			0xf39a_60ff,
		),
		1 => (
			0xbae6_fdff,
			"M110 29A19 19 0 1 1 148 29A19 19 0 1 1 110 29Z",
			0x64b5_bcff,
		),
		2 => (
			0xfda7_8aff,
			"M172 62A21 21 0 1 1 214 62A21 21 0 1 1 172 62Z",
			0xb579_8aff,
		),
		_ => (
			0x3036_61ff,
			"M190 15A17 17 0 1 0 208 40A20 20 0 0 1 190 15Z",
			0x555e_8eff,
		),
	};

	let mut scene = Vector(ViewBox::new(0., 0., 252., 112.).expect("bay bounds"))
		.class("w-[252px] h-28")
		.aria_hidden(true)
		.path(fill("M0 0H252V112H0Z", sky))
		.path(fill(orb, 0xfffb_deff))
		.path(fill("M0 66Q31 46 80 67T162 66T252 58V112H0Z", hills))
		.path(fill(
			"M0 79H252V112H0ZM0 74H252V77H0ZM84 43H88V82H84ZM165 43H169V82H165\
				ZM0 74Q61 71 86 45Q127 98 167 45Q195 70 252 74V76Q195 73 167 48\
				Q127 101 86 48Q61 73 0 76Z",
			0x2737_59ff,
		))
		.path(fill(
			"M17 91H79L33 94ZM112 98H145L132 100ZM159 87H228L180 90Z",
			0x8ba3_caff,
		));

	if hour >= 2 {
		scene = scene.path(fill(
			"M8 35H79L24 38ZM112 52H224L149 55ZM19 61H124L33 64Z",
			0xfff7_eaff,
		));
	}

	scene
}

/// Weather for a chosen hour, without a network call.
#[component]
pub fn Weatherlight() -> Element {
	let hour = remember(|| 0_usize);
	let index = hour.get();
	Frame::builder()
		.title("Weatherlight")
		.children(
			Fragment::new()
				.with(
					Note::builder()
						.text("Pick a time of day for the Oakland forecast.")
						.build(),
				)
				.with(Choices(&HOURS.map(|(name, _)| name), hour))
				.with(
					Card()
						.child(
							View()
								.class("items-center rounded-lg overflow-hidden bg-slate-100")
								.child(bay(index)),
						)
						.child(Text(HOURS[index].0).class("text-base font-semibold text-slate-900"))
						.child(Text(HOURS[index].1).class("text-2xl font-bold text-indigo-900")),
				),
		)
		.build()
}

const PINS: [&str; 3] = ["Ferry Building", "Dolores Park", "Lands End"];

fn peninsula(selected: usize) -> Element {
	let mut chart = Vector(ViewBox::new(0., 0., 288., 180.).expect("map bounds"))
		.class("w-72 h-[180px]")
		.aria_hidden(true)
		.path(fill("M0 0H288V180H0Z", 0xbce2_efff))
		.path(fill(
			"M34 180L23 58L79 24L154 37L190 29L241 66L228 115L250 180Z",
			0xf8ef_dbff,
		))
		.path(fill(
			"M24 59L80 26L113 31L80 66ZM29 88L125 80L127 100L31 110ZM136 119\
				H164V148H136Z",
			0x9ecd_a5ff,
		))
		.path(fill(
			"M53 179L42 69L46 67L57 179ZM83 180L73 58L77 57L87 180ZM112 180\
				L101 38L105 39L116 180ZM135 180V38H139V180ZM169 180V38H173V180Z\
				M203 180V49L207 52V180ZM33 121L228 101V105L33 125ZM35 154L237 133\
				V137L35 158ZM29 82L228 61L230 65L29 86ZM125 116L228 57L232 61\
				L127 121Z",
			0xffff_ffff,
		));

	for (i, (x, y)) in [(231, 70), (151, 137), (43, 58)].into_iter().enumerate() {
		let marker = if i == selected {
			format!("M{x} {y}l-11 -16a13 13 0 1 1 22 0Z")
		} else {
			format!("M{x} {y}m-6 0a6 6 0 1 1 12 0a6 6 0 1 1 -12 0Z")
		};

		chart = chart.path(fill(
			&marker,
			if i == selected {
				0x4338_caff
			} else {
				0x5866_80ff
			},
		));

		if i == selected {
			chart = chart.path(fill(
				&format!("M{x} {y}m-5 -23a5 5 0 1 1 10 0a5 5 0 1 1 -10 0Z"),
				0xffff_ffff,
			));
		}
	}

	chart
}

/// A schematic of the three San Francisco pins.
#[component]
pub fn MapDemo() -> Element {
	let pin = remember(|| 0_usize);
	let index = pin.get();
	Frame::builder()
		.title("Map demo")
		.children(
			Fragment::new()
				.with(
					Note::builder()
						.text("MapKit on Apple, a map on the web. Here, the same pins.")
						.build(),
				)
				.with(
					View()
						.class("items-center rounded-xl overflow-hidden bg-[#bce2ef] pb-3 gap-2")
						.child(peninsula(index))
						.child(Text(PINS[index]).class("text-sm font-semibold text-slate-900")),
				)
				.with(Choices(&PINS, pin)),
		)
		.build()
}
