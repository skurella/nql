#!/usr/bin/env bash
# Preview open PRs on the LAN (e.g. from a phone). macOS only.
#
#   scripts/preview-prs.sh 71 73      start (or refresh) previews of PRs 71 and 73
#   scripts/preview-prs.sh --status   list previews and whether they answer
#   scripts/preview-prs.sh --stop     stop and remove every preview (or only the PRs named)
#
# Each PR gets a detached worktree at .claude/worktrees/preview-pr<N> of the main checkout and
# a `next dev` server on port 3000+N. One background loop (logs/pid in
# .claude/worktrees/preview-logs/) re-syncs each worktree to its PR head every 30 seconds,
# restarts the server when package-lock.json changed, and drops a preview once its PR is merged or
# closed. The loop exits when no preview is left.
#
# Two edits are applied to every worktree so the site works from another device, and re-applied
# after each sync: `allowedDevOrigins` in next.config.mjs (else `next dev` refuses the LAN
# origin) and a fallback for `crypto.randomUUID()` in Playground.tsx (undefined on plain http).
# Secrets come from the main checkout's web/.dev.vars; if it is missing one is created with
# $PREVIEW_PASSWORD (default `nql`) as SPEC_PASSWORD. Set $PREVIEW_HOST to override the LAN IP.
# Only PRs whose branch lives on `origin` work; PRs from forks do not.
set -euo pipefail

MAIN=$(dirname "$(git rev-parse --path-format=absolute --git-common-dir)")
ROOT=$MAIN/.claude/worktrees
LOGS=$ROOT/preview-logs
HOST=${PREVIEW_HOST:-$(ipconfig getifaddr en0 2>/dev/null || ipconfig getifaddr en1 2>/dev/null || true)}
SELF=$(cd "$(dirname "$0")" && pwd)/$(basename "$0")

port() { echo $((3000 + $1)); }
log() { echo "$(date +%T) $*"; }

kill_server() { # pr
  local pids
  pids=$(lsof -ti "tcp:$(port "$1")" -sTCP:LISTEN 2>/dev/null || true)
  [ -z "$pids" ] || kill $pids 2>/dev/null || true
}

patch_phone() { # worktree
  local w=$1/web
  perl -0pi -e 's/crypto\.randomUUID\(\)/crypto.randomUUID?.() ?? Math.random().toString(36).slice(2)/g' "$w/components/Playground.tsx"
  grep -q allowedDevOrigins "$w/next.config.mjs" ||
    perl -0pi -e "s/const nextConfig = \{\};/const nextConfig = {\n  allowedDevOrigins: [\"$HOST\"],\n};/" "$w/next.config.mjs"
  grep -q allowedDevOrigins "$w/next.config.mjs" || log "warning: could not add allowedDevOrigins to next.config.mjs"
}

ensure_dev_vars() {
  [ -f "$MAIN/web/.dev.vars" ] && return
  printf 'SPEC_PASSWORD=%s\nSPEC_SIGNING_KEY=%s\n' "${PREVIEW_PASSWORD:-nql}" "$(python3 -c 'import secrets; print(secrets.token_hex(32))')" >"$MAIN/web/.dev.vars"
  log "created $MAIN/web/.dev.vars (SPEC_PASSWORD=${PREVIEW_PASSWORD:-nql})"
}

# Bring the worktree to the PR head and ready to serve. Sets DEPS_CHANGED=1 when node_modules was
# (re)installed, which means the server must be restarted.
prepare() { # pr branch
  local pr=$1 d=$ROOT/preview-pr$1 lock stamp
  DEPS_CHANGED=0
  git -C "$MAIN" fetch -q origin "$2"
  if [ -d "$d" ]; then
    git -C "$d" checkout -q -f --detach "origin/$2"
  else
    git -C "$MAIN" worktree add -q --detach "$d" "origin/$2"
  fi
  patch_phone "$d"
  cp "$MAIN/web/.dev.vars" "$d/web/.dev.vars"
  lock=$(git -C "$d" rev-parse HEAD:web/package-lock.json)
  stamp=$d/web/node_modules/.preview-lock
  if [ "$(cat "$stamp" 2>/dev/null)" != "$lock" ]; then
    (cd "$d/web" && npm ci --silent) || return 1
    echo "$lock" >"$stamp"
    DEPS_CHANGED=1
  fi
  (cd "$d/python" && uv sync --extra dev -q) || return 1
  (cd "$d/web" && npm run -s stage-assets >/dev/null &&
    npx wrangler d1 execute nql-playground --local --file=schema.sql >/dev/null 2>&1) || return 1
}

serve() { # pr
  local pr=$1 d=$ROOT/preview-pr$1
  kill_server "$pr"
  sleep 1
  rm -rf "$d/web/.next"
  (cd "$d/web" && exec nohup npx next dev -H 0.0.0.0 -p "$(port "$pr")") >"$LOGS/pr$pr.log" 2>&1 </dev/null &
}

drop() { # pr reason
  kill_server "$1"
  git -C "$MAIN" worktree remove --force "$ROOT/preview-pr$1" && log "#$1 dropped ($2)"
}

# `gh pr view` prints "<state> <branch>"; empty when gh failed.
pr_info() { gh pr view "$1" --json state,headRefName -q '.state + " " + .headRefName' 2>/dev/null || true; }

loop() {
  trap 'rm -f "$LOGS/loop.pid"' EXIT
  while true; do
    local any=0 d pr info state branch
    for d in "$ROOT"/preview-pr*/; do
      [ -d "$d" ] || continue
      any=1
      pr=$(basename "$d"); pr=${pr#preview-pr}
      info=$(pr_info "$pr")
      [ -n "$info" ] || continue
      state=${info%% *}
      branch=${info#* }
      if [ "$state" != OPEN ]; then drop "$pr" "$state"; continue; fi
      git -C "$MAIN" fetch -q origin "$branch" || continue
      [ "$(git -C "$d" rev-parse HEAD)" = "$(git -C "$MAIN" rev-parse "origin/$branch")" ] && continue
      if prepare "$pr" "$branch"; then
        [ "$DEPS_CHANGED" = 0 ] || serve "$pr"
        log "#$pr -> $(git -C "$d" rev-parse --short HEAD)"
      else
        log "#$pr: sync failed"
      fi
    done
    [ "$any" = 1 ] || exit 0
    sleep 30
  done
}

ensure_loop() {
  if [ -f "$LOGS/loop.pid" ] && kill -0 "$(cat "$LOGS/loop.pid")" 2>/dev/null; then return; fi
  nohup "$SELF" --loop >>"$LOGS/sync.log" 2>&1 &
  echo $! >"$LOGS/loop.pid"
}

status() {
  local d pr code
  for d in "$ROOT"/preview-pr*/; do
    [ -d "$d" ] || continue
    pr=$(basename "$d"); pr=${pr#preview-pr}
    code=$(curl -s -m 5 -o /dev/null -w '%{http_code}' "http://$HOST:$(port "$pr")/" || true)
    echo "#$pr  http://$HOST:$(port "$pr")  HTTP $code  $(git -C "$d" rev-parse --short HEAD)"
  done
}

case "${1:-}" in
--loop) loop ;;
--status) status ;;
--stop)
  shift
  if [ $# -eq 0 ]; then
    [ ! -f "$LOGS/loop.pid" ] || kill "$(cat "$LOGS/loop.pid")" 2>/dev/null || true
    set -- $(for d in "$ROOT"/preview-pr*/; do [ -d "$d" ] && basename "$d" | sed 's/preview-pr//'; done)
  fi
  for pr in "$@"; do drop "$pr" stopped; done
  ;;
"" | -*) awk 'NR > 1 && /^#/ { sub(/^# ?/, ""); print; next } NR > 1 { exit }' "$0"; exit 2 ;;
*)
  [ -n "$HOST" ] || { echo "no LAN address found; set PREVIEW_HOST" >&2; exit 1; }
  mkdir -p "$LOGS"
  ensure_dev_vars
  for pr in "$@"; do
    info=$(pr_info "$pr")
    if [ "${info%% *}" != OPEN ]; then echo "#$pr is not an open PR" >&2; continue; fi
    prepare "$pr" "${info#* }"
    serve "$pr"
  done
  ensure_loop
  sleep 8
  status
  ;;
esac
