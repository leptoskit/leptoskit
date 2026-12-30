use leptoskit_analytics::crash::Field;

struct Message(String);

impl Field for Message {
	fn write(&self, json: &mut String) {
		json.push_str(&self.0);
	}
}

fn report(field: impl Field) {
	field.write(&mut String::new());
}

fn main() {
	report(String::from("Paid Jane 20"));
}
