#!/bin/sh
# Hands a node's setup to the node itself, and waits to hear how it went.
#
# Runs in a pod on that node. The work is a unit of the node's own systemd, so
# it carries on when k3s restarts, or when this pod is gone.
set -eu

say() {
	echo "$1"
	echo "$1" >/dev/termination-log
}

on_node() { nsenter --target 1 --mount --uts --ipc --net --pid -- "$@"; }

put_on_node() {
	# shellcheck disable=SC2016 # the node's shell expands it
	on_node sh -c 'cat >"$1"' sh "$2" <"$1"
}

dir="/var/lib/leptoskit/setup/$SETUP"
unit="leptoskit-setup-$SETUP"

if ! on_node systemctl is-active --quiet "$unit"; then
	on_node mkdir -p -m 0700 "$dir"
	put_on_node /setup/setup.sh "$dir/setup.sh"
	put_on_node /setup/guard.sh "$dir/guard.sh"
	on_node rm -f "$dir/result"
	on_node systemd-run --quiet --collect --unit "$unit" sh "$dir/guard.sh" "$dir"
fi

while ! result="$(on_node cat "$dir/result" 2>/dev/null)"; do
	if ! on_node systemctl is-active --quiet "$unit" && ! on_node test -e "$dir/result"; then
		say "the setup stopped before it finished; see $dir/log on the node"
		exit 1
	fi
	sleep 2
done

case "$result" in
done) say "set up" ;;
restored)
	say "the setup failed, and the node is back as it was; see $dir/log on the node"
	exit 1
	;;
*)
	say "the setup failed, and so did putting the node back; see $dir/log on the node"
	exit 1
	;;
esac
