#!/usr/bin/env bash
# The fixture the `studio2-*` journey flows are written against (#381, #1808): a disposable
# Runtime with one seeded run and one unanswered agent question, and this repository's Studio dev
# server pointed at it. `graphhelm journey replay studio2-<id>` runs against what this script starts.
# For studio2-two-projects (GRAPHHELM_JOURNEY_FLOW) it also starts a second project, `proj-two`, with
# its own Runtime on <runtime port>+2 and one run; it does not register it, the flow's add step does.
#
#   tools/studio-journey-fixture/fixture.sh up   <fixture dir> [runtime port] [studio port]
#   tools/studio-journey-fixture/fixture.sh down <fixture dir>
#
# Defaults: Runtime 127.0.0.1:8797, Studio 127.0.0.1:5184 (the flows' `base`). Both must be free.
# Needs: `graphhelm` on PATH (or GRAPHHELM_BIN), node and npm, the Studio's dependencies installed
# (`npm --prefix apps/studio ci`). Secrets stay in files under <fixture dir>/.graphhelm; the
# script never prints them. The Studio creates its browser session on shell navigation, so the page
# opens connected: http://127.0.0.1:<studio port>/
set -euo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
bin=${GRAPHHELM_BIN:-graphhelm}
cmd=${1:-}; dir=${2:-}; rport=${3:-8797}; sport=${4:-5184}
[ -n "$cmd" ] && [ -n "$dir" ] || { sed -n 2,12p "$0"; exit 2; }
if [ "$cmd" = up ]; then
  [[ "$rport" =~ ^[0-9]+$ ]] && (( rport > 0 && rport < 65536 )) && [ "$rport" != 8793 ] || { echo 'fixture: unsafe Runtime port' >&2; exit 2; }
  [[ "$sport" =~ ^[0-9]+$ ]] && (( sport > 0 && sport < 65536 )) && [ "$sport" != "$rport" ] || { echo 'fixture: unsafe Studio port' >&2; exit 2; }
fi
mkdir -p "$dir"; dir=$(cd "$dir" && pwd)
. "$(dirname "$0")/wait.sh"
pids="$dir/.graphhelm/fixture.pids"
rt="$dir/project/.graphhelm"

# Resolve live listeners, never a port alone: a crashed fixture's port may have been reused.
# Vite's command names this checkout and its exact strict port; serve names the fixture dir.
# #2656: a seeding POST may be slow under load. Retry it a bounded number of times, then exit with
# a named failure instead of curl's bare code. Usage: seed_post <name> <curl args...>
seed_post() {
  local name="$1"; shift
  local attempt code=0
  for attempt in 1 2 3; do
    curl -sf --max-time 10 "$@" && return 0
    code=$?
    echo "fixture: seeding call '$name' failed (curl exit $code, attempt $attempt of 3)" >&2
    sleep 1
  done
  echo "fixture: seeding call '$name' did not succeed after 3 attempts (curl exit $code)" >&2
  return "$code"
}

fixture_listeners() {
  local action=$1; shift
  if [ -r /proc/$$/winpid ]; then
    GH_FIXTURE_DIR="$(cygpath -am "$dir")" GH_FIXTURE_REPO="$(cygpath -am "$repo")" GH_FIXTURE_DIR_POSIX="${dir#/}" \
      GH_FIXTURE_PORTS="$*" GH_FIXTURE_ACTION="$action" powershell.exe -NoProfile -NonInteractive -Command "$(cat <<'PS'
$ErrorActionPreference = 'Stop'
$fixtureDir = $env:GH_FIXTURE_DIR.Replace('\','/').ToLowerInvariant().TrimEnd('/') + '/'
# Git Bash rewrites an env value that starts with / into a Windows path, so it is passed without the slash.
$fixtureDirPosix = '/' + $env:GH_FIXTURE_DIR_POSIX.ToLowerInvariant().TrimEnd('/') + '/'
$vite = $env:GH_FIXTURE_REPO.Replace('\','/').ToLowerInvariant().TrimEnd('/') + '/apps/studio/'
$ports = @($env:GH_FIXTURE_PORTS -split ' ' | Where-Object { $_ -match '^\d+$' -and $_ -notin @('5196','8793') })
$processes = @{}
Get-CimInstance Win32_Process | ForEach-Object { $processes[[string]$_.ProcessId] = $_.CommandLine }
# #2607: the launcher's PATH may lack System32; call netstat by its full path.
# #2607: run netstat through .NET with its output redirected: PowerShell's & does not run a full-path
# .exe when PATHEXT is restricted (the launcher's), and the pipeline form reported a document instead.
function Get-NetstatLines {
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = Join-Path $env:SystemRoot 'System32\NETSTAT.EXE'
    $psi.Arguments = '-ano'
    $psi.RedirectStandardOutput = $true
    $psi.UseShellExecute = $false
    $proc = [System.Diagnostics.Process]::Start($psi)
    $text = $proc.StandardOutput.ReadToEnd()
    $proc.WaitForExit()
    return ($text -split "`r?`n")
}
$listeners = Get-NetstatLines | Where-Object { $_ -match 'LISTENING' }
foreach ($line in $listeners) {
    $fields = $line.Trim() -split '\s+'
    # #2607: -notmatch does not set $Matches, so the port is read only after a positive -match.
    if ($fields[1] -match '^127\.0\.0\.1:(\d+)$') { $port = $Matches[1] } else { continue }
    if ($port -notin $ports) { continue }
    $listenerId = $fields[-1]
    $commandLine = $processes[$listenerId]
    if (-not $commandLine) { continue }
    $commandLine = $commandLine.Replace('\','/').ToLowerInvariant()
    # #2607: a Runtime started with the Git Bash form of the path (/d/...) is this fixture's too.
    $owned = $commandLine.Contains($fixtureDir) -or $commandLine.Contains($fixtureDirPosix) -or ($commandLine.Contains($vite) -and $commandLine.Contains('/vite/bin/vite.js') -and $commandLine -match (('--port\s+{0}\s+--strictport(?:\s|$)' -f $port)))
    if (-not $owned) { continue }
    if ($env:GH_FIXTURE_ACTION -eq 'kill') {
        & (Join-Path $env:SystemRoot 'System32\taskkill.exe') /PID $listenerId /T /F 2>$null | Out-Null
    } else {
        Write-Output $listenerId
    }
}
PS
)" | tr -d '\r'
  elif command -v lsof > /dev/null; then
    local port pid line
    for port in "$@"; do
      case "$port" in 5196|8793) continue ;; esac
      for pid in $(lsof -t -iTCP@127.0.0.1:"$port" -sTCP:LISTEN 2>/dev/null | sort -u); do
        line=$(ps -p "$pid" -o args= || true)
        if [[ "$line" == *"$dir/"* ]] || [[ "$line" == *"$repo/apps/studio/"* && ( "$line" == *"/vite/bin/vite.js"* || "$line" == *"/node_modules/.bin/vite "* ) && "$line " == *"--port $port --strictPort "* ]]; then
          if [ "$action" = kill ]; then kill "$pid" 2>/dev/null || true; else echo "$pid"; fi
        fi
      done
    done
  fi
}

case "$cmd" in
up)
  # A healthy pre-existing listener is never a fixture owned by this invocation.
  # #2617: name what answered (its address and HTTP status), so a failed launch can be traced.
  if health=$(curl -fsS --max-time 1 -o /dev/null -w '%{http_code}' "http://127.0.0.1:$rport/health" 2>/dev/null); then echo "fixture: Runtime port already occupied (127.0.0.1:$rport/health answered HTTP $health)" >&2; exit 2; fi
  # #2527: a port that already accepts connections fails here, by name, before any setup runs; a
  # busy Studio port used to be found only after the npm setup, so the Studio waited for the cap.
  for busy in "$rport" "$sport"; do
    if (exec 3<>"/dev/tcp/127.0.0.1/$busy") 2>/dev/null; then
      echo "fixture: port $busy already occupied (busy port; choose another); connect accepted by 127.0.0.1:$busy" >&2; exit 2
    fi
  done
  # #2863: the journeys the fixture lists are the ids in journeys.list, not every flow in the
  # repository. A listed id with no flow fails here, by name, before any setup runs.
  bash "$(dirname "$0")/journey_set.sh" check "$repo/.graphhelm/journeys" "$(dirname "$0")/journeys.list" || exit 3
  # Record the launcher first: down must stop it before it can spawn any more children.
  mkdir -p "$dir/.graphhelm"
  echo "up $$ $(cat /proc/$$/winpid 2> /dev/null || true)" > "$pids"
  echo "ports $rport $sport" >> "$pids"
  # #560 review: a missing dependency fails here, named, instead of hanging a later step.
  command -v node > /dev/null || { echo "fixture: node is not on PATH" >&2; exit 3; }
  command -v npm > /dev/null || { echo "fixture: npm is not on PATH" >&2; exit 3; }
  [ -d "$repo/apps/studio/node_modules" ] || { echo "fixture: $repo/apps/studio has no node_modules (npm --prefix apps/studio ci)" >&2; exit 3; }
  # The Runtime reads journeys and delivered documents from a disposable project. Copy the
  # journeys byte-for-byte; never let a document save reach the source repository (#585).
  # Its events, keys and tokens live in that project's own .graphhelm: `serve` refuses events
  # that sit in another folder's .graphhelm (#1298). <dir>/.graphhelm keeps the fixture's files.
  mkdir -p "$dir/project/.graphhelm" "$dir/project/docs"
  if [ ! -d "$dir/project/.git" ]; then
    git -C "$dir/project" init -q
    printf '# demo\n' > "$dir/project/README.md"
    git -C "$dir/project" add -A && git -C "$dir/project" -c user.email=demo@example.com -c user.name=demo commit -qm init
  fi
  "$bin" --json init --project "$dir/project" --bind "127.0.0.1:$rport" --harness codex > "$dir/.graphhelm/init.json"
  export GRAPHHELM_FIXTURE_RUNTIME_PORT="$rport" GRAPHHELM_EVENTS_KEY="$(cat "$rt/serve.key")"
  # #2863: only the flows named in journeys.list (byte-for-byte), so the Proof count moves only when
  # that list is edited; flows added to the repository later are not listed here.
  bash "$(dirname "$0")/journey_set.sh" copy "$repo/.graphhelm/journeys" "$(dirname "$0")/journeys.list" "$dir/project/.graphhelm/journeys"
  # #1905, #2077: every studio2 flow played on this fixture names this fixture's Studio as its base.
  # #2587: the copied journeys stay byte-identical (their approval digests bind `base`); the Studio
  # port is named at run time for the preview instead, so no tracked flow file is edited.
  export GRAPHHELM_FIXTURE_BASE="http://127.0.0.1:$sport"
  # #1041: the files the flows name in `scope`, so a fixture preview is not refused flow.scope_path_missing.
  node "$(dirname "$0")/copy_scope.mjs" "$repo" "$dir/project" > /dev/null
  # #1635: an owner approval needs a preview recorded at the flow's scope commit, the last commit
  # touching the flow and its scope; untracked copies have none, so commit them (never the keys).
  git -C "$dir/project" add -f -- .graphhelm/journeys
  git -C "$dir/project" add -A -- apps docs
  git -C "$dir/project" diff --cached --quiet \
    || git -C "$dir/project" -c user.email=demo@example.com -c user.name=demo commit -qm 'fixture: journeys and their scope'
  # #1448: the browser observer the fixture's own previews (the Studio's Run again) need, set up as
  # `setup --install-observer playwright` does: the driver and judge from this checkout, and the
  # pinned @playwright/test resolvable from the project (the runner clears NODE_PATH). Offline cache
  # first; when npm cannot install it, previews still end OBSERVER_MISSING rather than failing up.
  mkdir -p "$dir/project/.graphhelm/observers"
  cp "$repo/tools/journey-driver/driver.mjs" "$dir/project/.graphhelm/observers/journey_driver.mjs"
  cp "$repo/tools/journey-driver/judge.mjs" "$dir/project/.graphhelm/observers/judge.mjs"
  # The driver imports ../hidden-node-children.mjs, and `observer_ready` counts it among the three
  # files a ready observer has: without it every inner browser run installs on a "warm" fixture.
  cp "$repo/tools/hidden-node-children.mjs" "$dir/project/.graphhelm/hidden-node-children.mjs"
  [ -f "$dir/project/package.json" ] || printf '{"private":true}\n' > "$dir/project/package.json"
  npm --prefix "$dir/project" install --save-dev --prefer-offline --no-audit --no-fund \
    @playwright/test@1.64.0 > "$dir/.graphhelm/observer-install.log" 2>&1 \
    || echo "fixture: @playwright/test not installed (see $dir/.graphhelm/observer-install.log); previews end OBSERVER_MISSING" >&2
  printf '# Release notes: version 0.1\n' > "$dir/project/docs/RELEASE_NOTES.md"
  # #585: a route manifest of the fixture's own, listed and written by the Studio's Models panel
  # (Add model). Listing only: `--gateway-manifest` wires no executor, so nodes stay on fixtures.
  cp "$repo/examples/gateway/astra-routes.json" "$rt/routes.json"
  # #1448: the studio-* flows sign in with this token; a preview the Runtime starts hands its
  # runner every GRAPHHELM_SECRET_* it holds. Set for serve only, never printed.
  # #1556: the fixture's own build-slot root, so the Lanes board can show a real slot holder.
  mkdir -p "$dir/slots"
  # #1808: studio2-lanes-needs-action needs silent lanes; this Runtime counts a lane silent after
  # one minute instead of thirty, so the fixture comes up within the launcher's budget.
  if [ "${GRAPHHELM_JOURNEY_FLOW:-}" = studio2-lanes-needs-action ]; then export GRAPHHELM_FIXTURE_SILENT_AFTER_SECONDS=60; fi
  # #2055: the reviewed main (--reviewed-remote) must exist before serve starts; the flows are
  # pushed to it once written, below. Only for the confirm flow.
  reviewed_remote=
  if [ "${GRAPHHELM_JOURNEY_FLOW:-}" = studio2-proof-confirm ]; then
    rm -rf "$dir/reviewed.git"; mkdir -p "$dir/reviewed.git"
    reviewed_remote="$dir/reviewed.git"
    if [ -r /proc/$$/winpid ]; then reviewed_remote=$(cygpath -am "$reviewed_remote"); fi
    git init -q --bare "$dir/reviewed.git"
  fi
  reviewed_args=(); [ -z "${reviewed_remote:-}" ] || reviewed_args=(--reviewed-remote "$reviewed_remote")
  # The Studio override (exported above) is for the copied studio2 flows, which name 5184. The
  # Runtime runs only the fixture's own flows, each with its own `base` (runtime-health reads the
  # Runtime itself): on the Studio's base its /health answers 403 session_required, so every Run
  # from the Proof view ended failed. The Runtime therefore starts without the override.
  GRAPHHELM_SECRET_STUDIO_TOKEN="$(head -1 "$rt/events.token")" \
  nohup env -u GRAPHHELM_FIXTURE_BASE "$bin" serve --events "$rt/events" --bind "127.0.0.1:$rport" --project "$dir/project" \
    --keyring "$rt/keyring" --key-id studio --gateway-manifest "$rt/routes.json" --slot-root "$dir/slots" ${reviewed_args[@]+"${reviewed_args[@]}"} \
    > "$dir/.graphhelm/serve.out" 2> "$dir/.graphhelm/serve.err" &
  echo "serve $! $(cat /proc/$!/winpid 2> /dev/null)" >> "$pids"
  for _ in $(seq 1 30); do curl -sf --max-time 10 "http://127.0.0.1:$rport/health" > /dev/null && break; sleep 1; done
  curl -sf --max-time 10 "http://127.0.0.1:$rport/health" > /dev/null || { echo "runtime did not answer on $rport"; cat "$dir/.graphhelm/serve.err"; exit 1; }
  [ -n "$(fixture_listeners record "$rport")" ] || { echo 'fixture: Runtime listener is not owned by this fixture' >&2; exit 1; }
  # #1672: one recorded passing preview, so the Proof view has a real observer to name. A draft
  # preview plays only read-only acts, so the seed flow reads this fixture's own Runtime health
  # with GET; its runner records itself. FIXTURE-ONLY: it lives only in the fixture project, and
  # it is not evidence that a real project's preview records an observer.
  cat > "$dir/project/.graphhelm/journeys/runtime-health.journey.yaml" <<FLOW
schema: graphhelm.journey-flow/1
id: runtime-health
title: Read the Runtime health
purpose: The fixture's Runtime answers its health check.
status: draft
approved: null
base: http://127.0.0.1:$rport
actors: [owner]
secrets: []
risks: []
screens:
  - id: checked
    title: The health answer read again
    url: /health
    state: success
    expect: [{role: status, name: "200", because: a healthy Runtime answers its health route with HTTP 200}, {role: json, name: ok=true, because: the fixture Runtime is up and says so}, {role: json, name: command=serve.health, because: the answer comes from the Runtime's own health handler}]
    scope: unknown
  - id: start
    title: The Runtime answers its health check
    url: /health
    state: stable
    expect: [{role: status, name: "200", because: a healthy Runtime answers its health route with HTTP 200}, {role: json, name: ok=true, because: the fixture Runtime is up and says so}]
    scope: unknown
edges:
  - id: read
    from: start
    to: checked
    why: Reading the health route again gives the same healthy answer.
    acts:
      - {kind: http, role: GET, name: /health}
paths:
  main: [read]
drift: []
FLOW
  git -C "$dir/project" add -f -- .graphhelm/journeys/runtime-health.journey.yaml
  # #1909: the confirm flows need a draft whose step runs a command, so its preview holds on
  # confirm_needed until the owner confirms. FIXTURE-ONLY, and only for those flows, so no other
  # flow's journey count changes. The commands print Node's version and then,
  # in a second edge, a line after a wait, on two paths: a run long enough to be polled while it
  # plays, shaped like keel-card-accepted (#1912).
  case "${GRAPHHELM_JOURNEY_FLOW:-}" in studio2-proof-confirm)
    # #2187: a cli act runs a script file inside the project, never inline code (`node -e`), so
    # the commands are three small scripts; a draft naming inline code is refused before it runs.
    mkdir -p "$dir/project/.graphhelm/fixtures/cli"
    printf "console.log('hello-fixture');\n" > "$dir/project/.graphhelm/fixtures/cli/print.js"
    printf "setTimeout(() => console.log('waited'), 4000);\n" > "$dir/project/.graphhelm/fixtures/cli/wait.js"
    printf "console.log(process.version);\n" > "$dir/project/.graphhelm/fixtures/cli/version.js"
    cat > "$dir/project/.graphhelm/journeys/cli-hello.journey.yaml" <<'FLOW'
schema: graphhelm.journey-flow/1
id: cli-hello
title: Print a fixed greeting
name: Print a fixed greeting
purpose: "The fixture's draft with one command step, which waits for the owner's confirmation."
status: draft
approved: null
base: http://127.0.0.1:5184
actors: [owner]
secrets: []
risks: []
screens:
  - id: printed
    title: Node printed the fixed greeting
    url: /
    state: success
    expect: [{role: exit, name: "0", because: the greeting command succeeds}, {role: stdout, name: hello-fixture, because: the command prints the fixed text hello-fixture}]
    scope: unknown
  - id: start
    title: A shell is ready
    url: /
    state: stable
    expect: [{role: exit, name: "0", because: the entry step is only where the commands start}]
    scope: unknown
  - id: waited
    title: Node printed after a wait
    url: /
    state: success
    expect: [{role: exit, name: "0", because: the wait command succeeds}, {role: stdout, name: waited, because: the command prints waited after its four-second wait}]
    scope: unknown
edges:
  - id: printed.wait
    from: printed
    to: waited
    why: A second command that waits keeps the run playing long enough to be watched.
    acts:
      - {kind: cli, role: exec, name: node .graphhelm/fixtures/cli/wait.js}
  - id: start.print
    from: start
    to: printed
    why: Node prints the fixed greeting once the owner confirms the command.
    acts:
      - {kind: cli, role: exec, name: node .graphhelm/fixtures/cli/print.js}
paths:
  main: [start.print, printed.wait]
  again: [start.print, printed.wait]
drift: []
FLOW
    # #2055: the reviewed main the Runtime is started with (--reviewed-remote, below). It holds
    # cli-hello byte for byte (the reviewed draft: its commands run unasked, #1911) and an OLDER
    # cli-edited (the project's copy differs: it waits for review and runs nothing).
    cat > "$dir/project/.graphhelm/journeys/cli-edited.journey.yaml" <<'FLOW'
schema: graphhelm.journey-flow/1
id: cli-edited
title: Print the Node banner
name: Print the Node banner
purpose: "The fixture's draft with one command step, edited since main reviewed it."
status: draft
approved: null
base: http://127.0.0.1:5184
actors: [owner]
secrets: []
risks: []
screens:
  - id: printed
    title: Node printed its version
    url: /
    state: success
    expect: [{role: exit, name: "0", because: node --version succeeds}, {role: stdout, name: v, because: Node prints its version starting with v}]
    scope: unknown
  - id: start
    title: A shell is ready
    url: /
    state: stable
    expect: [{role: exit, name: "0", because: the entry step is only where the commands start}]
    scope: unknown
edges:
  - id: start.print
    from: start
    to: printed
    why: Node prints its version when the draft runs.
    acts:
      - {kind: cli, role: exec, name: node .graphhelm/fixtures/cli/version.js}
paths:
  main: [start.print]
drift: []
FLOW
    git -C "$dir/project" add -f -- .graphhelm/journeys/cli-hello.journey.yaml .graphhelm/journeys/cli-edited.journey.yaml
    reviewed="$dir/reviewed-work"; rm -rf "$reviewed"
    git init -q -b main "$reviewed"
    mkdir -p "$reviewed/.graphhelm/journeys"
    cp "$dir/project/.graphhelm/journeys/cli-hello.journey.yaml" "$reviewed/.graphhelm/journeys/"
    # #2008: a command's script directory must equal main's too, or the run waits for review.
    mkdir -p "$reviewed/.graphhelm/fixtures"
    cp -R "$dir/project/.graphhelm/fixtures/cli" "$reviewed/.graphhelm/fixtures/"
    sed 's#^purpose: .*#purpose: "The fixture draft with one command step, as main reviewed it."#' "$dir/project/.graphhelm/journeys/cli-edited.journey.yaml" > "$reviewed/.graphhelm/journeys/cli-edited.journey.yaml"
    git -C "$reviewed" add -A
    git -C "$reviewed" -c user.email=demo@example.com -c user.name=demo commit -qm 'fixture: reviewed main'
    git -C "$reviewed" push -q "$reviewed_remote" main ;;
  esac
  # #1919: the Send to fix flows need a journey that fails: a draft reading this fixture's Runtime
  # health and expecting ok=false, which it never is. FIXTURE-ONLY, and only for those flows.
  case "${GRAPHHELM_JOURNEY_FLOW:-}" in studio2-proof-send-fix)
    cat > "$dir/project/.graphhelm/journeys/health-broken.journey.yaml" <<FLOW
schema: graphhelm.journey-flow/1
id: health-broken
title: A health check that always fails
name: Broken health check
purpose: "The fixture's failing draft: the Runtime answers ok=true, the flow expects ok=false."
status: draft
approved: null
base: http://127.0.0.1:$rport
actors: [owner]
secrets: []
risks: []
screens:
  - id: checked
    title: The health answer says not ok
    url: /health
    state: success
    expect: [{role: status, name: "200", because: the Runtime answers its health route with HTTP 200}, {role: json, name: ok=false, because: "deliberately wrong: the Runtime says ok=true, so this flow always fails"}]
    scope: unknown
  - id: start
    title: The Runtime answers its health check
    url: /health
    state: stable
    expect: [{role: status, name: "200", because: the Runtime answers its health route with HTTP 200}]
    scope: unknown
edges:
  - id: read
    from: start
    to: checked
    why: "The health check is read and judged against a wrong expectation, so the journey fails."
    acts:
      - {kind: http, role: GET, name: /health}
paths:
  main: [read]
drift: []
FLOW
    git -C "$dir/project" add -f -- .graphhelm/journeys/health-broken.journey.yaml ;;
  esac
  # #1953: the reload flow needs a run that is still playing after a fresh page opens: a draft
  # reading a FIXTURE-ONLY loopback server that answers every request after six seconds. Its pid
  # is recorded, so down stops it. Only for that flow, so no other flow's journey count changes.
  if [ "${GRAPHHELM_JOURNEY_FLOW:-}" = studio2-proof-run-reload ]; then
    rm -f "$dir/.graphhelm/slow.port"
    nohup node -e '
      const fs = require("fs"); const file = process.argv[1];
      const server = require("http").createServer((_, res) => setTimeout(() => { res.setHeader("content-type", "application/json"); res.end("{\"ok\":true}"); }, 6000));
      server.listen(0, "127.0.0.1", () => fs.writeFileSync(file, String(server.address().port)));
      setTimeout(() => process.exit(0), 3600000);
    ' "$dir/.graphhelm/slow.port" > /dev/null 2>&1 &
    echo "slow-server $! $(cat /proc/$!/winpid 2> /dev/null)" >> "$pids"
    for _ in $(seq 1 50); do [ -s "$dir/.graphhelm/slow.port" ] && break; sleep 0.2; done
    slow=$(cat "$dir/.graphhelm/slow.port" 2> /dev/null || true)
    [[ "$slow" =~ ^[0-9]+$ ]] || { echo 'fixture: the slow server did not start' >&2; exit 1; }
    cat > "$dir/project/.graphhelm/journeys/health-slow.journey.yaml" <<FLOW
schema: graphhelm.journey-flow/1
id: health-slow
title: Read a slow health check
name: Read a slow health check
purpose: "The fixture's draft whose run plays for several seconds: its server answers after a wait."
status: draft
approved: null
base: http://127.0.0.1:$slow
actors: [owner]
secrets: []
risks: []
screens:
  - id: checked
    title: The slow server answered ok
    url: /
    state: success
    expect: [{role: status, name: "200", because: the slow server answers every GET with HTTP 200 after its wait}, {role: json, name: ok=true, because: the slow server always answers ok}]
    scope: unknown
  - id: start
    title: The slow server answers
    url: /
    state: stable
    expect: [{role: status, name: "200", because: the slow server answers every GET with HTTP 200 after its wait}]
    scope: unknown
edges:
  - id: read
    from: start
    to: checked
    why: "Reading the slow server takes several seconds, so the run can be seen while it plays."
    acts:
      - {kind: http, role: GET, name: /}
paths:
  main: [read]
drift: []
FLOW
    git -C "$dir/project" add -f -- .graphhelm/journeys/health-slow.journey.yaml
  fi
  # #2869: studio2-proof-run-progress needs a browser run whose second step is still playing after
  # its first step has its frame and mark: a draft reading a FIXTURE-ONLY loopback page that shows its
  # "Open report" button 12 seconds after it loads. Step 1 (the page opened) is done at once; step 2
  # (the button) waits on the page's own clock, not on the flow. Only for that flow, so no other
  # flow's journey count changes. Its pid is recorded, so down stops it.
  if [ "${GRAPHHELM_JOURNEY_FLOW:-}" = studio2-proof-run-progress ]; then
    rm -f "$dir/.graphhelm/report.port"
    nohup node -e '
      const fs = require("fs"); const file = process.argv[1];
      const page = "<!doctype html><html lang=en><head><meta charset=utf-8><meta name=viewport content=\"width=device-width,initial-scale=1\"><title>Weekly report</title></head><body><h1>Weekly report</h1><p>Preparing the report.</p><script>setTimeout(function () { var b = document.createElement(\"button\"); b.textContent = \"Open report\"; document.body.appendChild(b); }, 12000);</script></body></html>";
      const server = require("http").createServer((_, res) => { res.setHeader("content-type", "text/html; charset=utf-8"); res.end(page); });
      server.listen(0, "127.0.0.1", () => fs.writeFileSync(file, String(server.address().port)));
      setTimeout(() => process.exit(0), 3600000);
    ' "$dir/.graphhelm/report.port" > /dev/null 2>&1 &
    echo "report-server $! $(cat /proc/$!/winpid 2> /dev/null)" >> "$pids"
    for _ in $(seq 1 50); do [ -s "$dir/.graphhelm/report.port" ] && break; sleep 0.2; done
    report=$(cat "$dir/.graphhelm/report.port" 2> /dev/null || true)
    [[ "$report" =~ ^[0-9]+$ ]] || { echo 'fixture: the report server did not start' >&2; exit 1; }
    cat > "$dir/project/.graphhelm/journeys/report-slow.journey.yaml" <<FLOW
schema: graphhelm.journey-flow/1
id: report-slow
title: Open the weekly report
name: Open the weekly report
purpose: "The fixture's browser draft with two steps whose second one plays for several seconds: its page shows the report button after a wait."
status: draft
approved: null
base: http://127.0.0.1:$report
actors: [owner]
secrets: []
risks: []
viewports: [web]
screens:
  - id: opened
    title: The report page is open
    url: /
    state: stable
    expect: [{role: heading, name: Weekly report, because: the page names the report the owner opened}]
    scope: unknown
  - id: ready
    title: The report button is there
    url: /
    state: success
    expect: [{role: button, name: Open report, because: the page offers the report only after its own wait}]
    scope: unknown
edges:
  - id: wait
    from: opened
    to: ready
    why: The report button appears after the page's own wait, so this step plays for several seconds.
    acts:
      - {kind: wait_for, role: button, name: Open report}
paths:
  main: [wait]
drift: []
FLOW
    "$bin" --json journey compile report-slow --fmt --include-draft --project "$dir/project" > /dev/null 2>&1 || true
    git -C "$dir/project" add -f -- .graphhelm/journeys/report-slow.journey.yaml .graphhelm/journeys/report-slow.json
  fi
  # #3167: approving a journey needs two challenges from different sessions and one sabotage run that
  # turned it red. Only the fixture that presses Approve seeds them. A sabotage needs an isolated app
  # it can break from a tracked file, so that fixture declares one: health_app.sh, which forwards
  # /health to the URL in health/upstream. Every other fixture's runtime-health reads the Runtime.
  approve=0
  case "${GRAPHHELM_JOURNEY_FLOW:-}" in studio2-proof-approve) approve=1 ;; esac
  if [ "$approve" = 1 ]; then
    mkdir -p "$dir/project/health"
    cp "$(dirname "$0")/health_app.sh" "$(dirname "$0")/health_app.mjs" "$dir/project/health/"
    printf '* text eol=lf\n' > "$dir/project/health/.gitattributes"
    # The sabotage run links the installed observer packages into its worktree; unignored, they
    # read as source files behind a link and the run refuses.
    printf '\nnode_modules/\n' >> "$dir/project/.gitignore"
    git -C "$dir/project" add -f -- .gitignore
    printf 'http://127.0.0.1:%s/health\n' "$rport" > "$dir/project/health/upstream"
    printf '{"schema":"graphhelm-journey-fixture/1","script":"health/health_app.sh","isolated":true}\n' \
      > "$dir/project/.graphhelm/journey-fixture.json"
    git -C "$dir/project" add -f -- health .graphhelm/journey-fixture.json
  fi
  git -C "$dir/project" -c user.email=demo@example.com -c user.name=demo commit -qm 'fixture: observer seed flow'
  # #1901: the Studio opens a project's team run by itself, so a project with no run at all needs a
  # fixture that starts none: GRAPHHELM_FIXTURE_EMPTY=1, or the studio2-no-run flow, skips both the
  # observer preview (its runner records into a run of its own) and the seeded demo run.
  empty=0
  if [ "${GRAPHHELM_FIXTURE_EMPTY:-}" = 1 ] || [ "${GRAPHHELM_JOURNEY_FLOW:-}" = studio2-no-run ]; then empty=1; fi
  # The seed preview records a second run (graphhelm-owner), and with two runs the Studio's Graph shows
  # "all runs" instead of the demo run. studio2-open and studio2-two-projects look at Graph with no run
  # named and need the demo run alone, so they get no seed preview (they read no recorded run).
  seedpreview=1
  case "${GRAPHHELM_JOURNEY_FLOW:-}" in studio2-open|studio2-two-projects) seedpreview=0 ;; esac
  if [ "$empty" = 0 ] && [ "$seedpreview" = 1 ]; then
  # The seed flow reads the Runtime (its own `base`), not the Studio, which is not started yet:
  # the Studio override would end this run watch.app_down and leave Proof with no recorded run.
  env -u GRAPHHELM_FIXTURE_BASE "$bin" --json journey preview runtime-health --force --project "$dir/project"     > "$dir/.graphhelm/observer-preview.out" 2>&1 || true
  for _ in $(seq 1 60); do
    "$bin" --json journey preview runtime-health --read --project "$dir/project"       > "$dir/.graphhelm/observer-preview.out" 2>&1 || true
    grep -q '"state":"running"' "$dir/.graphhelm/observer-preview.out" || break
    sleep 1
  done
  grep -q '"recorded":true' "$dir/.graphhelm/observer-preview.out"     || echo "fixture: the observer preview did not record (see $dir/.graphhelm/observer-preview.out)" >&2
  fi
  # #3167: the records Approve needs, made with the same commands an agent runs. The sabotage sends
  # the app's health read to a route that is not there, so the journey must turn red.
  if [ "$approve" = 1 ]; then
    for by in fixture-qa-one fixture-qa-two; do
      "$bin" --json journey challenge runtime-health --by "$by" --outcome held --project "$dir/project" \
        --attacked 'whether the status, ok and command expectations would pass on a wrong answer' \
        > "$dir/.graphhelm/challenge-$by.out" 2>&1 \
        || { echo "fixture: the challenge by $by was refused (see $dir/.graphhelm/challenge-$by.out)" >&2; exit 1; }
    done
    printf 'http://127.0.0.1:%s/not-health\n' "$rport" > "$dir/project/health/upstream"
    git -C "$dir/project" diff -- health/upstream > "$dir/.graphhelm/health-break.patch"
    git -C "$dir/project" checkout -q -- health/upstream
    env -u GRAPHHELM_FIXTURE_BASE "$bin" --json keel test sabotage --repo "$dir/project" --journey runtime-health \
      --patch "$dir/.graphhelm/health-break.patch" > "$dir/.graphhelm/sabotage.out" 2>&1 \
      || { echo "fixture: the sabotage did not turn runtime-health red (see $dir/.graphhelm/sabotage.out)" >&2; exit 1; }
  fi
  # studio2-proof-run-tools (#2839) calls the Run page tool for the same studio-home and gets the same fixture.
  # studio2-proof-run presses Run on studio-home, a short browser draft of this fixture's Studio,
  # never on itself: a run of studio2-proof-run would press Run on the run that is playing it and
  # never finish. The observer is warm (the preview above set it up), so the run says "Preparing
  # the browser" until its first screen, not while installing: an install downloads Chromium and
  # outlasts every wait a flow can make.
  if [ "${GRAPHHELM_JOURNEY_FLOW:-}" = studio2-proof-run ] || [ "${GRAPHHELM_JOURNEY_FLOW:-}" = studio2-proof-run-tools ]; then
    cat > "$dir/project/.graphhelm/journeys/studio-home.journey.yaml" <<FLOW
schema: graphhelm.journey-flow/1
id: studio-home
title: Open the Studio and its Lanes
purpose: The fixture's Studio opens on its project and switches to Lanes.
status: draft
approved: null
base: http://127.0.0.1:$sport
actors: [owner]
secrets: []
risks: []
screens:
  - id: home
    title: The Studio opens on the project
    url: /
    ignoreQuery: [session, project, run, view]
    state: stable
    expect: [{role: tab, name: Lanes, because: the Studio offers its three views as tabs}]
    scope: unknown
  - id: lanes
    title: The Lanes view is open
    url: /
    ignoreQuery: [session, project, run, view]
    state: success
    expect: [{role: region, name: Lanes, because: the Lanes tab opens the lanes board}]
    scope: unknown
edges:
  - id: open
    from: home
    to: lanes
    why: The Lanes tab opens the lanes board.
    acts:
      - {kind: activate, role: tab, name: Lanes}
paths:
  main: [open]
drift: []
FLOW
    "$bin" --json journey compile studio-home --fmt --include-draft --project "$dir/project" > /dev/null 2>&1 || true
    git -C "$dir/project" add -f -- .graphhelm/journeys
    git -C "$dir/project" -c user.email=demo@example.com -c user.name=demo commit -qm 'fixture: studio-home' || true
  fi
  for pid in $(fixture_listeners record "$rport"); do
    if [ -r /proc/$$/winpid ]; then echo "serve-listener 0 $pid"; else echo "serve-listener $pid"; fi >> "$pids"
  done
  # The seeded run: the manual-override example, one blocked node, one ready node.
  if [ "$empty" = 0 ] && ! grep -q '"executionId":"demo"' "$dir/.graphhelm/seed.json" 2>/dev/null; then
    echo '{"nodeOutcomes":{"implementation":"failure"}}' > "$dir/.graphhelm/fixtures.json"
    "$bin" --json execution start --file "$repo/examples/graphs/manual-override-deploy.yaml" \
      --events "$rt/events" --fixtures "$dir/.graphhelm/fixtures.json" --mode supervised --execution demo \
      > "$dir/.graphhelm/seed.json"
    printf '%s\n' '{"version":1,"summary":"Release notes ready for review.","reason":"Fixture document for the owner to edit.","documents":[{"path":"docs/RELEASE_NOTES.md","title":"Release notes","kind":"file","action":"created"}]}' > "$dir/.graphhelm/delivery.json"
    "$bin" --json execution delivery --events "$rt/events" --execution demo --node deploy \
      --delivery "$dir/.graphhelm/delivery.json" --project-directory "$dir/project" \
      --keyring "$rt/keyring" --key-id studio > "$dir/.graphhelm/delivery.out"
    # #2076: demo is the project's team run, named the way a real project names it (#1901). Without
    # it the Studio opens the most recently active run, and every preview's record moves that to
    # graphhelm-owner, so studio2-open passed once and then opened the wrong run.
    printf '%s\n' '{"executionId":"demo"}' > "$rt/team.json"
    # One unanswered question from the bot `planner` to the owner (studio-answer-question).
    token=$(head -1 "$rt/events.token"); id=$(node -e 'console.log(require("crypto").randomUUID())')
    now=$(date -u +%Y-%m-%dT%H:%M:%SZ)
    printf '{"signal":{"id":"planner-question-%s","source":{"type":"tool","id":"planner"},"type":"operator_note","severity":"low","description":"Should the deploy go to staging first, or straight to production?","recommendations":["Staging first","Straight to production"],"evidence":["demo"],"emittedAt":"%s","to":"studio-operator"}}' "$id" "$now" > "$dir/.graphhelm/question.json"
    seed_post question -X POST "http://127.0.0.1:$rport/v1/executions/demo/signal" -H "Authorization: Bearer $token" \
      -H "Content-Type: application/json" -H "Idempotency-Key: $id" -H "X-GraphHelm-Actor: planner" -H "X-GraphHelm-Actor-Type: agent" \
      --data-binary @"$dir/.graphhelm/question.json" > "$dir/.graphhelm/question.out"
    # #1041: one Keel card from the node `deploy` (studio-keel-card). Its evidence is the promise,
    # each scope path and the proof command, in that order (docs/keel/RECORDS.md).
    cid=$(node -e 'console.log(require("crypto").randomUUID())')
    printf '{"signal":{"id":"deploy-card-%s","source":{"type":"node","id":"deploy"},"type":"keel.card","severity":"low","description":"Keel card: the deploy goes to staging first.","evidence":["The release reaches staging before production","deploy/staging.yaml","deploy/production.yaml","graphhelm journey preview studio-deploy"],"emittedAt":"%s"}}' "$cid" "$now" > "$dir/.graphhelm/card.json"
    seed_post card -X POST "http://127.0.0.1:$rport/v1/executions/demo/signal" -H "Authorization: Bearer $token"       -H "Content-Type: application/json" -H "Idempotency-Key: $cid" -H "X-GraphHelm-Actor: planner" -H "X-GraphHelm-Actor-Type: agent"       --data-binary @"$dir/.graphhelm/card.json" > "$dir/.graphhelm/card.out"
    # #585: studio-handover shows "While you were away" after 20+ events since the owner was last
    # here; the flow sets that last-seen time in the browser, these are the events after it.
    for n in $(seq 1 22); do
      nid=$(node -e 'console.log(require("crypto").randomUUID())')
      printf '{"signal":{"id":"planner-progress-%s","source":{"type":"tool","id":"planner"},"type":"operator_note","severity":"low","description":"Progress note %s while you were away.","evidence":["demo"],"emittedAt":"%s"}}' "$nid" "$n" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" > "$dir/.graphhelm/note.json"
      curl -sf --max-time 10 -X POST "http://127.0.0.1:$rport/v1/executions/demo/signal" -H "Authorization: Bearer $token" \
        -H "Content-Type: application/json" -H "Idempotency-Key: $nid" -H "X-GraphHelm-Actor: planner" -H "X-GraphHelm-Actor-Type: agent" \
        --data-binary @"$dir/.graphhelm/note.json" > /dev/null
    done
    # #1712: one shipped line in the same gap, so the details' "Cited evidence" link cites a record
    # read from the event tail itself. Without it the only citation was the open question, which
    # the Studio loads from a separate, slower source, and the link appeared or not by load.
    sid=$(node -e 'console.log(require("crypto").randomUUID())')
    printf '{"signal":{"id":"planner-shipped-%s","source":{"type":"tool","id":"planner"},"type":"agent_task_completed","severity":"low","description":"Fixture task finished while you were away.","evidence":["demo"],"emittedAt":"%s"}}' "$sid" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" > "$dir/.graphhelm/shipped.json"
    curl -sf --max-time 10 -X POST "http://127.0.0.1:$rport/v1/executions/demo/signal" -H "Authorization: Bearer $token"       -H "Content-Type: application/json" -H "Idempotency-Key: $sid" -H "X-GraphHelm-Actor: planner" -H "X-GraphHelm-Actor-Type: agent"       --data-binary @"$dir/.graphhelm/shipped.json" > /dev/null || echo "fixture: the shipped seed was refused" >&2
  fi
  flow=${GRAPHHELM_JOURNEY_FLOW:-}
  # #1808: studio2-lanes-needs-action's quiet lanes are recorded first; `fresh` below waits for
  # them to turn silent (one minute: the budget this Runtime was started with) before the fixture reports up.
  if [ "$flow" = studio2-lanes-needs-action ]; then
    node "$repo/tools/studio-journey-fixture/seed_needs.mjs" silent "$dir" "http://127.0.0.1:$rport" "$rt/events.token"
  fi
  # #1808: the Graph flows read a request's issues and PRs; the old studio-work-graph seed serves them.
  # #1901: studio2-lanes-board reads the same request in its WHAT I ASKED column.
  if [ "$flow" = studio2-graph-requests ] || [ "$flow" = studio2-graph-review-screen ] || [ "$flow" = studio2-lanes-board ]; then
    # #721 task records use the existing planner actor, so these rows do not create fake agents.
    # Every refusal stops the seed; the fixture token's permissions are never widened.
    node - "$dir" "$now" "http://127.0.0.1:$rport" "$rt/events.token" "$(cd "$repo" && { pwd -W 2>/dev/null || pwd; })" <<'NODE'
const fs = require('fs');
const [dir, at, runtimeUrl, tokenFile, repoDir] = process.argv.slice(2);
const runtime = new URL(runtimeUrl);
if (runtime.protocol !== 'http:' || runtime.hostname !== '127.0.0.1' || !runtime.port || runtime.port === '8793' || runtime.pathname !== '/') {
  throw new Error('fixture: unsafe Runtime URL');
}
const common = { schema: 'graphhelm-task-event-v1', revision: 1, at };
// #2076: the review modal compares the issue's journey's own kept run, and a preview of
// studio2-graph-review-screen replaces its own run while it plays, so that flow reviews
// studio2-open's seeded run instead of its own.
const flowId = process.env.GRAPHHELM_JOURNEY_FLOW || 'studio2-graph-requests';
const journey = [flowId === 'studio2-graph-review-screen' ? 'studio2-open' : flowId];
const records = [
  ['merged-claimed', 'task.claimed', { taskId: 'issue-721-merged', issue: 721, lane: 'planner', branch: 'issue-721-merged-fixture', journeys: journey, title: 'Merged fixture row' }],
  ['merged-pr', 'task.pr_opened', { taskId: 'issue-721-merged', pr: 722, lane: 'planner', headSha: '722abcde', journeys: journey, title: 'Merged fixture row' }],
  ['merged-review', 'task.review_verdict', { taskId: 'issue-721-merged', pr: 722, headSha: '722abcde', reviewer: 'planner', verdict: 'APPROVE', commentUrl: 'https://github.com/stabem/GraphHelm/pull/722#review' }],
  ['merged-done', 'task.merged', { taskId: 'issue-721-merged', pr: 722, mergeSha: '722fedcb', closes: [], merger: 'planner' }],
  // The open slice is recorded last: an issue's Now reads its newest slice that has a PR (#1839).
  ['open-claimed', 'task.claimed', { taskId: 'issue-721-open', issue: 721, lane: 'planner', branch: 'issue-721-open-fixture', journeys: journey, title: 'Observe issue graph and work kanban' }],
  ['open-planned', 'task.planned', { taskId: 'issue-721-open', lane: 'planner', classes: ['user_visible'], reviews: 1, proof: 'journey', critic: { mode: 'none', passScore: 7, maxRounds: 1 }, summary: 'Fixture plan' }],
  ['open-pr', 'task.pr_opened', { taskId: 'issue-721-open', pr: 721, lane: 'planner', headSha: '721abcde', journeys: journey, title: 'Observe issue graph and work kanban' }],
  // #1808: the Graph draws owner requests (#1792); one request linked to the fixture issue.
  ['request', 'task.request_recorded', { taskId: 'request-fixture', requestId: 'fixture', ask: 'Show the work graph for the fixture run', recordedBy: 'planner' }],
  ['request-link', 'task.request_linked', { taskId: 'request-fixture', requestId: 'fixture', issue: 721, linkedBy: 'planner' }],
];
// #1947: a request with no issue yet sits beside the one-issue request: its YOU ASKED card (chip,
// bar, legend) is taller than its row would be, and must not overlap the next request.
if (journey[0] === 'studio2-graph-requests') {
  records.push(['request-empty', 'task.request_recorded', { taskId: 'request-empty', requestId: 'empty', ask: 'Prove a regression test for the fixture run', recordedBy: 'planner' }]);
}
// #1808: the review's Now is the PR head's captured frame (#1839); one for the first screen the
// modal opens on, the first screen of studio2-open (screens are listed by id).
if (flowId === 'studio2-graph-review-screen') {
  // #2085/#2108: the same frame Before shows, so the modal compares one screen before and now.
  // A tiny one stops the seed. The screen is the first one of studio2-open, read from the flow, so
  // a screen renamed there cannot leave the review modal without its Now frame again.
  const opened = fs.readFileSync(`${repoDir}/.graphhelm/journeys/studio2-open.journey.yaml`, 'utf8').replace(/\r\n/g, '\n');
  const first = /\nscreens:\n  - id: ([A-Za-z0-9][A-Za-z0-9._-]*)\n/.exec(opened);
  if (first === null) throw new Error('fixture: studio2-open names no first screen');
  const bytes = fs.readFileSync(`${repoDir}/tools/studio-journey-fixture/frames/now.png`);
  if (bytes.toString('latin1', 1, 4) !== 'PNG' || bytes.readUInt32BE(16) < 1280 || bytes.readUInt32BE(20) < 800 || bytes.length < 4096) {
    throw new Error('fixture: frames/now.png is not a real captured frame');
  }
  const png = bytes.toString('base64');
  records.push(['now-frames', 'task.journey_frames', { taskId: 'issue-721-open', pr: 721, headSha: '721abcde', journey: journey[0],
    result: 'pass', ranAt: at, screens: [first[1]], lane: 'planner' }, [{ mediaType: 'image/png', base64: png }]]);
}
const token = fs.readFileSync(tokenFile, 'utf8').trim();
(async () => {
  for (const [id, type, fields, attachments] of records) {
    const document = { ...common, ...fields };
    const signal = { id: `fixture-721-${id}`, type, source: { type: 'user', id: 'planner' }, severity: 'low',
      emittedAt: at, evidence: ['demo'], description: JSON.stringify(document) };
    const response = await fetch(new URL('/v1/executions/demo/signal', runtime), {
      method: 'POST', headers: { Authorization: `Bearer ${token}`, 'Content-Type': 'application/json',
        'Idempotency-Key': `fixture-721-${id}`, 'X-GraphHelm-Actor': 'planner', 'X-GraphHelm-Actor-Type': 'agent' },
      body: JSON.stringify(attachments ? { signal, attachments } : { signal }), signal: AbortSignal.timeout(10000),
    });
    const result = await response.json();
    fs.writeFileSync(`${dir}/.graphhelm/task-${id}.out`, JSON.stringify(result));
    if (!response.ok || result.ok !== true) throw new Error(`task seed refused: ${id}`);
  }
})().catch(() => { console.error('fixture: task record refused; stop without widening permissions'); process.exit(1); });
NODE
  fi
  # #1808: the Proof compare and the review's Before read a finished run of the
  # flow kept in the project; seed_run.mjs writes one (current + one earlier), bound to the flow's
  # digest and commit as the preview route reports them.
  # #2076: the review flow's issue names studio2-open (above), so that is the run it compares.
  # studio2-proof-compare reads the seeded run of runtime-health, never its own: previewing the flow
  # replaces its own run, so it would compare against the run that is playing it.
  seeded=; case "$flow" in studio2-graph-review-screen) seeded=studio2-open ;; studio2-proof-compare) seeded=runtime-health ;; esac
  if [ -n "$seeded" ]; then
    "$bin" --json journey preview "$seeded" --project "$dir/project" --read > "$dir/.graphhelm/preview-key.json" 2>/dev/null || true
    key=$(node -e 'const d=JSON.parse(require("fs").readFileSync(process.argv[1],"utf8")).data||{}; if(d.digest&&d.commit) console.log(d.digest+" "+d.commit)' "$dir/.graphhelm/preview-key.json")
    [ -n "$key" ] || { echo "fixture: no preview key for $seeded" >&2; exit 1; }
    # studio2-proof-compare needs Before to differ from Now, so Changes has a region to highlight.
    differs=; [ "$flow" = studio2-proof-compare ] && differs=--earlier-differs
    node "$repo/tools/studio-journey-fixture/seed_run.mjs" "$dir/project" "$seeded" $key $differs > /dev/null
  fi
  # #1956: studio2-proof-stale needs a journey edited after its run: its run is seeded under the
  # flow's key, then the flow's purpose is edited and committed, so its digest moves and the
  # preview read answers `none` while that run stays the last one. #2077: that journey is a
  # FIXTURE-ONLY copy of runtime-health, never studio2-proof-stale itself: previewing the flow
  # records a run of it, which would replace the stale run the flow looks at.
  if [ "$flow" = studio2-proof-stale ]; then
    stale=health-edited; f="$dir/project/.graphhelm/journeys/$stale.journey.yaml"
    sed -e 's#^id: runtime-health$#id: health-edited#' -e 's#^title: Read the Runtime health$#title: Read the health edited after its run#' \
      -e 's#^purpose: The fixture.s Runtime answers its health check\.$#purpose: The fixture copy of the health check whose flow is edited after its recorded run.#' \
      "$dir/project/.graphhelm/journeys/runtime-health.journey.yaml" > "$f"
    git -C "$dir/project" add -f -- ".graphhelm/journeys/$stale.journey.yaml"
    git -C "$dir/project" -c user.email=demo@example.com -c user.name=demo commit -qm 'fixture: the journey to edit after its run'
    "$bin" --json journey preview "$stale" --project "$dir/project" --read > "$dir/.graphhelm/preview-key.json" 2>/dev/null || true
    key=$(node -e 'const d=JSON.parse(require("fs").readFileSync(process.argv[1],"utf8")).data||{}; if(d.digest&&d.commit) console.log(d.digest+" "+d.commit)' "$dir/.graphhelm/preview-key.json")
    [ -n "$key" ] || { echo "fixture: no preview key for $stale" >&2; exit 1; }
    node "$repo/tools/studio-journey-fixture/seed_run.mjs" "$dir/project" "$stale" $key > /dev/null
    sed 's#^purpose: The fixture copy#purpose: Edited after its run. The fixture copy#' "$f" > "$f.tmp" && mv "$f.tmp" "$f"
    git -C "$dir/project" add -f -- ".graphhelm/journeys/$stale.journey.yaml"
    git -C "$dir/project" -c user.email=demo@example.com -c user.name=demo commit -qm 'fixture: edit the flow after its run'
    "$bin" --json journey preview "$stale" --project "$dir/project" --read > "$dir/.graphhelm/preview-key.json" 2>/dev/null || true
    grep -q '"state":"none"' "$dir/.graphhelm/preview-key.json" || { echo "fixture: $stale still reads its run after the edit" >&2; exit 1; }
  fi
  # #137: the async Runtime driver records delegation; no model executor is wired. No studio2 flow
  # reads it yet; kept for a lanes flow that names a delegated worker.
  if [ "$flow" = studio-delegation-label ]; then
    node - "$repo" "$dir" <<'NODE'
const fs = require('fs');
const [repo, dir] = process.argv.slice(2);
let graph = fs.readFileSync(`${repo}/examples/graphs/manual-override-deploy.yaml`, 'utf8').replace(/\r\n/g, '\n');
graph = graph.replace(/exec_override_graph_v13/g, 'routing-fixture-v1')
  .replace('executionId: exec_override', 'executionId: routing-fixture')
  .replace('version: 13', 'version: 1').replace(/^  basedOn:.*\n/m, '')
  .replace(/implementation/g, 'routed-worker-137')
  .replace('      type: agent', '      delegation: {kind: implementer}\n      type: agent')
  .replace(/      name: .*\n/, '      name: Routed worker\n')
  // A deploy node selects the legacy synchronous driver, which does not record delegation.
  .replace(/    deploy:\n[\s\S]*?  budgets:/, '  edges: []\n  budgets:')
  .replace('      - deploy', '      - routed-worker-137');
fs.writeFileSync(`${dir}/.graphhelm/routing-graph.yaml`, graph);
NODE
    printf '%s\n' '{"nodeOutcomes":{"routed-worker-137":"failure"}}' > "$dir/.graphhelm/routing-fixtures.json"
    node - "$dir" "$rport" <<'NODE'
const fs = require('fs');
const path = require('path');
const [dir, port] = process.argv.slice(2);
const token = fs.readFileSync(`${dir}/project/.graphhelm/events.token`, 'utf8').trim();
fetch(`http://127.0.0.1:${port}/v1/executions/routing-fixture/start`, {
  method: 'POST',
  headers: { Authorization: `Bearer ${token}`, 'Content-Type': 'application/json',
    'Idempotency-Key': 'routing-fixture-start', 'X-GraphHelm-Actor': 'studio-operator', 'X-GraphHelm-Actor-Type': 'owner' },
  body: JSON.stringify({ file: path.resolve(dir, '.graphhelm/routing-graph.yaml'),
    fixtures: path.resolve(dir, '.graphhelm/routing-fixtures.json'), mode: 'supervised' }),
  signal: AbortSignal.timeout(30000),
}).then(async response => {
  const result = await response.json();
  fs.writeFileSync(`${dir}/.graphhelm/routing-seed.json`, JSON.stringify(result));
  if (!response.ok || result.ok !== true) throw new Error('delegation fixture start refused');
}).catch(() => { console.error('fixture: delegation seed failed'); process.exitCode = 1; });
NODE
  fi
  # #1556 studio-lanes-board: one lane at a working step, holding the build slot. The task records
  # are signed by the existing planner actor, like studio-work-graph's. The slot holder is a real
  # `workspace slot` running a real `cargo build` of a one-file crate whose build script waits
  # while `slot.hold` exists; `down` removes it and ends the tree, so nothing is faked.
  # studio2-lanes-reply: the asking planner holds this same open slice, so answering its question
  # moves it from Blocked to Implement; a lane holding nothing leaves the board once it asks
  # nothing (#1986), which is not what that flow shows. It needs no slot holder.
  # studio2-proof-send-fix: a free live lane, so the Hand off item names it and can be pressed. A
  # lane is free when it owes nothing and recorded something lately: `helper` claims a slice and
  # releases it, so it holds nothing and is not finished (no merged slice).
  if [ "$flow" = studio2-proof-send-fix ]; then
    node - "$dir" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "http://127.0.0.1:$rport" "$rt/events.token" <<'NODE'
const fs = require('fs');
const [dir, at, runtimeUrl, tokenFile] = process.argv.slice(2);
const runtime = new URL(runtimeUrl);
if (runtime.protocol !== 'http:' || runtime.hostname !== '127.0.0.1' || !runtime.port || runtime.port === '8793' || runtime.pathname !== '/') {
  throw new Error('fixture: unsafe Runtime URL');
}
const token = fs.readFileSync(tokenFile, 'utf8').trim();
const post = async (id, type, fields) => {
  const signal = { id: `fixture-free-${id}`, type, source: { type: 'user', id: 'helper' }, severity: 'low', emittedAt: at,
    evidence: ['demo'], description: JSON.stringify({ schema: 'graphhelm-task-event-v1', revision: 1, at, ...fields }) };
  const response = await fetch(new URL('/v1/executions/demo/signal', runtime), {
    method: 'POST', headers: { Authorization: `Bearer ${token}`, 'Content-Type': 'application/json',
      'Idempotency-Key': `fixture-free-${id}`, 'X-GraphHelm-Actor': 'helper', 'X-GraphHelm-Actor-Type': 'agent' },
    body: JSON.stringify({ signal }), signal: AbortSignal.timeout(10000),
  });
  const result = await response.json();
  fs.writeFileSync(`${dir}/.graphhelm/free-${id}.out`, JSON.stringify(result));
  if (!response.ok || result.ok !== true) throw new Error(`free lane seed refused: ${id}`);
  return result;
};
(async () => {
  await post('claimed', 'task.claimed', { taskId: 'issue-1559-free', issue: 1559, lane: 'helper', branch: 'issue-1559-free-fixture', journeys: [], title: 'Free lane' });
  // A release names its claim's event sequence: read it from the run's journal.
  let after = 0, claim = null;
  for (;;) {
    const response = await fetch(new URL(`/v1/executions/demo/events?after=${after}&limit=512`, runtime), {
      headers: { Authorization: `Bearer ${token}`, 'X-GraphHelm-Actor': 'helper', 'X-GraphHelm-Actor-Type': 'agent' }, signal: AbortSignal.timeout(10000) });
    const page = await response.json();
    const events = (page.data ?? page).events ?? [];
    for (const event of events) {
      if (event.kind?.type === 'signal_recorded' && event.kind?.data?.kind === 'task.claimed' && event.actor?.id === 'helper') claim = event.sequence;
    }
    if (events.length === 0) break;
    after = events[events.length - 1].sequence;
  }
  if (claim === null) throw new Error('no claim sequence');
  await post('released', 'task.released', { taskId: 'issue-1559-free', lane: 'helper', claimSequence: claim, reason: 'Fixture: the lane finished and holds nothing.' });
})().catch(() => { console.error('fixture: free lane seed refused'); process.exit(1); });
NODE
  fi
  if [ "$flow" = studio2-lanes-board ] || [ "$flow" = studio2-lanes-control ] || [ "$flow" = studio2-lanes-reply ]; then
    node - "$dir" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "http://127.0.0.1:$rport" "$rt/events.token" <<'NODE'
const fs = require('fs');
const [dir, at, runtimeUrl, tokenFile] = process.argv.slice(2);
const runtime = new URL(runtimeUrl);
if (runtime.protocol !== 'http:' || runtime.hostname !== '127.0.0.1' || !runtime.port || runtime.port === '8793' || runtime.pathname !== '/') {
  throw new Error('fixture: unsafe Runtime URL');
}
const common = { schema: 'graphhelm-task-event-v1', revision: 1, at };
const records = [
  ['lanes-claimed', 'task.claimed', { taskId: 'issue-1556-lanes', issue: 1556, lane: 'planner', branch: 'issue-1556-lanes-fixture', journeys: ['studio2-lanes-board'], title: 'Show what each lane is doing' }],
  ['lanes-planned', 'task.planned', { taskId: 'issue-1556-lanes', lane: 'planner', classes: ['user_visible'], reviews: 1, proof: 'journey', critic: { mode: 'none', passScore: 7, maxRounds: 1 }, summary: 'Fixture plan' }],
];
// #1808: Reassign hands the slice to another lane, so studio2-lanes-control gets more lanes.
if (process.env.GRAPHHELM_JOURNEY_FLOW === 'studio2-lanes-control') {
  records.push(['helper-claimed', 'task.claimed', { taskId: 'issue-1557-helper', issue: 1557, lane: 'helper', branch: 'issue-1557-helper-fixture', journeys: [], title: 'Take over a slice' }]);
  // Each viewport stops the lane it shows; a third lane keeps one to reassign to at the second.
  records.push(['spare-claimed', 'task.claimed', { taskId: 'issue-1558-spare', issue: 1558, lane: 'spare', branch: 'issue-1558-spare-fixture', journeys: [], title: 'Spare lane' }]);
}
const token = fs.readFileSync(tokenFile, 'utf8').trim();
(async () => {
  for (const [id, type, fields, attachments] of records) {
    const actor = fields.lane ?? 'planner';
    const signal = { id: `fixture-1556-${id}`, type, source: { type: 'user', id: actor }, severity: 'low',
      emittedAt: at, evidence: ['demo'], description: JSON.stringify({ ...common, ...fields }) };
    const response = await fetch(new URL('/v1/executions/demo/signal', runtime), {
      method: 'POST', headers: { Authorization: `Bearer ${token}`, 'Content-Type': 'application/json',
        'Idempotency-Key': `fixture-1556-${id}`, 'X-GraphHelm-Actor': actor, 'X-GraphHelm-Actor-Type': 'agent' },
      body: JSON.stringify(attachments ? { signal, attachments } : { signal }), signal: AbortSignal.timeout(10000),
    });
    const result = await response.json();
    fs.writeFileSync(`${dir}/.graphhelm/task-${id}.out`, JSON.stringify(result));
    if (!response.ok || result.ok !== true) throw new Error(`task seed refused: ${id}`);
  }
})().catch(() => { console.error('fixture: task record refused; stop without widening permissions'); process.exit(1); });
NODE
  fi
  if [ "$flow" = studio2-lanes-board ] || [ "$flow" = studio2-lanes-control ]; then
    holder="$dir/slot-holder"
    mkdir -p "$holder/src"
    printf '[package]\nname = "lanes-fixture-holder"\nversion = "0.0.0"\nedition = "2021"\nbuild = "build.rs"\n\n[workspace]\n' > "$holder/Cargo.toml"
    printf '' > "$holder/src/lib.rs"
    # Waits while the hold file exists, at most 30 minutes, so a crashed fixture frees the slot.
    printf '%s\n' 'fn main() {' \
      '    let hold = std::env::var_os("LANES_FIXTURE_HOLD").map(std::path::PathBuf::from);' \
      '    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1800);' \
      '    while hold.as_ref().is_some_and(|path| path.exists()) && std::time::Instant::now() < deadline {' \
      '        std::thread::sleep(std::time::Duration::from_millis(500));' \
      '    }' \
      '}' > "$holder/build.rs"
    : > "$dir/.graphhelm/slot.hold"
    (cd "$holder" && LANES_FIXTURE_HOLD="$dir/.graphhelm/slot.hold" nohup "$bin" workspace slot --root "$dir/slots" \
      --lane planner --label lanes-fixture --jobs 1 -- cargo build -p lanes-fixture-holder \
      > "$dir/.graphhelm/slot-holder.out" 2>&1 &
      echo "slot-holder $! $(cat /proc/$!/winpid 2> /dev/null)" >> "$pids")
    for _ in $(seq 1 120); do
      "$bin" --json workspace slot status --root "$dir/slots" 2> /dev/null | grep -q '"lane":"planner"' && break
      sleep 1
    done
    "$bin" --json workspace slot status --root "$dir/slots" 2> /dev/null | grep -q '"lane":"planner"' \
      || echo "fixture: the slot holder did not take the slot (see $dir/.graphhelm/slot-holder.out)" >&2
  fi
  export GRAPHHELM_EVENTS="$rt/events" GRAPHHELM_RUNTIME_URL="http://127.0.0.1:$rport" \
    GRAPHHELM_PROJECT=demo
  nohup npm --prefix "$repo/apps/studio" run dev -- --port "$sport" --strictPort > "$dir/.graphhelm/studio.out" 2>&1 &
  echo "studio $! $(cat /proc/$!/winpid 2> /dev/null)" >> "$pids"
  wait_answers "http://127.0.0.1:$sport/" "$!" 60 \
    || { echo "studio did not answer on $sport"; tail -20 "$dir/.graphhelm/studio.out"; exit 1; }
  for pid in $(fixture_listeners record "$sport"); do
    if [ -r /proc/$$/winpid ]; then echo "studio-listener 0 $pid"; else echo "studio-listener $pid"; fi >> "$pids"
  done
  # #1808 studio2-two-projects: a second project, `proj-two`, with its own Runtime and one run,
  # prepared but not registered with this Studio; the flow's add step registers it. Its folder is
  # kept in a private file for the replay to type into the form; it is never echoed.
  if [ "$flow" = studio2-two-projects ]; then
    p2=$((rport + 2))
    [ "$p2" != 8793 ] && [ "$p2" != "$sport" ] || { echo 'fixture: unsafe second Runtime port' >&2; exit 2; }
    sed -i "s/^ports .*/& $p2/" "$pids"
    second="$dir/proj-two"; rt2="$second/.graphhelm"
    mkdir -p "$second"
    if [ ! -d "$second/.git" ]; then
      git -C "$second" init -q
      printf "# proj-two\n" > "$second/README.md"
      git -C "$second" add -A && git -C "$second" -c user.email=demo@example.com -c user.name=demo commit -qm init
    fi
    "$bin" --json init --project "$second" --bind "127.0.0.1:$p2" --harness codex > "$dir/.graphhelm/init-second.json"
    # #2076: proj-two's Runtime opens its own sealed keyring with its own key. The inherited
    # GRAPHHELM_EVENTS_KEY is demo's, and with it proj-two's Graph read "the sealed keyring could
    # not be opened".
    GRAPHHELM_EVENTS_KEY="$(cat "$rt2/serve.key")" \
    nohup "$bin" serve --events "$rt2/events" --bind "127.0.0.1:$p2" --project "$second" \
      --keyring "$rt2/keyring" --key-id studio > "$dir/.graphhelm/serve-second.out" 2> "$dir/.graphhelm/serve-second.err" &
    echo "serve-second $! $(cat /proc/$!/winpid 2> /dev/null)" >> "$pids"
    for _ in $(seq 1 30); do curl -sf --max-time 10 "http://127.0.0.1:$p2/health" > /dev/null && break; sleep 1; done
    curl -sf --max-time 10 "http://127.0.0.1:$p2/health" > /dev/null || { echo "second runtime did not answer on $p2"; exit 1; }
    if ! grep -q '"executionId":"second-run"' "$dir/.graphhelm/seed-second.json" 2>/dev/null; then
      GRAPHHELM_EVENTS_KEY="$(cat "$rt2/serve.key")" "$bin" --json execution start \
        --file "$repo/examples/graphs/manual-override-deploy.yaml" --events "$rt2/events" \
        --fixtures "$dir/.graphhelm/fixtures.json" --mode supervised --execution second-run \
        > "$dir/.graphhelm/seed-second.json"
    fi
    # The Studio is NOT told about proj-two here: the flow's add step registers it through the
    # Studio's own "Add project folder" form, which needs only the folder, its token and its running
    # Runtime. Registering it here would make the card exist before the owner adds it.
    folder2=$(cd "$second" && pwd -W 2> /dev/null || pwd)
    (umask 077; printf 'GRAPHHELM_SECRET_proj_two_folder=%s\n' "$folder2" > "$dir/.graphhelm/secrets-second.env")
  fi
  if [ "$flow" = studio2-lanes-needs-action ]; then
    node "$repo/tools/studio-journey-fixture/seed_needs.mjs" fresh "$dir" "http://127.0.0.1:$rport" "$rt/events.token"
  fi
  # R6: the launcher reads this private data file after up; never echo the minted token.
  (umask 077; printf 'GRAPHHELM_SECRET_STUDIO_TOKEN=%s\n' "$(head -1 "$rt/events.token")" > "$dir/.graphhelm/secrets.env"
    if [ -f "$dir/.graphhelm/secrets-second.env" ]; then cat "$dir/.graphhelm/secrets-second.env" >> "$dir/.graphhelm/secrets.env"; fi)
  chmod 600 "$dir/.graphhelm/secrets.env"
  echo "fixture up: runtime http://127.0.0.1:$rport, studio http://127.0.0.1:$sport/"
  ;;
down)
  # Each record is `<name> <shell pid> [<OS pid>]`. On Windows (Git Bash) the shell pid is an MSYS
  # pid the OS does not know, so the OS pid taken from /proc/<pid>/winpid at start is used.
  # #1556: the slot holder's build script ends when its hold file goes, freeing the slot.
  rm -f "$dir/.graphhelm/slot.hold"
  [ -f "$pids" ] || { echo "nothing recorded in $pids"; exit 0; }
  ports=$(sed -n 's/^ports //p' "$pids")
  if [ "$(uname -s | cut -c1-5)" = "MINGW" ] || [ "$(uname -s | cut -c1-6)" = "CYGWIN" ]; then
    # The first record is up: kill its tree before the children, so no new child escapes.
    winpids=$(awk '$1 != "ports" && $3 != "" {print $3}' "$pids")
    # #2607: the launcher's PATH lacks System32, so taskkill is called by its full path.
    taskkill_exe="$(cygpath -u "${SystemRoot:-C:/Windows}")/System32/taskkill.exe"
    for pid in $winpids; do
      "$taskkill_exe" //PID "$pid" //T //F > /dev/null 2>&1 && echo "stopped pid $pid" || true
    done
  else
    while read -r name pid _; do
      [ "$name" = ports ] && continue
      if [ "$name" = up ]; then
        # Freeze the launcher before ending its children: it cannot start Vite after down.
        kill -STOP "$pid" 2>/dev/null || true
        pkill -TERM -P "$pid" 2>/dev/null || true
        kill -KILL "$pid" 2>/dev/null || true
      else
        kill "$pid" 2>/dev/null && echo "stopped $name ($pid)" || true
      fi
    done < "$pids"
  fi
  # npm/nohup's recorded OS pid may already have exited while its Vite child still listens.
  # Always check both ports after the recorded kills; the command-line check protects neighbours.
  fixture_listeners kill $ports
  rm -f "$pids"
  ;;
*) echo "unknown command: $cmd"; exit 2 ;;
esac
