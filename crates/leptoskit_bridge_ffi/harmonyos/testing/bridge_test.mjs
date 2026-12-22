// Drives the HarmonyOS bridge the way `Index.ets` does, in Node. Run it with
// setup/scripts/harmonyos_bridge_test.sh, which builds the addon.
import { deepStrictEqual, equal, ok, throws } from "node:assert/strict";
import { existsSync, mkdtempSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test, { afterEach } from "node:test";

const { Runtime } = createRequire(import.meta.url)(
	process.env.LEPTOSKIT_BRIDGE_ADDON,
);

// Asks the Rust service (`echo`) and an ArkTS plugin (`page`) at launch, and
// adds a view for each answer: the bridge numbers views from 0, so the root is
// 0, and the answers add 1 and 2 in the order they arrive.
const guest = new TextEncoder().encode(`(module
 (import "leptoskit" "node_create" (func $create (param i64 i32)))
 (import "leptoskit" "node_insert" (func $insert (param i64 i64 i32)))
 (import "leptoskit" "commit" (func $commit))
 (import "leptoskit_plugins_v1" "resolve" (func $resolve (param i32 i32) (result i64)))
 (import "leptoskit_plugins_v1" "submit" (func $submit (param i32 i32 i32 i32) (result i64)))
 (import "leptoskit_plugins_v1" "result_len" (func $length (param i64) (result i64)))
 (import "leptoskit_plugins_v1" "take_result" (func $take (param i64 i32 i32) (result i64)))
 (memory (export "memory") 1)
 (data (i32.const 16) "echopage")
 (global $echo (mut i64) (i64.const 0))
 (global $page (mut i64) (i64.const 0))
 (func $ask (param $name i32) (result i64)
   (call $submit (i32.wrap_i64 (call $resolve (local.get $name) (i32.const 4)))
     (i32.const 7) (i32.const 16) (i32.const 2)))
 (func $answered (param $call i64) (param $node i64) (result i64)
   (if (i64.eqz (local.get $call)) (then (return (i64.const 0))))
   (if (i64.ne (call $length (local.get $call)) (i64.const 2)) (then (return (local.get $call))))
   (drop (call $take (local.get $call) (i32.const 64) (i32.const 2)))
   (call $create (local.get $node) (i32.const 1))
   (call $insert (i64.const 1) (local.get $node) (i32.const 0)) (call $commit)
   (i64.const 0))
 (func (export "leptoskit_main")
   (call $create (i64.const 1) (i32.const 0)) (call $commit)
   (global.set $echo (call $ask (i32.const 16)))
   (global.set $page (call $ask (i32.const 20))))
 (func (export "leptoskit_event") (param i64 i32 i32 i32) (result i32) i32.const 0)
 (func (export "leptoskit_plugins_ready"))
 (func (export "leptoskit_poll")
   (global.set $echo (call $answered (global.get $echo) (i64.const 2)))
   (global.set $page (call $answered (global.get $page) (i64.const 3)))))`)
	.buffer;

const created = (batch) =>
	batch.render.mutations.flatMap((mutation) =>
		mutation.Create ? [mutation.Create.id] : []
	);
const until = async (condition) => {
	const deadline = Date.now() + 5000;
	while (!condition()) {
		ok(Date.now() < deadline, "timed out");
		await new Promise((resolve) => setTimeout(resolve, 5));
	}
};

/** A page: pumps on each wake, and keeps what was rendered. */
class Page {
	static opened = [];
	directory = mkdtempSync(join(tmpdir(), "leptoskit-harmonyos-"));
	runtime = new Runtime(guest, this.directory, this.directory);
	created = [];
	requests = [];
	wakes = 0;
	inCall = false;

	constructor() {
		Page.opened.push(this);
		this.runtime.activate(() => {
			equal(this.inCall, false, "a wake never runs inside another call");
			this.wakes += 1;
			this.enter(() => this.pump());
		});
		this.runtime.register("page", [7]);
	}

	pump() {
		return this.runtime.pump();
	}

	enter(call) {
		this.inCall = true;
		let batch;
		try {
			batch = call();
		} finally {
			this.inCall = false;
		}
		this.created.push(...created(batch));
		this.requests.push(...batch.requests);
	}

	joined() {
		return existsSync(join(this.directory, "joined"));
	}
}

// A page left open by a failed test would keep Node running.
afterEach(() => Page.opened.splice(0).forEach((page) => page.runtime.close()));

test("a service answers on a turn of its own, beside the page's plugins", async () => {
	const page = new Page();
	page.enter(() => page.runtime.start(100, 100));
	deepStrictEqual(page.created, [0]);
	equal(page.requests.length, 1, "the service keeps its own calls");
	equal(new TextDecoder().decode(page.requests[0].payload), "ec");
	equal(page.wakes, 0);

	await until(() => page.created.includes(1));
	ok(page.wakes >= 1);
	page.enter(() =>
		page.runtime.complete(page.requests[0].id, 0, new ArrayBuffer(2))
	);
	deepStrictEqual(page.created, [0, 1, 2]);
	page.runtime.close();
	await until(() => page.joined());
});

test("closing lets the service finish, and wakes no closed page", async () => {
	const page = new Page();
	page.enter(() => page.runtime.start(100, 100));
	page.runtime.close();
	page.runtime.close();
	equal(page.joined(), false, "closing does not wait on the UI thread");
	throws(() => page.runtime.pump(), /closed/);
	await until(() => page.joined());
	await new Promise((resolve) => setTimeout(resolve, 50));
	equal(page.wakes, 0);
});

test("services start once, with a callback, before the guest", () => {
	const page = new Page();
	throws(() => page.runtime.activate(() => {}), /already active/);
	const runtime = new Runtime(guest, page.directory, page.directory);
	throws(() => runtime.activate(1), /callback/);
	throws(() => runtime.start(100, 100), /must be activated/);
	runtime.close();
	page.runtime.close();
});

test("an answer waits for a page that missed its wake", async () => {
	const page = new Page();
	page.pump = () => ({ render: { mutations: [] }, requests: [] });
	page.enter(() => page.runtime.start(100, 100));
	await until(() => page.wakes === 1);
	deepStrictEqual(page.created, [0]);
	page.enter(() => page.runtime.pump());
	deepStrictEqual(page.created, [0, 1]);
	page.runtime.close();
	await until(() => page.joined());
});

test("many pages opened and closed leave nothing running", async () => {
	const pages = Array.from({ length: 20 }, () => new Page());
	pages.forEach((page, index) => {
		if (index % 2 === 0) page.enter(() => page.runtime.start(100, 100));
	});
	globalThis.gc();
	pages.forEach((page) => page.runtime.close());
	await until(() => pages.every((page) => page.joined()));
	globalThis.gc();
	// Node only exits by itself once every wake queue has been released.
});
