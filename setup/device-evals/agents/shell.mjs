// The `lk` that an agent's shell runs.
import {
	chmodSync,
	existsSync,
	mkdirSync,
	readFileSync,
	writeFileSync,
} from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const GUARD = join(dirname(fileURLToPath(import.meta.url)), "guard.mjs");

/** How to start `lk`: as it is, or held to the apps in `guard`. */
export const command = (lk, guard) =>
	guard ? [process.execPath, GUARD, lk, JSON.stringify(guard)] : [lk];

/**
 * Puts the `lk` under test first in the agent's PATH, also where its shell
 * starts from the person's own profile and would find an installed one.
 * `used()` says whether that `lk` ran, and `controlled()` whether it ran one of
 * the device commands.
 */
export function shellWith(lk, directory, guard) {
	const programs = join(directory, "bin");
	const log = join(directory, "lk-calls.log");
	const settings = join(directory, "shell.sh");
	mkdirSync(programs, { recursive: true });
	for (const name of ["lk", "leptoskit"]) {
		const program = join(programs, name);
		writeFileSync(
			program,
			`#!/bin/sh\necho "$*" >> "${log}"\nexec ${
				command(lk, guard).map((word) => `'${word}'`).join(" ")
			} "$@"\n`,
		);
		chmodSync(program, 0o755);
	}
	writeFileSync(settings, `export PATH="${programs}:$PATH"\n`);
	return {
		environment: {
			PATH: `${programs}:${process.env.PATH}`,
			// Claude Code reads this file before each command.
			CLAUDE_ENV_FILE: settings,
			// Bash reads this one when it isn't interactive.
			BASH_ENV: settings,
		},
		used: () => existsSync(log),
		controlled: () =>
			existsSync(log) && /^device (?!--help)/m.test(readFileSync(log, "utf8")),
	};
}
