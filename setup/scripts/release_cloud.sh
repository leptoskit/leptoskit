#!/usr/bin/env bash
# Brings production to a release: the cluster's settings and nodes first, then
# its images and Secrets.
#
# Takes the environment of deploy_cloud_release.sh, which says what each
# variable is:
#
#   setup/scripts/with_cloud_release_secrets.sh setup/scripts/release_cloud.sh
set -euo pipefail

script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
readonly deploy="${CLOUD_RELEASE_DEPLOY:-$script_dir/deploy_cloud_release.sh}"
readonly update="${CLOUD_RELEASE_UPDATE:-$script_dir/update_cloud_platform.sh}"

# An audited rollback is of the images alone: an older release's settings may
# not be what the newer database and nodes need.
if [ "${LK_DEPLOY_ALLOW_ROLLBACK:-0}" = 1 ]; then
	exec bash "$deploy"
fi

# Nothing changes before all that the rollout insists on holds: the release is
# newer than what runs, the workloads are the ones it knows, and mail works.
LK_DEPLOY_PREFLIGHT=1 bash "$deploy"
bash "$update"

if [ "${LK_DEPLOY_PREFLIGHT:-0}" != 1 ]; then
	# The images are what the cluster just rolled out. This syncs the Secrets,
	# and checks that everything serves.
	bash "$deploy"
fi
