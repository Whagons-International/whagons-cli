#!/bin/bash
# Live end-to-end test of the whagons CLI against a real Whagons stack
# (staging by default). It signs in through the browser like a person would,
# then creates, reads, updates, comments on and deletes one task, checks the
# agent attribution, drives the MCP server, and revokes the key.
#
#   E2E_EMAIL=… E2E_PASSWORD=… ./live.sh
#
# Env:
#   W              CLI binary to test (default: whagons on PATH)
#   E2E_EMAIL      email/password user that may approve CLI logins
#   E2E_PASSWORD
#   E2E_TENANT     organization to log in to (default: whagons)
#   E2E_OUT        output directory for the log, screenshots, video (default: ./out)
#   KEEP_TASK=1    keep the test task instead of deleting it
#   E2E_BEFORE_DELETE  shell command run before the task is deleted, with
#                  TASK_NUMBER and TASK_ID set (for example a screenshot script)
#   RECORD=1       record a video of the browser approval into $E2E_OUT/video
#
# Run it after upgrading the Gonvex runtime, the gateway or the CLI: the
# gateway's own tests use a fake runtime and cannot catch protocol drift.
set -uo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
W=${W:-whagons}
TENANT=${E2E_TENANT:-whagons}
OUT=${E2E_OUT:-$HERE/out}
mkdir -p "$OUT"
if [ -z "${WHAGONS_CONFIG_DIR:-}" ]; then WHAGONS_CONFIG_DIR=$(mktemp -d); OWN_CONFIG=1; fi
export WHAGONS_CONFIG_DIR
export WHAGONS_NO_UPDATE_CHECK=1
export WHAGONS_AGENT=${WHAGONS_AGENT:-"whagons CLI E2E"}
export SCREENSHOT_DIR=${SCREENSHOT_DIR:-$OUT/shots}
[ "${RECORD:-}" = 1 ] && export VIDEO_DIR=${VIDEO_DIR:-$OUT/video}
LOG=$OUT/run.log
: > "$LOG"
# Whatever happens, do not leave a working key or its config behind.
on_exit() {
  if [ -n "${LOGGED_IN:-}" ]; then "$W" auth logout >/dev/null 2>&1 && echo "revoked the test key on exit" | tee -a "$LOG"; fi
  if [ -n "${OWN_CONFIG:-}" ]; then rm -rf "$WHAGONS_CONFIG_DIR"; fi
}
trap on_exit EXIT
step() { printf '\n== %s\n' "$*" | tee -a "$LOG"; }
fail() { echo "FAIL: $*" | tee -a "$LOG"; exit 1; }
[ -n "${E2E_EMAIL:-}" ] && [ -n "${E2E_PASSWORD:-}" ] || fail "set E2E_EMAIL and E2E_PASSWORD"

step "version + meta"
"$W" version --json | tee -a "$LOG"
"$W" api GET meta --json | tee -a "$LOG" || fail "meta"

step "auth login --no-wait"
START=$("$W" auth login --no-wait --json --tenant "$TENANT" 2>>"$LOG") || fail "login start"
echo "$START" | tee -a "$LOG"
URL=$(echo "$START" | jq -r .verificationUriComplete)
[ -n "$URL" ] && [ "$URL" != null ] || fail "no verification URL"

step "browser approval as $E2E_EMAIL"
APPROVAL=$(node "$HERE/approve-login.mjs" "$URL" "$TENANT" approve 2>>"$LOG")
echo "$APPROVAL" | tee -a "$LOG"
echo "$APPROVAL" | grep -q '"ok":true' || fail "browser approval"

step "auth wait"
"$W" auth wait --timeout 60s --json 2>>"$LOG" | tee -a "$LOG" || fail "auth wait"
LOGGED_IN=1

step "whoami"
WHO=$("$W" whoami --json) || fail "whoami"
echo "$WHO" | tee -a "$LOG"
echo "$WHO" | jq -e '.verified == true' >/dev/null || fail "not verified"

step "reference data"
"$W" workspaces --json --jq 'length' | tee -a "$LOG"
WS=$("$W" workspaces --json --jq '.[0].name' | head -1)
echo "workspace: $WS" | tee -a "$LOG"
"$W" statuses --json --jq 'length' | tee -a "$LOG"

step "tasks list"
LISTED=$("$W" tasks list --limit 3 --json) || fail "tasks list"
echo "$LISTED" | jq -c '.[] | {id, name}' | tee -a "$LOG"
[ "$(echo "$LISTED" | jq length)" -gt 0 ] || fail "tasks list is empty"

step "function catalog"
"$W" functions list --json --jq 'length' | tee -a "$LOG"
"$W" functions search approval decide --json --jq '.[0:3] | .[].path' | tee -a "$LOG"
"$W" functions describe tasks.getByNumericId --json --jq '{path, kind, signature}' | tee -a "$LOG" || fail "describe"

step "create task"
NAME="[CLI E2E] whagons CLI end-to-end check $(date -u +%Y%m%dT%H%M%SZ)"
CREATED=$("$W" tasks create --name "$NAME" --workspace "$WS" --assign me --json 2>>"$LOG") || fail "create"
echo "$CREATED" | tee -a "$LOG"
N=$(echo "$CREATED" | jq -r '.id')
TASK_ID=$(echo "$CREATED" | jq -r '.taskId')
[ -n "$N" ] && [ "$N" != null ] && [ -n "$TASK_ID" ] && [ "$TASK_ID" != null ] || fail "create returned no task number or id"
# From here on every write goes to TASK_ID, never the number: if the server
# handed out a number another task already has, the number leads elsewhere.
# On failure, remove only the task this run created.
cleanup() { "$W" tasks delete "$TASK_ID" --yes --json >/dev/null 2>&1 && echo "deleted task $TASK_ID after the failure" | tee -a "$LOG"; }
fail() { echo "FAIL: $*" | tee -a "$LOG"; cleanup; exit 1; }

step "the number leads to this task"
"$W" tasks get "$TASK_ID" --json | jq -e --arg name "$NAME" '.name == $name' >/dev/null || fail "task $TASK_ID is not the one just created"
BY_NUMBER=$("$W" tasks get "$N" --json --jq '._id') || fail "get by number"
[ "$BY_NUMBER" = "$TASK_ID" ] || fail "task number $N leads to task $BY_NUMBER, not to $TASK_ID (duplicate task number)"
echo "#$N -> $TASK_ID" | tee -a "$LOG"

step "assigned to me"
"$W" tasks list --mine --json --jq '.[] | {id, name}' | tee -a "$LOG"
"$W" tasks list --mine --json | jq -e --arg id "$TASK_ID" 'any(.[]; ._id == $id)' >/dev/null || fail "task $TASK_ID missing from --mine"

step "get + generic call"
"$W" tasks get "$TASK_ID" --json --jq '{id, name, createdVia}' | tee -a "$LOG" || fail "get"
"$W" call tasks.getByNumericId -d "{\"id\": $N}" --json --jq 'if type=="array" then .[0] else . end | {id, name}' | tee -a "$LOG" || fail "call"

step "open link"
APP_URL=$("$W" whoami --json --jq '.appUrl')
LINK=$("$W" tasks open "$TASK_ID" --print --json --jq '.url') || fail "tasks open"
echo "$LINK" | tee -a "$LOG"
[ "$LINK" = "$APP_URL/workspace/all?task=$TASK_ID&taskOpen=details" ] || fail "tasks open link $LINK is not on $APP_URL"
curl -fsS -o /dev/null "$LINK" || fail "tasks open link does not load"

step "comment"
"$W" tasks comment "$TASK_ID" "Checked by the whagons CLI end-to-end test." --json | tee -a "$LOG" || fail "comment"
"$W" tasks comments "$TASK_ID" --json --jq '.[] | {authorKind, authorName, source, note}' | tee -a "$LOG"

step "update"
"$W" tasks update "$TASK_ID" --description "Updated by the whagons CLI end-to-end test." --due +2d --json | tee -a "$LOG" || fail "update"
"$W" tasks get "$TASK_ID" --json --jq '{id, description, dueDate}' | tee -a "$LOG"

step "mcp (stdio)"
MCP_OUT=$(printf '%s\n' \
  '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"whagons-e2e-mcp","version":"1.0"}}}' \
  '{"jsonrpc":"2.0","method":"notifications/initialized"}' \
  '{"jsonrpc":"2.0","id":2,"method":"tools/list"}' \
  "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/call\",\"params\":{\"name\":\"get_task\",\"arguments\":{\"task\":\"$TASK_ID\"}}}" \
  | "$W" mcp 2>>"$LOG")
echo "$MCP_OUT" | jq -c 'select(.id==2) | {tools: [.result.tools[].name]}' | tee -a "$LOG"
echo "$MCP_OUT" | jq -c 'select(.id==3) | {isError: .result.isError, task: (.result.content[0].text | fromjson | {id, name})}' | tee -a "$LOG"
echo "$MCP_OUT" | jq -e 'select(.id==3) | .result.isError != true' >/dev/null || fail "mcp get_task"

step "history (attribution)"
LOGS=$("$W" tasks logs "$TASK_ID" --json) || fail "task logs"
echo "$LOGS" | jq -c '.[] | {action, agent: .newValues.agentName, onBehalfOf: .newValues.onBehalfOfUserId}' | tee -a "$LOG"
echo "$LOGS" | jq -e --arg agent "$WHAGONS_AGENT" 'any(.[]; .newValues.agentName == $agent)' >/dev/null || fail "no log attributed to $WHAGONS_AGENT"

if [ -n "${E2E_BEFORE_DELETE:-}" ]; then
  step "before delete: $E2E_BEFORE_DELETE"
  TASK_NUMBER=$N TASK_ID=$TASK_ID bash -c "$E2E_BEFORE_DELETE" 2>&1 | tee -a "$LOG" | tail -5
fi

if [ -z "${KEEP_TASK:-}" ]; then
  step "delete task"
  "$W" tasks delete "$TASK_ID" --yes --json | tee -a "$LOG" || fail "delete"
else
  echo "keeping task $N" | tee -a "$LOG"
fi

step "logout (revokes the key)"
KEY=$("$W" auth token)
"$W" auth logout --json | tee -a "$LOG" || fail "logout"
LOGGED_IN=
WHAGONS_API_KEY="$KEY" WHAGONS_TENANT="$TENANT" "$W" whoami --json >/dev/null 2>&1
CODE=$?
echo "whoami with the revoked key: exit $CODE (want 3)" | tee -a "$LOG"
[ "$CODE" = 3 ] || fail "revoked key still works"

echo; echo "E2E PASSED (task #$N, $TASK_ID)" | tee -a "$LOG"
