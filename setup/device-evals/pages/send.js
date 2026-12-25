// Reports what was done to the page to the eval runner.
function send(event, data) {
	fetch("/event", { method: "POST", body: JSON.stringify({ event, ...data }) });
}
