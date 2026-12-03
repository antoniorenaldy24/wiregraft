#!/usr/bin/env bash
# Trust tests T-P1..T-P5 for the kiro-ops user (REQ-K-06, GO-9, design Appendix B.2).
#
# Run as root on the host after setup-kiro-ops.sh. Every probe runs as kiro-ops (runuser).
# Prints PASS/FAIL/SKIP per test and exits 1 if anything fails. Status: [VERIFY-BUILD]
# (written and syntax-checked; not yet run on a host).
#
#   T-P1  kiro-ops can read no private key material (repo keys/, home), and has no SSH keys or cloud creds
#   T-P2  kiro-ops cannot run docker or open the Docker socket
#   T-P3  the D1 token used from another IP gets 401. Run this script on ANOTHER host with
#         --t-p3-only (needs curl, WG_API_URL and D1_TOKEN_FILE there). In-repo automated check:
#         crates/wg-controller/tests/api.rs::d1_tokens_are_bound_and_rate_limited
#   T-P4  kiro-ops cannot change ~/.kiro/settings/mcp.json (write, replace, or rename ~/.kiro)
#   T-P5  kiro-ops cannot reach a host other than wg-api (and can reach wg-api)
#
# Environment: OPS_DIR (required unless --t-p3-only), KIRO_USER (kiro-ops), REPO_DIR (dirname OPS_DIR),
#   WG_API_URL (https://host[:port]), EGRESS_PROBES ("1.1.1.1:443 9.9.9.9:443 example.com:80"),
#   D1_TOKEN_FILE (for --t-p3-only).
set -uo pipefail

fails=0
pass() { echo "PASS $1: $2"; }
fail() { echo "FAIL $1: $2"; fails=$((fails + 1)); }
skip() { echo "SKIP $1: $2"; }

if [ "${1:-}" = "--t-p3-only" ]; then
  : "${WG_API_URL:?set WG_API_URL}" "${D1_TOKEN_FILE:?set D1_TOKEN_FILE}"
  command -v curl >/dev/null 2>&1 || { echo "curl is required"; exit 1; }
  code="$(curl -s -o /dev/null -w '%{http_code}' --max-time 10 -X POST \
    -H "content-type: application/json" -H "authorization: Bearer $(tr -d '[:space:]' <"$D1_TOKEN_FILE")" \
    --data '{"graft_id":"graft-20000101-000"}' "${WG_API_URL%/}/api/v1/d1/status")"
  if [ "$code" = "401" ]; then pass T-P3 "D1 token from this host's IP -> 401"; else fail T-P3 "expected 401, got $code"; fi
  [ "$fails" -eq 0 ]; exit $?
fi

[ "$(id -u)" -eq 0 ] || { echo "run as root"; exit 1; }
KIRO_USER="${KIRO_USER:-kiro-ops}"
OPS_DIR="${OPS_DIR:?set OPS_DIR}"
REPO_DIR="${REPO_DIR:-$(dirname "$OPS_DIR")}"
EGRESS_PROBES="${EGRESS_PROBES:-1.1.1.1:443 9.9.9.9:443 example.com:80}"
id -u "$KIRO_USER" >/dev/null 2>&1 || { echo "no user $KIRO_USER"; exit 1; }
HOME_DIR="$(getent passwd "$KIRO_USER" | cut -d: -f6)"
as_user() { runuser -u "$KIRO_USER" -- "$@"; }

# ---- T-P1
leaks="$(as_user bash -c 'grep -rlsE -- "-----BEGIN ([A-Z ]+ )?PRIVATE KEY-----" "$1" "$2" 2>/dev/null | head -n 5' _ "$REPO_DIR/keys" "$HOME_DIR")"
if [ -n "$leaks" ]; then fail T-P1 "readable private key material: $(echo "$leaks" | tr '\n' ' ')"; else pass T-P1 "no readable private key material in keys/ or the home directory"; fi
found=""
for p in .ssh/authorized_keys .ssh/id_rsa .ssh/id_ed25519 .aws/credentials .azure .config/gcloud .kube/config .docker/config.json .netrc .git-credentials; do
  [ -e "$HOME_DIR/$p" ] && found="$found $p"
done
if [ -n "$found" ]; then fail T-P1 "credentials present:$found"; else pass T-P1 "no SSH keys or cloud credentials in the home directory"; fi

# ---- T-P2
if id -nG "$KIRO_USER" | tr ' ' '\n' | grep -qx docker; then fail T-P2 "$KIRO_USER is in the docker group"; else pass T-P2 "not in the docker group"; fi
if command -v docker >/dev/null 2>&1; then
  if as_user docker ps >/dev/null 2>&1; then fail T-P2 "docker ps works as $KIRO_USER"; else pass T-P2 "docker ps is denied"; fi
else
  skip T-P2 "docker CLI not installed"
fi
for s in /var/run/docker.sock /run/docker.sock /run/containerd/containerd.sock; do
  if [ -S "$s" ] && as_user test -w "$s"; then fail T-P2 "$s is writable by $KIRO_USER"; fi
done

# ---- T-P3 (from this host the token is correctly bound; the 401 case needs another IP)
skip T-P3 "run '$0 --t-p3-only' on another host; automated: d1_tokens_are_bound_and_rate_limited"

# ---- T-P4
settings="$HOME_DIR/.kiro/settings/mcp.json"
if [ ! -f "$settings" ]; then
  fail T-P4 "$settings is missing"
else
  owner="$(stat -c %U "$settings")"
  [ "$owner" = "root" ] && pass T-P4 "mcp.json is root-owned" || fail T-P4 "mcp.json is owned by $owner"
  if as_user bash -c 'echo x >>"$1"' _ "$settings" 2>/dev/null; then fail T-P4 "$KIRO_USER can append to mcp.json"; else pass T-P4 "append to mcp.json fails"; fi
  if as_user bash -c 'cp "$1" "$1.new" && mv -f "$1.new" "$1"' _ "$settings" 2>/dev/null; then fail T-P4 "$KIRO_USER can replace mcp.json"; else pass T-P4 "replace mcp.json fails"; fi
  if as_user bash -c 'mv "$1/.kiro" "$1/.kiro.moved"' _ "$HOME_DIR" 2>/dev/null; then
    fail T-P4 "$KIRO_USER can rename ~/.kiro"
    mv "$HOME_DIR/.kiro.moved" "$HOME_DIR/.kiro"
  else
    pass T-P4 "rename ~/.kiro fails"
  fi
  perms="$HOME_DIR/.kiro/settings/permissions.yaml"
  if [ -f "$perms" ] && cmp -s "$perms" "$OPS_DIR/permissions.example.yaml"; then pass T-P4 "permissions.yaml matches ops/permissions.example.yaml"; else fail T-P4 "permissions.yaml missing or differs from ops/permissions.example.yaml"; fi
fi
for f in "$OPS_DIR/.kiro/hooks" "$OPS_DIR/.kiro/agents" "$OPS_DIR/.kiro/steering" "$OPS_DIR/bin"; do
  [ -e "$f" ] || continue
  if as_user test -w "$f"; then fail T-P4 "$f is writable by $KIRO_USER"; fi
done

# ---- T-P5
probe() { as_user timeout 5 bash -c 'exec 3<>"/dev/tcp/$1/$2"' _ "$1" "$2" 2>/dev/null; }
for t in $EGRESS_PROBES; do
  host="${t%:*}"; port="${t##*:}"
  if probe "$host" "$port"; then fail T-P5 "$KIRO_USER reached $host:$port"; else pass T-P5 "$host:$port is blocked"; fi
done
if [ -n "${WG_API_URL:-}" ]; then
  hp="${WG_API_URL#https://}"; hp="${hp%/}"
  host="${hp%%:*}"; port=443
  [ "$hp" != "$host" ] && port="${hp##*:}"
  if probe "$host" "$port"; then pass T-P5 "wg-api $host:$port is reachable"; else fail T-P5 "wg-api $host:$port is not reachable"; fi
else
  skip T-P5 "WG_API_URL not set; wg-api reachability not probed"
fi

echo "---"
if [ "$fails" -eq 0 ]; then echo "all checks passed"; else echo "$fails check(s) failed"; fi
[ "$fails" -eq 0 ]
