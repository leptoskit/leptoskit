//! A native app's screen reader hears which screen someone came to: the new
//! screen's heading asks for focus once.

use leptoskit_native::Element;
use leptoskit_native::HeadlessBackend;
use leptoskit_native::Mutation;
use leptoskit_native::NativeEvent;
use leptoskit_native::NativeSurface;
use leptoskit_native::components::Heading;
use leptoskit_native::components::Text;
use leptoskit_native::components::View;
use leptoskit_reactive::Owner;
use leptoskit_router::__private::decode;
use leptoskit_router::Href;
use leptoskit_router::NoMatch;
use leptoskit_router::Pattern;
use leptoskit_router::Render;
use leptoskit_router::Routable;
use leptoskit_router::Route;
use leptoskit_router::RouteUrl;
use leptoskit_router::Router;
use leptoskit_router::Segment;
use leptoskit_router::navigators::Tab;
use leptoskit_router::navigators::Tabs;

#[derive(Route, Clone, Debug, PartialEq)]
struct Room {
	room: u64,
	view: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
enum Screen {
	Rooms,
	Room(Room),
	Bill,
}

const ROOMS: Pattern = Pattern::new(&[]);
const ROOM: Pattern = Pattern::new(&[Segment::Static("rooms"), Segment::Param("room")]);
const BILL: Pattern = Pattern::new(&[Segment::Static("bill")]);

impl Routable for Screen {
	fn from_url(url: &RouteUrl) -> Result<Self, NoMatch> {
		ROOM.capture(url.segments())
			.ok_or(NoMatch)
			.and_then(|captures| decode(&captures, url).map(Self::Room).map_err(|_| NoMatch))
	}

	fn href(&self) -> Href {
		match self {
			Self::Rooms => ROOMS.static_href(),
			Self::Room(room) => ROOM.href(room),
			Self::Bill => BILL.static_href(),
		}
	}
}

impl Render for Screen {
	fn render(&self, navigation: &Router<Self>) -> Element {
		let page = View().child(Heading(2, "Hotel")).child(match self {
			Self::Rooms => View()
				.child(Heading(1, "Rooms"))
				.children([12, 14].map(|number| {
					navigation
						.link(room(number), format!("Open room {number}"))
						.child(Text("Open"))
				})),
			Self::Room(room) => Heading(1, format!("Room {}", room.room)),
			// Its data is still on the way.
			Self::Bill => View(),
		});

		Tabs::new([
			Tab::root(Self::Rooms).title("Rooms"),
			Tab::root(Self::Bill).title("Bill"),
		])
		.shell(page, navigation, self)
	}
}

fn room(room: u64) -> Screen {
	Screen::Room(Room { room, view: None })
}

/// An app on a phone or a computer, and what its screen reader is sent to.
struct App {
	owner: Owner,
	router: Router<Screen>,
	surface: NativeSurface<HeadlessBackend>,
}

impl App {
	fn new() -> Self {
		let mut app = Self {
			owner: Owner::new(),
			router: Router::new(Screen::Rooms),
			surface: NativeSurface::new(HeadlessBackend::new()),
		};
		assert_eq!(app.shows(), None, "nobody has gone anywhere yet");

		app
	}

	/// Shows the current route, and returns the words focus goes to.
	fn shows(&mut self) -> Option<String> {
		let root = self.owner.with(|| self.router.render());
		self.surface.set_root(&root);
		let log = self.surface.backend_mut().take_log();
		let mut asked = log.iter().filter_map(|mutation| match mutation {
			Mutation::Create { props, .. } | Mutation::UpdateProps { props, .. } => {
				let words = props
					.text
					.as_deref()
					.or(props.accessibility_label.as_deref());
				props.focus_request.and(words)
			}
			_ => None,
		});
		let words = asked.next().map(ToOwned::to_owned);
		assert_eq!(asked.next(), None, "focus goes to one place");

		words
	}

	fn press(&mut self, test_id: &str) {
		let mut left = vec![self.surface.root().unwrap()];
		let widget = loop {
			let widget = left.pop().expect("something with this test id");

			if self.surface.props(widget).test_id() == Some(test_id) {
				break widget;
			}
			left.extend(self.surface.children(widget));
		};
		self.surface.dispatch_event(widget, &NativeEvent::Press);
	}
}

#[test]
fn going_to_a_screen_and_back_leads_to_its_heading() {
	let mut app = App::new();

	app.router.navigate(room(12));
	assert_eq!(app.shows().as_deref(), Some("Room 12"));
	assert_eq!(app.shows(), None, "once is enough");

	app.router.navigate(room(14));
	assert_eq!(app.shows().as_deref(), Some("Room 14"));

	assert!(app.router.back());
	assert_eq!(app.shows().as_deref(), Some("Room 12"));

	app.router.replace(Screen::Rooms);
	assert_eq!(app.shows().as_deref(), Some("Rooms"));
}

#[test]
fn going_back_leads_to_the_link_that_was_followed() {
	let mut app = App::new();
	app.router.navigate(room(14));
	app.shows();

	assert!(app.router.back());
	assert_eq!(app.shows().as_deref(), Some("Open room 14"));
	assert_eq!(
		app.shows(),
		None,
		"once is enough, and the heading stays out of it"
	);

	app.router.navigate(room(16));
	app.shows();
	assert!(app.router.back());
	assert_eq!(app.shows().as_deref(), Some("Rooms"), "no link leads there");
	assert_eq!(app.shows(), None);
}

#[test]
fn a_tab_is_not_the_link_that_was_followed() {
	let mut app = App::new();
	app.router.navigate(Screen::Bill);
	app.shows();

	assert!(app.router.back());
	assert_eq!(app.shows().as_deref(), Some("Rooms"));
}

#[test]
fn a_filter_stays_on_its_screen() {
	let mut app = App::new();
	app.router.navigate(room(12));
	app.shows();

	app.router.navigate(Screen::Room(Room {
		room: 12,
		view: Some("sea".to_owned()),
	}));
	assert_eq!(app.shows(), None);

	assert!(app.router.back());
	assert_eq!(app.shows(), None, "nor does going back move anyone");
}

#[test]
fn a_tab_keeps_the_screen_reader() {
	let mut app = App::new();

	// The bill has no heading to go to yet.
	app.router.navigate(Screen::Bill);
	assert_eq!(app.shows(), None);

	app.press("tab-rooms");
	assert_eq!(app.router.current(), Screen::Rooms);
	assert_eq!(app.shows(), None);
}
