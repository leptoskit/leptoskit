//! The helper that reads and types on an Android device, for what its own
//! tools can't do: read a screen that never stands still, type any language,
//! and tell the apps' names.
//!
//! It is `android/Screen.java` and the classes beside it, compiled into
//! `android/screen.dex`. Nothing is installed: the file waits in the shell
//! user's own directory and Android's `app_process` starts it, the way it
//! starts `uiautomator`.

use std::process::Command;
use std::time::Duration;

use base64::Engine as _;

use super::Error;
use super::remote;
use super::remote::Remote;
use super::snapshot::stable_hash_hex;
use super::tools;
use super::tools::ToolOutput;

const DEX: &[u8] = include_bytes!("android/screen.dex");

/// Tells what a web page shows, where its browser doesn't.
const READ_PAGE: &str = include_str!("android/page.js");

/// Types into a web page, where its browser doesn't show the input. It is a
/// function of the text and of whether that replaces what the input holds.
const TYPE_IN_PAGE: &str = include_str!("android/type.js");

/// What the shell answers when the helper isn't on the device yet.
const ABSENT: i32 = 97;

/// Where this version of the helper is on a device.
fn place() -> String {
	let version = stable_hash_hex(&base64::engine::general_purpose::STANDARD.encode(DEX));
	format!("/data/local/tmp/leptoskit-screen-{version}.dex")
}

/// Builds the command that starts the helper.
pub(super) fn run_command(
	remote: Option<&Remote>,
	serial: &str,
	arguments: &str,
) -> Result<Command, Error> {
	let place = place();
	let script = format!(
		"[ -f {place} ] || exit {ABSENT}; export CLASSPATH={place}; exec app_process / \
		 dev.leptoskit.Screen {arguments}"
	);
	tools::adb_command(remote, serial, &["shell", &script])
}

/// Builds the command that puts what it is fed on the device. The file gets its
/// name only when it is whole.
fn put_command(remote: Option<&Remote>, serial: &str) -> Result<Command, Error> {
	let place = place();
	let size = DEX.len();
	let script = format!(
		"cat > {place}.$$ && [ $(wc -c < {place}.$$) -eq {size} ] && mv {place}.$$ {place}"
	);
	tools::adb_command(remote, serial, &["shell", &script])
}

/// Runs the helper, after putting it on the device where it isn't yet.
fn run(
	remote: Option<&Remote>,
	serial: &str,
	arguments: &str,
	timeout: Duration,
) -> Result<String, Error> {
	let start = || -> Result<ToolOutput, Error> {
		tools::run(&mut run_command(remote, serial, arguments)?, timeout)
	};
	let mut output = start()?;

	if output.code == Some(ABSENT) {
		let put = tools::run_feeding(&mut put_command(remote, serial)?, timeout, Some(DEX))?;

		if !put.success() {
			return Err(remote::classify_tool_failure(remote, "adb", &put));
		}
		output = start()?;
	}

	if !output.success() {
		return Err(remote::classify_tool_failure(remote, "adb", &output));
	}
	Ok(output.stdout)
}

/// Reads the screen in the format of `uiautomator dump`.
pub(super) fn tree(
	remote: Option<&Remote>,
	serial: &str,
	timeout: Duration,
) -> Result<String, Error> {
	run(remote, serial, &format!("tree {}", encoded(READ_PAGE)), timeout)
}

/// Types into the focused input, in place of what it holds or after it.
pub(super) fn enter(
	remote: Option<&Remote>,
	serial: &str,
	text: &str,
	replace: bool,
	timeout: Duration,
) -> Result<(), Error> {
	let action = if replace { "replace" } else { "type" };
	let expression = encoded(&type_in_page(text, replace));
	let text = encoded(text);
	run(
		remote,
		serial,
		&format!("{action} {text} {expression}"),
		timeout,
	)
	.map(|_| ())
}

fn type_in_page(text: &str, replace: bool) -> String {
	let function = TYPE_IN_PAGE.trim_end().trim_end_matches(';');
	let text = serde_json::Value::from(text);
	format!("{function}\n({text}, {replace})")
}

/// Any text as one word for the shell.
fn encoded(text: &str) -> String {
	base64::engine::general_purpose::STANDARD.encode(text)
}

/// Lists the apps with an icon: on each line a package, a tab, and the name
/// under the icon.
pub(super) fn apps(
	remote: Option<&Remote>,
	serial: &str,
	timeout: Duration,
) -> Result<String, Error> {
	run(remote, serial, "apps", timeout)
}

#[cfg(test)]
mod tests {
	use super::*;

	fn script(command: &Command) -> String {
		command
			.get_args()
			.last()
			.unwrap()
			.to_string_lossy()
			.into_owned()
	}

	#[test]
	fn the_helper_starts_from_its_own_file_and_arrives_there_whole() {
		let run = run_command(None, "emulator-5554", "tree").unwrap();
		let args: Vec<_> = run.get_args().take(3).collect();
		assert_eq!(args, ["-s", "emulator-5554", "shell"]);

		let place = place();
		assert_eq!(
			script(&run),
			format!(
				"[ -f {place} ] || exit 97; export CLASSPATH={place}; exec app_process / \
				 dev.leptoskit.Screen tree"
			)
		);

		let put = script(&put_command(None, "emulator-5554").unwrap());
		assert!(put.starts_with(&format!("cat > {place}.$$ && ")));
		assert!(put.ends_with(&format!("mv {place}.$$ {place}")));
		assert!(put.contains(&format!("-eq {}", DEX.len())));
	}

	#[test]
	fn the_compiled_helper_is_the_one_this_code_calls() {
		let has = |text: &str| DEX.windows(text.len()).any(|part| part == text.as_bytes());

		assert!(DEX.starts_with(b"dex\n"));
		for name in ["Ldev/leptoskit/Screen;", "tree", "type", "replace", "apps"] {
			assert!(has(name), "{name}");
		}
	}
}
