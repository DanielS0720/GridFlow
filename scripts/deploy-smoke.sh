#!/usr/bin/env bash
# Builds the server image and checks deploy/ with it: HTTPS, the setup code, a sale, a restart that
# keeps the data, a clean stop, and what is not exposed. Needs only Docker (Compose 2.24 or newer)
# and curl, and also runs in Git Bash. Usage: deploy-smoke.sh [<image>]
#
# <image> is an archive of the image, `ghcr.io/daniels0720/gridflow-api:smoke`, to check that one
# instead of building it.
#
# Everything it creates belongs to the Compose project `gridflow-smoke`, removed at the end, also
# after a failure. It uses free ports of 127.0.0.1, never 80 or 443, and it never pushes an image
# nor asks the registry for GridFlow's own. It uses the same network range as a real installation,
# so it cannot run on a machine that has one running.
set -euo pipefail

if [[ $# -gt 1 || ($# -eq 1 && ! -f $1) ]]; then
  echo "usage: $0 [<image>]" >&2
  exit 2
fi
archive=${1:+$(realpath "$1")}
cd "$(dirname "${BASH_SOURCE[0]}")/.."

readonly PROJECT=gridflow-smoke
readonly IMAGE=ghcr.io/daniels0720/gridflow-api:smoke
# At most this long for a stop: Docker kills the container after 10 s.
readonly MAX_STOP_SECONDS=9

# Git Bash would rewrite the paths that are inside the containers. The ones of this machine that
# go to docker and curl are written as Windows takes them instead.
export MSYS_NO_PATHCONV=1
work=$(mktemp -d)
work_native=$work
if command -v cygpath >/dev/null; then
  work_native=$(cygpath -m "$work")
fi

# Variables of the caller would win over the env file below.
unset GRIDFLOW_DOMAIN GRIDFLOW_VERSION POSTGRES_PASSWORD GRIDFLOW_BANXICO_TOKEN
unset COMPOSE_FILE COMPOSE_PROJECT_NAME COMPOSE_PROFILES COMPOSE_ENV_FILES

compose() {
  docker compose -p "$PROJECT" -f deploy/docker-compose.yml -f "$work_native/smoke.yml" \
    --env-file "$work_native/smoke.env" "$@"
}

clean_up() {
  local status=$?
  trap - EXIT
  if [[ $status -ne 0 && -n ${started:-} ]]; then
    echo "--- state of the containers when it failed" >&2
    compose ps -a >&2 || true
    # The log has the setup code of a business that is about to be deleted; hidden all the same.
    compose logs --tail 40 2>&1 | sed -E 's/(setup code: ).*/\1<hidden>/' >&2 || true
  fi
  if [[ -n ${started:-} ]]; then
    compose down --volumes --timeout 10 >/dev/null 2>&1 \
      || echo "could not remove the project $PROJECT; see: docker compose -p $PROJECT ps -a" >&2
    docker image rm "$IMAGE" >/dev/null 2>&1 || true
  fi
  rm -rf "$work"
  exit "$status"
}
trap clean_up EXIT
trap 'exit 130' INT TERM

fail() {
  echo "FAILED: $*" >&2
  exit 1
}

ok() {
  echo "ok: $*"
}

random() {
  od -An -N16 -tx1 /dev/urandom | tr -d ' \n'
}

db_password=$(random)
owner_password=$(random)

write_env() {
  printf 'GRIDFLOW_DOMAIN=%s\nGRIDFLOW_VERSION=smoke\nPOSTGRES_PASSWORD=%s\n' "$1" "$2" \
    >"$work/smoke.env"
}

# For the name `localhost` Caddy signs the certificate itself, so the Caddyfile is the real one.
cat >"$work/smoke.yml" <<'YAML'
services:
  caddy:
    ports: !override
      - "127.0.0.1::80"
      - "127.0.0.1::443"
  api:
    pull_policy: never
YAML

# request <method> <path> [json]: prints the body and then the status on a line of its own. The
# body and the token go through files, so neither is in the process list.
: >"$work/headers"
request() {
  local method=$1 path=$2
  printf '%s' "${3:-}" >"$work/body"
  curl -sS --max-time 30 --ssl-no-revoke --cacert "$work_native/root.crt" \
    -X "$method" -H "@$work_native/headers" -H 'Content-Type: application/json' \
    --data-binary "@$work_native/body" -w '\n%{http_code}\n' "$base$path"
}

# expect <status> <method> <path> [json]: the body goes to $answer.
expect() {
  local wanted=$1 got status
  shift
  got=$(request "$@")
  status=${got##*$'\n'}
  answer=${got%$'\n'*}
  # No body here: the answer to a sign-in has a token.
  [[ $status == "$wanted" ]] || fail "$1 $2 answered $status, not $wanted"
}

# The first "id" of $answer: the one of what was just recorded.
first_id() {
  [[ $answer =~ \"id\":\"([0-9a-f-]{36})\" ]] || return 1
  echo "${BASH_REMATCH[1]}"
}

# Whether the log of the API has a text. A log that cannot be read is a failure, not a "no".
api_log_has() {
  local log
  log=$(compose logs api) || fail "docker compose logs api does not work"
  [[ $log == *'GridFlow API listening'* ]] || fail "the log of the API does not have its start"
  [[ $log == *"$1"* ]]
}

container() {
  compose ps -aq "$1"
}

start() {
  compose up -d --wait --wait-timeout 180 >"$work/up.log" 2>&1 || {
    cat "$work/up.log" >&2
    fail "the project did not start"
  }
  compose exec -T caddy cat /data/caddy/pki/authorities/local/root.crt >"$work/root.crt"
  # The ports change each time the containers are created.
  base=https://localhost:$(compose port caddy 443 | sed 's/.*://')
}

# --- the settings ---------------------------------------------------------------------------------
for missing in GRIDFLOW_DOMAIN POSTGRES_PASSWORD; do
  write_env localhost "$db_password"
  sed -i "s/^$missing=.*/$missing=/" "$work/smoke.env"
  if message=$(compose config 2>&1 >/dev/null); then
    fail "an empty $missing does not stop the start"
  fi
  [[ $message == *"$missing"* ]] || fail "the message of an empty $missing does not name it"
done
ok "an empty domain or password stops the start with a message"

write_env localhost "$db_password"
published=$(docker compose -p "$PROJECT" -f deploy/docker-compose.yml \
  --env-file "$work_native/smoke.env" config \
  | sed -nE 's/^ *published: "?([0-9]+)"?$/\1/p' | sort -n | tr '\n' ' ')
[[ $published == "80 443 " ]] || fail "deploy/docker-compose.yml publishes '$published', not 80 and 443"
ok "deploy/docker-compose.yml publishes 80 and 443 and nothing else"

# --- the image ------------------------------------------------------------------------------------
started=yes
# What a run that was killed may have left.
compose down --volumes --timeout 10 >/dev/null 2>&1
if [[ -n $archive ]]; then
  # Not one of the same name that was here before.
  docker image rm "$IMAGE" >/dev/null 2>&1 || true
  docker load <"$archive"
else
  docker build -f docker/api.Dockerfile -t "$IMAGE" .
fi
user=$(docker image inspect -f '{{.Config.User}}' "$IMAGE")
[[ $user =~ ^[1-9][0-9]*(:[0-9]+)?$ ]] || fail "the image runs as '$user', not as a numeric non-root user"

# --- the first start ------------------------------------------------------------------------------
start
expect 200 GET /api/v1/health
ok "health over HTTPS, with a certificate that curl accepts"

setup() {
  printf '{"business_name":"Smoke","base_currency":"MXN","username":"smoke","display_name":"Smoke","password":"%s"%s}' \
    "$owner_password" "$1"
}
expect 403 POST /api/v1/setup "$(setup '')"
[[ $answer == *setup_code_required* ]] || fail "the setup without a code was refused for another reason"
# The command the app shows to find the code.
code=$(compose logs api | sed -nE 's/.*setup code: ([0-9A-Z-]+).*/\1/p' | tail -n 1)
[[ -n $code ]] || fail "docker compose logs api does not show the setup code"
expect 201 POST /api/v1/setup "$(setup ",\"setup_code\":\"$code\"")"
ok "setup: 403 without the code, 201 with it"

expect 200 POST /api/v1/auth/login "{\"username\":\"smoke\",\"password\":\"$owner_password\"}"
token=$(sed -E 's/.*"token":"([^"]+)".*/\1/' <<<"$answer")
printf 'Authorization: Bearer %s\n' "$token" >"$work/headers"
if api_log_has 'is not in GRIDFLOW_TRUSTED_PROXIES'; then
  fail "the API does not trust Caddy's address"
fi
# Each failure pretends to come from another address; Caddy must not pass that on.
for attempt in 1 2 3 4 5 6; do
  printf 'X-Forwarded-For: 192.0.2.%s\n' "$attempt" >"$work/headers"
  wanted=401
  if [[ $attempt == 6 ]]; then wanted=429; fi
  expect "$wanted" POST /api/v1/auth/login '{"username":"nobody","password":"not the password"}'
done
printf 'Authorization: Bearer %s\n' "$token" >"$work/headers"
ok "the limit of failed sign-ins sees through a forged X-Forwarded-For"

expect 201 POST /api/v1/categories '{"name":"Smoke sales","level":"revenue"}'
category=$(first_id)
expect 201 POST /api/v1/products \
  "{\"name\":\"Repair\",\"kind\":\"service\",\"unit\":\"pza\",\"revenue_category_id\":\"$category\"}"
product=$(first_id)
expect 201 POST /api/v1/sales \
  "{\"date\":\"$(date -u +%F)\",\"currency\":\"MXN\",\"payment\":{\"type\":\"credit\"},\"lines\":[{\"product_id\":\"$product\",\"quantity\":\"1\",\"unit_price\":150000,\"tax\":\"exempt\"}]}"
sale=$(first_id)
ok "one sale recorded"

docker cp "$(container api):/licenses/THIRD_PARTY_NOTICES.html" "$work_native/notices.html" >/dev/null 2>&1 \
  || fail "the image does not have the third-party notices"
grep -q 'SmartBear Software' "$work/notices.html" || fail "the third-party notices are not complete"
ok "the image has the third-party notices"

# --- what is exposed ------------------------------------------------------------------------------
for service in api postgres; do
  ports=$(docker port "$(container "$service")")
  [[ -z $ports ]] || fail "$service has published ports: $ports"
done
ok "5432 and 8080 are not published"

uids=$(docker top "$(container api)" -eo pid,uid,comm | awk 'NR > 1 { print $2 }')
[[ -n $uids ]] || fail "no process in the api container"
for uid in $uids; do
  [[ $uid =~ ^[0-9]+$ && $uid != 0 ]] || fail "a process of the api container runs as user '$uid'"
done
[[ $(docker inspect -f '{{.HostConfig.ReadonlyRootfs}}' "$(container api)") == true ]] \
  || fail "the api container can write to its root file system"
ok "the server runs as user $uids, on a read-only file system"

echo "image size: $(docker image inspect -f '{{.Size}}' "$IMAGE" | awk '{ printf "%.0f MB", $1 / 1e6 }')"
echo "memory in use:"
# shellcheck disable=SC2046 # one argument for each container
docker stats --no-stream --format '  {{.Name}}: {{.MemUsage}}' $(compose ps -q)

# --- the stop and the restart ---------------------------------------------------------------------
api=$(container api)
SECONDS=0
docker stop "$api" >/dev/null
elapsed=$SECONDS
exit_code=$(docker inspect -f '{{.State.ExitCode}}' "$api")
[[ $exit_code == 0 ]] || fail "docker stop ended with exit code $exit_code: the server was killed"
((elapsed <= MAX_STOP_SECONDS)) || fail "docker stop took $elapsed s"
ok "docker stop: exit code 0 in $elapsed s"

# New containers, so only what is in the volumes stays.
compose down --timeout 30 >/dev/null 2>&1
start
expect 200 GET "/api/v1/operations/$sale"
ok "the sale is still there after a restart"
if api_log_has 'setup code:'; then
  fail "a server with a business logs a setup code"
fi

echo "deploy smoke test passed"
