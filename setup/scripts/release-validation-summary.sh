#!/usr/bin/env bash
# Summarize release acceptance for a pull request.
#
# Ordinary pull requests pass cheaply. A release pull request requires the
# existing package, SDK, and generated-project acceptance jobs to succeed;
# skipped, failed, cancelled, missing, or detection-failed jobs fail closed.
set -euo pipefail

plan_result="${PLAN_RESULT:-}"
release="${RELEASE:-}"
package_result="${PACKAGE_RESULT:-}"
sdk_result="${SDK_RESULT:-}"
project_result="${PROJECT_RESULT:-}"

if [[ "$plan_result" != "success" ]]; then
	echo "::error::Release pull request detection did not succeed (result: ${plan_result:-missing})."
	exit 1
fi

case "$release" in
true) ;;
false)
	echo "Ordinary pull request: release acceptance is not required."
	exit 0
	;;
*)
	echo "::error::Release pull request detection returned an invalid result: '${release:-missing}'."
	exit 1
	;;
esac

failed=0
require_success() {
	local label="$1"
	local result="$2"
	if [[ "$result" != "success" ]]; then
		echo "::error::Required ${label} did not succeed (result: ${result:-missing})."
		failed=1
	fi
}

require_success "published crate acceptance" "$package_result"
require_success "SDK acceptance" "$sdk_result"
require_success "generated-project acceptance" "$project_result"

if [[ "$failed" -ne 0 ]]; then
	exit 1
fi

echo "Release acceptance passed for the pull request merge tree."
