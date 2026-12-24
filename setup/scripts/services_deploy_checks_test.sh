#!/usr/bin/env bash
# Deployment checks wait for service routes as well as the app's probe.

set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source-path=SCRIPTDIR
# shellcheck source=services_deploy_checks.sh
source "$SCRIPT_DIR/services_deploy_checks.sh"

fail() {
	echo "FAIL: $*" >&2
	exit 1
}

test_waits_for_delayed_service_routes_even_when_the_app_is_ready() {
	local clock=0
	local analytics_calls=0
	local echo_calls=0

	sdc_now() {
		printf '%s\n' "$clock"
	}

	sdc_sleep() {
		clock=$((clock + $1))
	}

	sdc_request() {
		local _base="$1"
		local path="$2"
		local method="${3:-GET}"
		local body="${4-}"

		SDC_STATUS=""
		SDC_HEADERS=""
		SDC_BODY=""
		SDC_ERROR=""

		if [[ "$path" == "${ANALYTICS}/api/summary" ]]; then
			if [[ "$method" != "POST" || "$body" != '{"days":7}' ]]; then
				fail "unexpected analytics probe: ${method} ${body}"
			fi
			analytics_calls=$((analytics_calls + 1))
			case "$analytics_calls" in
			1)
				SDC_ERROR="not listening"

				return 1
				;;
			2)
				SDC_STATUS="503"

				return 0
				;;
			*)
				SDC_STATUS="200"

				return 0
				;;
			esac
		elif [[ "$path" == "${ECHO}/headers" ]]; then
			echo_calls=$((echo_calls + 1))

			if [[ "$echo_calls" -eq 1 ]]; then
				SDC_STATUS="503"
			else
				SDC_STATUS="200"
			fi

			return 0
		else

			if [[ "$path" != "/readyz" ]]; then
				fail "unexpected probe path: ${path}"
			fi

			SDC_STATUS="200"

			return 0
		fi
	}

	wait_until_ready "http://edge" 10

	if [[ "$clock" -ne 4 ]]; then
		fail "expected clock=4, got ${clock}"
	fi

	if [[ "$analytics_calls" -ne 3 ]]; then
		fail "expected 3 analytics calls, got ${analytics_calls}"
	fi

	if [[ "$echo_calls" -ne 3 ]]; then
		fail "expected 3 echo calls, got ${echo_calls}"
	fi
	echo "PASS test_waits_for_delayed_service_routes_even_when_the_app_is_ready"
}

test_a_persistently_unavailable_service_fails_with_its_route() {
	local clock=0

	sdc_now() {
		printf '%s\n' "$clock"
	}

	sdc_sleep() {
		clock=$((clock + $1))
	}

	sdc_request() {
		local _base="$1"
		local path="$2"
		SDC_HEADERS=""
		SDC_BODY=""
		SDC_ERROR=""
		if [[ "$path" == "${ANALYTICS}/api/summary" ]]; then
			SDC_STATUS="503"
		else
			SDC_STATUS="200"
		fi

		return 0
	}

	local err="" rc=0
	err="$( (wait_until_ready "http://edge" 1) 2>&1)" || rc=$?

	if [[ "$rc" -eq 0 ]]; then
		fail "expected persistent 503 to fail"
	fi

	if [[ "$err" != *"analytics/api/summary answered 503"* ]]; then
		fail "expected error mentioning 'analytics/api/summary answered 503', got: ${err}"
	fi
	echo "PASS test_a_persistently_unavailable_service_fails_with_its_route"
}

main() {
	test_waits_for_delayed_service_routes_even_when_the_app_is_ready
	test_a_persistently_unavailable_service_fails_with_its_route
}

main "$@"
