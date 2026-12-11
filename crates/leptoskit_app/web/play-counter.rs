use leptoskit::prelude::*;

pub fn app() -> impl Fn() -> Element {
	let count = RwSignal::new(0);
	move || {
		View()
			.class("p-8 gap-4 flex-col")
			.child(Text("A small idea starts here"))
			.child(Button("One more idea").on_press(move || {
				count.update(|n| *n += 1);
			}))
			.child(Text(match count.get() {
				1 => String::from("1 idea shipped"),
				n => format!("{n} ideas shipped"),
			}))
	}
}
