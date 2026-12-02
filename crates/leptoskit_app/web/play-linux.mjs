const guest = document.querySelector("#linux-guest");
const status = document.querySelector("#linux-status");
const log = document.querySelector("#linux-log");
const boot = document.querySelector("#linux-boot");
const stop = document.querySelector("#linux-stop");
const run = document.querySelector("#linux-run");
const command = document.querySelector("#linux-command");
const vendor = guest.dataset.vendor;

let vm;

function setStatus(text) {
	status.textContent = text;
}

function append(text) {
	const visible = text.replace(/\u001b\[[0-9;?]*[A-Za-z]/g, "");
	log.textContent += visible;
	log.scrollTop = log.scrollHeight;
}

function isolationNote() {
	return crossOriginIsolated
		? "This document is cross-origin isolated, so several CPUs can share memory."
		: "This document is not cross-origin isolated, so the guest stays on one CPU.";
}

boot.onclick = async () => {
	if (boot.disabled) return;
	boot.disabled = true;
	run.disabled = true;
	log.textContent = "";
	setStatus("Loading the kernel…");
	const began = performance.now();
	try {
		const sdk = await import(`${vendor}dist/web.mjs`);
		const support = await sdk.checkSupport();
		if (!support.ok) {
			setStatus(support.problems.join(" "));
			boot.disabled = false;
			return;
		}
		vm?.stop();
		vm = await sdk.createKernel({
			distro: `${vendor}alpine.erofs`,
			memoryMiB: 128,
		});
		const ready = ((performance.now() - began) / 1000).toFixed(2);
		setStatus(`Alpine is up in ${ready}s. ${isolationNote()}`);
		run.disabled = false;
		vm.exited.then(() => {
			setStatus("The guest has exited.");
			run.disabled = true;
			boot.disabled = false;
			vm = undefined;
		});
	} catch (error) {
		setStatus(
			`The Linux guest is not available. ${error.message} Run crates/leptoskit_app/scripts/fetch-unkernel-playground.sh and package with LEPTOSKIT_PLAY_LINUX=1.`,
		);
		boot.disabled = false;
	}
};

run.onclick = async () => {
	if (!vm || run.disabled) return;
	run.disabled = true;
	const line = command.value;
	append(`$ ${line}\n`);
	try {
		const result = await vm.exec("sh", ["-c", line]);
		append(result.stdout ?? "");
		if (result.stderr) append(result.stderr);
		append(`\n[exit ${result.exitCode}]\n`);
	} catch (error) {
		append(`\n${error.message}\n`);
	} finally {
		if (vm) run.disabled = false;
	}
};

stop.onclick = () => {
	vm?.stop();
	vm = undefined;
	run.disabled = true;
	boot.disabled = false;
	setStatus("Stopped.");
};

command.addEventListener("keydown", (event) => {
	if (event.key === "Enter") {
		event.preventDefault();
		run.click();
	}
});
