// Prints the apps of a Mac, `id<tab>name` on each line: the one called `name`
// if there is one, wherever it is, and otherwise all in the folders for apps.
// It opens nothing. AppleScript's `id of application` would ask the person at
// the Mac to choose an app when none has the name, and wait for the answer.
ObjC.import("AppKit");

const FOLDERS = [
	"/Applications",
	"/System/Applications",
	`${$.NSHomeDirectory().js}/Applications`,
];

function run([name]) {
	const path = name
		? $.NSWorkspace.sharedWorkspace.fullPathForApplication(name)
		: $();
	return path.isNil()
		? FOLDERS.flatMap(inside).join("\n")
		: described(path.js, name);
}

function inside(folder) {
	const entries = $.NSFileManager.defaultManager.contentsOfDirectoryAtPathError(
		folder,
		null,
	);
	return (ObjC.deepUnwrap(entries) ?? []).flatMap((entry) => {
		const path = `${folder}/${entry}`;
		if (entry.endsWith(".app")) return described(path) ?? [];
		return entry.includes(".") ? [] : inside(path);
	});
}

function described(path, name) {
	const identifier = $.NSBundle.bundleWithPath(path).bundleIdentifier?.js;
	const shown = name ??
		$.NSFileManager.defaultManager.displayNameAtPath(path).js;
	return identifier && `${identifier}\t${shown.replace(/\.app$/, "")}`;
}
