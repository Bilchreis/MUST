#!/usr/bin/env bash
# Usage: NEEDS='<the needs context as JSON>' gate.sh <title>
#
# Writes the result of every needed job to the job summary and fails unless all of them
# succeeded. A skipped or cancelled job did not.
set -euo pipefail
summary=${GITHUB_STEP_SUMMARY:-/dev/stdout}
{
  echo "## $1: $(jq -r 'if length > 0 and all(.result == "success") then "passed" else "failed" end' <<< "$NEEDS")"
  echo
  jq -r 'to_entries[] | "- \(.key): \(.value.result)"' <<< "$NEEDS"
  echo
} >> "$summary"
if ! jq -e 'length > 0 and all(.result == "success")' <<< "$NEEDS" > /dev/null; then
  echo "::error::$1 failed: $(jq -r 'to_entries | map("\(.key) \(.value.result)") | join(", ")' <<< "$NEEDS")"
  exit 1
fi
