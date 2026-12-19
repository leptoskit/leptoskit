//! Local discovery, typed inputs and the process output contract.

use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::api;

pub struct Failure {
	exit: i32,
	code: &'static str,
	message: String,
}

impl Failure {
	pub fn input(message: impl Into<String>) -> Self {
		Self {
			exit: 2,
			code: "invalid_input",
			message: message.into(),
		}
	}

	pub fn auth(message: String) -> Self {
		Self {
			exit: 3,
			code: "authentication_required",
			message,
		}
	}

	pub fn remote() -> Self {
		Self {
			exit: 5,
			code: "rpc_failed",
			message: "RPC failed or returned an invalid response".into(),
		}
	}

	pub fn report(self, machine: bool) -> ! {
		if machine {
			let message = if self.exit == 3 {
				"Check your credentials and the scopes listed by describe."
			} else {
				&self.message
			};

			eprintln!(
				"{}",
				json!({"ok": false, "error": {"code": self.code, "message": message}})
			);
		} else {
			eprintln!("error: {}", self.message);
		}

		std::process::exit(self.exit)
	}
}

impl From<api::Error> for Failure {
	fn from(error: api::Error) -> Self {
		// Never forward a response body, a URL, or the transport's debug text.
		match error {
			api::Error::Refused { status: 401, .. } => Self::auth(
				"HTTP 401: credential rejected, sign in again or replace the automation token"
					.into(),
			),
			api::Error::Refused { status: 403, .. } => Self {
				exit: 4,
				code: "forbidden",
				message: "HTTP 403: check permissions and any server-required approval".into(),
			},
			api::Error::Transport(_)
			| api::Error::Fn {
				kind: api::FnErrorKind::Network,
				..
			} => Self {
				exit: 6,
				code: "network_error",
				message: "Unable to reach the RPC server or read its response".into(),
			},
			_ => Self::remote(),
		}
	}
}

pub fn finish(result: Result<String, Failure>, machine: bool) {
	match result {
		Ok(output) if output.is_empty() => {}

		Ok(output) if machine => {
			let result = serde_json::from_str::<Value>(&output).unwrap_or(Value::String(output));
			println!("{}", json!({"ok": true, "result": result}));
		}

		Ok(output) => println!("{output}"),
		Err(error) => error.report(machine),
	}
}

pub fn discovery(document: &str, path: Option<&[String]>) -> Result<String, Failure> {
	let mut data: Value = serde_json::from_str(document).map_err(|_| Failure::remote())?;

	if let Some(path) = path {
		let operations = data["operations"].as_array().ok_or_else(Failure::remote)?;
		let requested = json!(path);
		let selected = operations
			.iter()
			.find(|op| op["path"] == requested)
			.or_else(|| {
				operations
					.iter()
					.find(|op| path.len() == 1 && op["id"] == path[0])
			})
			.ok_or_else(|| Failure::input("Unknown operation. Run discover to list commands."))?;
		let selected = selected.clone();
		data.as_object_mut().unwrap().remove("operations");
		data["operation"] = selected;
	}

	Ok(data.to_string())
}

#[derive(Debug, Clone)]
pub struct Json<T>(pub T);

impl<T: DeserializeOwned> std::str::FromStr for Json<T> {
	type Err = &'static str;

	fn from_str(text: &str) -> Result<Self, Self::Err> {
		// Preserve the original JSON spelling for scripts. Plain strings and
		// unit enum names also work, without a second layer of shell quoting.
		serde_json::from_str(text)
			.or_else(|_| serde_json::from_value(Value::String(text.to_owned())))
			.map(Self)
			.map_err(|_| "not valid JSON for this argument or not the expected type")
	}
}

pub struct Input(serde_json::Map<String, Value>);

impl Input {
	pub fn read(source: Option<String>) -> Result<Self, Failure> {
		let Some(source) = source else {
			return Ok(Self(Default::default()));
		};
		let invalid =
			|| Failure::input("Expected --input-json @file or - containing one JSON object");
		let object = if source == "-" {
			serde_json::from_reader(std::io::stdin().lock())
		} else if let Some(path) = source.strip_prefix('@') {
			let file =
				std::fs::File::open(path).map_err(|_| Failure::input("Cannot open input file"))?;

			serde_json::from_reader(std::io::BufReader::new(file))
		} else {
			return Err(invalid());
		};

		object.map(Self).map_err(|_| invalid())
	}

	pub fn optional<T: DeserializeOwned>(
		&mut self,
		key: &str,
		flag: Option<Json<T>>,
	) -> Result<Option<T>, Failure> {
		if let Some(value) = flag {
			return Ok(Some(value.0));
		}

		self.0
			.remove(key)
			.map(|value| {
				serde_json::from_value(value)
					.map_err(|_| Failure::input(format!("Invalid input type for {key}")))
			})
			.transpose()
	}

	pub fn required<T: DeserializeOwned>(
		&mut self,
		key: &str,
		flag: Option<Json<T>>,
	) -> Result<T, Failure> {
		self.optional(key, flag)?
			.ok_or_else(|| Failure::input(format!("Missing required argument {key}")))
	}

	pub fn finish(self) -> Result<(), Failure> {
		if self.0.is_empty() {
			Ok(())
		} else {
			Err(Failure::input(
				"Unknown input key. Use the wire names from describe.",
			))
		}
	}
}
