// Temporary: how far the wheel moves a long menu of a Mac, and how long a menu takes to close.
const root = "http://127.0.0.1:4723";
const call = async (method, path, body) => {
	const answer = await fetch(root + path, { method, headers: { "content-type": "application/json" }, body: body && JSON.stringify(body) });
	const { value } = await answer.json();
	if (value?.error) throw new Error(`${path} ${value.error}: ${value.message}`);
	return value;
};
const wait = (ms) => new Promise((done) => setTimeout(done, ms));
const { sessionId } = await call("POST", "/session", { capabilities: { alwaysMatch: { platformName: "mac", "appium:automationName": "Mac2", "appium:bundleId": "com.apple.TextEdit", "appium:noReset": true, "appium:serverStartupTimeout": 300000 }, firstMatch: [{}] } });
const at = `/session/${sessionId}`;
const run = (script, args) => call("POST", `${at}/execute/sync`, { script: `macos: ${script}`, args: [args] });
const attribute = (tag, name) => tag.match(new RegExp(` ${name}="([^"]*)"`))?.[1] ?? "";
const place = (tag) => ["x", "y", "width", "height"].map((name) => Number(attribute(tag, name)));
const read = async () => {
	const tree = await call("GET", `${at}/source`);
	const menu = [...tree.matchAll(/<XCUIElementTypeMenu [^>]*>/g)].map(([tag]) => place(tag)).find(([, , , height]) => height > 200);
	const items = Object.fromEntries([...tree.matchAll(/<XCUIElementTypeMenuItem [^>]*>/g)].map(([tag]) => [attribute(tag, "title"), place(tag)[1]]));
	const face = tree.match(/<XCUIElementTypePopUpButton [^>]*>/)?.[0];
	return { menu, first: items["Recently Used"], item: items["Courier New"], last: items.Zapfino, face: face && place(face), value: face && attribute(face, "value") };
};
const keys = (...list) => run("keys", { keys: list });
await run("keys", { keys: [{ key: "n", modifierFlags: 1 << 4 }] }); await wait(1500);
let start = await read();
console.log("start", JSON.stringify(start));
const [x, y, width, height] = start.face;
const open = async () => { await run("click", { x: x + width / 2, y: y + height / 2 }); await wait(900); return read(); };

for (const delta of [1, 2, 3, 4, 6, 10, 15, 20, 30, 45, 70, 100]) {
	const before = await open();
	const [mx, my, mw, mh] = before.menu;
	const line = [];
	let last = before;
	for (const way of [-delta, -delta, delta]) {
		await run("scroll", { x: mx + mw / 2, y: my + mh / 2, deltaX: 0, deltaY: way });
		const steps = [];
		for (const pause of [0, 200, 500]) {
			await wait(pause);
			const now = await read();
			steps.push(now.menu ? last.item - now.item : "closed");
		}
		last = await read();
		line.push(`${way}: ${steps.join(" ")} menu=${last.menu}`);
		if (!last.menu) break;
	}
	console.log(`delta ${delta} from ${before.item} menu=${before.menu} | ${line.join(" | ")}`);
	await keys("XCUIKeyboardKeyEscape"); await wait(900);
}
for (const [name, act] of [["escape", () => keys("XCUIKeyboardKeyEscape")], ["enter", () => keys("XCUIKeyboardKeyReturn")]]) {
	await open(); await keys("V", "e", "r", "d"); await wait(300);
	const from = Date.now(); await act();
	const seen = [];
	for (let turn = 0; turn < 12; turn += 1) { const at = Date.now() - from; const now = await read(); seen.push(`${at}-${Date.now() - from}:${now.menu ? "open" : "closed"}`); await wait(50); }
	console.log(name, seen.join(" ")); console.log(JSON.stringify(await read()));
}
await call("DELETE", at);
