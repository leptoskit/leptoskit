#!/bin/sh
# Runs a node's setup, and puts the node's files back if k3s isn't healthy
# after it. Runs on the node, as a unit of its own: k3s restarts on the way.
#
# In the directory it is given: `setup.sh` is what to run, `before` what the
# files were, `log` what happened and `result` how it went (`done`, `restored`
# or `broken`).
set -u

dir="$1"
exec >>"$dir/log" 2>&1
echo "== $(date -u +%Y-%m-%dT%H:%M:%SZ)"

# Every file the setup writes, and the copy k3s makes of the kubelet's settings
# and keeps when it is no longer given any.
files="
/etc/sysctl.d/90-leptoskit.conf
/etc/sysctl.d/91-leptoskit-build.conf
/etc/sysctl.d/99-leptoskit-scale.conf
/etc/subuid
/etc/subgid
/etc/rancher/k3s/kubelet.yaml
/etc/rancher/k3s/config.yaml
/etc/ssh/sshd_config.d/00-leptoskit.conf
/etc/nftables.conf
/etc/containerd/runsc.toml
/etc/systemd/system/leptoskit-k3s.service
/var/lib/rancher/k3s/agent/etc/containerd/config-v3.toml.tmpl
/var/lib/rancher/k3s/agent/etc/kubelet.conf.d/10-cli-config.conf
/usr/local/bin/k3s
/usr/local/bin/runsc
/usr/local/bin/containerd-shim-runsc-v1
/usr/local/bin/gvisor-bin
"

save() {
	rm -rf "$dir/before" "$dir/absent" "$dir/no-kubelet-user"
	id kubelet >/dev/null 2>&1 || : >"$dir/no-kubelet-user"
	mkdir -p "$dir/before"
	: >"$dir/absent"
	for file in $files; do
		if [ -e "$file" ]; then
			cp -a --parents "$file" "$dir/before/" || return 1
		else
			echo "$file" >>"$dir/absent"
		fi
	done
}

# Answers whether anything had to be put back.
put_back() {
	rm -f "$dir/changed"
	(cd "$dir/before" && find . ! -type d) | while read -r file; do
		cmp -s "$dir/before/$file" "/$file" && continue
		cp -a --remove-destination "$dir/before/$file" "/$file"
		echo "$file" >>"$dir/changed"
	done
	while read -r file; do
		[ -e "$file" ] || continue
		rm -rf "$file"
		echo "$file" >>"$dir/changed"
	done <"$dir/absent"
	# A kubelet that finds this user, but no ids set aside for it, doesn't
	# start. Without the user it uses ids of its own choosing.
	if [ -e "$dir/no-kubelet-user" ] && id kubelet >/dev/null 2>&1; then
		userdel kubelet
		echo "the user kubelet" >>"$dir/changed"
	fi
	[ -s "$dir/changed" ]
}

ready() {
	curl -fsS -m 5 http://127.0.0.1:10248/healthz >/dev/null || return 1
	[ ! -s /etc/rancher/k3s/k3s.yaml ] || k3s kubectl get --raw=/readyz >/dev/null
}

# Three good answers in a row within five minutes.
healthy() {
	good=0
	for _ in $(seq 1 60); do
		if systemctl is-active --quiet leptoskit-k3s && ready; then
			good=$((good + 1))
			[ "$good" -lt 3 ] || return 0
		else
			good=0
		fi
		sleep 5
	done
	return 1
}

finish() {
	rm -f "$dir/unfinished"
	echo "$1" >"$dir/result.new"
	mv "$dir/result.new" "$dir/result"
	echo "== $1"
	exit 0
}

# A setup cut short, by a power cut for one, is run again: what it had
# changed by then isn't what to go back to.
if [ ! -e "$dir/unfinished" ]; then
	save || finish restored
	: >"$dir/unfinished"
fi

if [ -s /etc/rancher/k3s/k3s.yaml ]; then
	k3s etcd-snapshot save --name before-setup || echo "no snapshot of the cluster's data was taken"
fi

if timeout 1200 sh "$dir/setup.sh" && healthy; then
	# Only the last setup's copies are kept.
	find /var/lib/leptoskit/setup -mindepth 1 -maxdepth 1 ! -path "$dir" -exec rm -rf {} +
	finish 'done'
fi

echo "== putting the node back"
if put_back; then
	systemctl daemon-reload
	sysctl --system
	[ ! -s /etc/nftables.conf ] || nft -f /etc/nftables.conf
	systemctl restart ssh
	systemctl restart leptoskit-k3s
fi

if healthy; then
	finish restored
fi
finish broken
