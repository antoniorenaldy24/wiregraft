#!/usr/bin/env bash
# Harden the kiro-ops OS user for the ops/ incident workspace (REQ-K-06, GO-9, design §4.1 D1, §10.2).
#
# Run as root on the Linux host where the Kiro IDE runs for kiro-ops. Idempotent. Status:
# [VERIFY-BUILD] (written and syntax-checked; not yet run on a host).
#
# What it does:
#   1. Creates kiro-ops if missing; removes it from docker, sudo, wheel, adm, lxd and libvirt.
#   2. Deletes SSH keys and cloud credentials from its home (T-P1, T-P2).
#   3. Refuses to continue if the repo's keys/ holds private key material (T-P1).
#   4. Makes ops/ root-owned and read-only, except ops/grafts/ir and ops/.kiro/specs/grafts.
#      Installs wg-gate and wg-mcp root-owned into ops/bin (the hook commands are bin/wg-gate).
#   5. Makes ~kiro-ops/.kiro root-owned and immutable. Installs settings/mcp.json (from
#      mcp.json.in) and settings/permissions.yaml (from ops/permissions.example.yaml) (T-P4).
#   6. Installs the D1 token as root:kiro-ops 0440 (the D1 domain holds this token and no key).
#   7. Limits kiro-ops egress to wg-api (+ DNS, + optional Kiro service CIDRs) with nftables
#      `meta skuid` rules (T-P5).
#
# Required environment:
#   OPS_DIR        absolute path of the ops/ workspace (e.g. /srv/wiregraft/ops)
#   WG_API_URL     https://<wg-api host>[:port]
#   WG_API_IPS     space-separated IPv4/IPv6 addresses of wg-api
#   D1_TOKEN_SRC   file holding the D1 token for this user (bound to this host's IP or client cert)
# Optional:
#   KIRO_USER (kiro-ops), REPO_DIR (dirname OPS_DIR), BIN_SRC ($REPO_DIR/target/release),
#   WG_API_PORT (443), DNS_RESOLVERS (space-separated IPs), KIRO_ALLOWED_CIDRS (space-separated;
#   the Kiro IDE needs its own service endpoints, which conflicts with "wg-api only" [VERIFY-BUILD]),
#   KIRO_ALLOW_LOOPBACK (1), NFT_FILE (/etc/nftables.d/wiregraft-kiro-ops.nft).
set -euo pipefail

die() { echo "setup-kiro-ops: $*" >&2; exit 1; }
say() { echo "setup-kiro-ops: $*"; }

[ "$(uname -s)" = "Linux" ] || die "Linux only"
[ "$(id -u)" -eq 0 ] || die "run as root"
# Empty arrays under `set -u` need bash >= 4.4.
[ "${BASH_VERSINFO[0]}" -gt 4 ] || { [ "${BASH_VERSINFO[0]}" -eq 4 ] && [ "${BASH_VERSINFO[1]}" -ge 4 ]; } || die "bash >= 4.4 required"
for c in id getent useradd gpasswd install nft sed chattr runuser; do
  command -v "$c" >/dev/null 2>&1 || die "missing command: $c"
done

KIRO_USER="${KIRO_USER:-kiro-ops}"
OPS_DIR="${OPS_DIR:?set OPS_DIR to the ops/ workspace}"
REPO_DIR="${REPO_DIR:-$(dirname "$OPS_DIR")}"
WG_API_URL="${WG_API_URL:?set WG_API_URL (https://...)}"
WG_API_IPS="${WG_API_IPS:?set WG_API_IPS (addresses of wg-api)}"
WG_API_PORT="${WG_API_PORT:-443}"
D1_TOKEN_SRC="${D1_TOKEN_SRC:?set D1_TOKEN_SRC (file with the D1 token)}"
BIN_SRC="${BIN_SRC:-$REPO_DIR/target/release}"
DNS_RESOLVERS="${DNS_RESOLVERS:-}"
KIRO_ALLOWED_CIDRS="${KIRO_ALLOWED_CIDRS:-}"
KIRO_ALLOW_LOOPBACK="${KIRO_ALLOW_LOOPBACK:-1}"
NFT_FILE="${NFT_FILE:-/etc/nftables.d/wiregraft-kiro-ops.nft}"

# ---- input validation (values end up in files, sed expressions and nft rules)
[[ "$KIRO_USER" =~ ^[a-z_][a-z0-9_-]{0,31}$ ]] || die "bad KIRO_USER"
[[ "$OPS_DIR" = /* && "$OPS_DIR" != *[[:space:]\|\&\;]* ]] || die "OPS_DIR must be an absolute path without spaces or | & ;"
[[ "$REPO_DIR" = /* && "$REPO_DIR" != *[[:space:]\|\&\;]* ]] || die "bad REPO_DIR"
[[ "$WG_API_URL" =~ ^https://[A-Za-z0-9.-]+(:[0-9]{1,5})?/?$ ]] || die "WG_API_URL must be https://host[:port]"
[[ "$WG_API_PORT" =~ ^[0-9]{1,5}$ ]] || die "bad WG_API_PORT"
[[ "$KIRO_ALLOW_LOOPBACK" =~ ^[01]$ ]] || die "KIRO_ALLOW_LOOPBACK must be 0 or 1"
[ -f "$OPS_DIR/.kiro/steering/incident.md" ] || die "$OPS_DIR is not the ops workspace (no .kiro/steering/incident.md)"
[ -s "$D1_TOKEN_SRC" ] || die "D1_TOKEN_SRC is empty or missing"
for b in wg-gate wg-mcp; do [ -x "$BIN_SRC/$b" ] || die "missing $BIN_SRC/$b (cargo build --release -p wg-gate -p wg-mcp)"; done

v4=(); v6=()
classify_ip() {
  if [[ "$1" =~ ^[0-9]{1,3}(\.[0-9]{1,3}){3}(/[0-9]{1,2})?$ ]]; then v4+=("$1")
  elif [[ "$1" =~ ^[0-9A-Fa-f:]+(/[0-9]{1,3})?$ && "$1" == *:* ]]; then v6+=("$1")
  else die "not an IP address or CIDR: $1"; fi
}
for ip in $WG_API_IPS; do classify_ip "$ip"; done
api4=("${v4[@]}"); api6=("${v6[@]}"); v4=(); v6=()
for ip in $DNS_RESOLVERS; do classify_ip "$ip"; done
dns4=("${v4[@]}"); dns6=("${v6[@]}"); v4=(); v6=()
for ip in $KIRO_ALLOWED_CIDRS; do classify_ip "$ip"; done
kiro4=("${v4[@]}"); kiro6=("${v6[@]}")
[ "${#api4[@]}" -gt 0 ] || [ "${#api6[@]}" -gt 0 ] || die "WG_API_IPS is empty"

# ---- 1. user and groups
if ! id -u "$KIRO_USER" >/dev/null 2>&1; then
  useradd --create-home --user-group --shell /bin/bash "$KIRO_USER"
  say "created user $KIRO_USER"
fi
for g in docker sudo wheel adm lxd libvirt; do
  if id -nG "$KIRO_USER" | tr ' ' '\n' | grep -qx "$g"; then
    gpasswd -d "$KIRO_USER" "$g" >/dev/null
    say "removed $KIRO_USER from group $g"
  fi
done
HOME_DIR="$(getent passwd "$KIRO_USER" | cut -d: -f6)"
[ -n "$HOME_DIR" ] && [ -d "$HOME_DIR" ] || die "no home directory for $KIRO_USER"
[[ "$HOME_DIR" = /* && "$HOME_DIR" != *[[:space:]\|\&\;]* ]] || die "home directory path has spaces or | & ;"

# ---- 2. no SSH keys, no cloud or registry credentials
for p in .ssh .aws .azure .config/gcloud .kube .docker .config/doctl .oci .terraform.d .netrc .git-credentials .config/gh; do
  if [ -e "$HOME_DIR/$p" ] || [ -L "$HOME_DIR/$p" ]; then
    rm -rf -- "${HOME_DIR:?}/$p"
    say "removed ~$KIRO_USER/$p"
  fi
done

# ---- 3. no private key material in the repository's keys/ (public/test keys only)
if [ -d "$REPO_DIR/keys" ] && grep -rlsE -- "-----BEGIN ([A-Z ]+ )?PRIVATE KEY-----" "$REPO_DIR/keys" >/dev/null; then
  die "$REPO_DIR/keys holds private key material; remove it first (T-P1)"
fi

# ---- 4. ops/ is root-owned and read-only except the two graft directories
chown -R root:root "$OPS_DIR"
chmod -R go-w "$OPS_DIR"
for d in "$OPS_DIR/grafts/ir" "$OPS_DIR/.kiro/specs/grafts"; do
  install -d -o "$KIRO_USER" -g "$KIRO_USER" -m 0750 "$d"
  chown -R "$KIRO_USER:$KIRO_USER" "$d"
done
install -d -o root -g root -m 0755 "$OPS_DIR/bin"
install -o root -g root -m 0755 "$BIN_SRC/wg-gate" "$BIN_SRC/wg-mcp" "$OPS_DIR/bin/"
if [ -d "$REPO_DIR/policy" ]; then
  chown -R root:root "$REPO_DIR/policy"
  chmod -R go-w "$REPO_DIR/policy"
fi
say "ops workspace: root-owned; writable: grafts/ir, .kiro/specs/grafts; binaries in bin/"

# ---- 5. ~/.kiro root-owned, read-only and immutable; settings rendered from the repo
KIRO_DIR="$HOME_DIR/.kiro"
for f in "$KIRO_DIR/settings/mcp.json" "$KIRO_DIR/settings/permissions.yaml" "$KIRO_DIR/settings" "$KIRO_DIR"; do
  [ -e "$f" ] && chattr -i "$f" 2>/dev/null || true
done
install -d -o root -g root -m 0755 "$KIRO_DIR"
chown -R root:root "$KIRO_DIR"
chmod -R go-w "$KIRO_DIR"
for d in settings agents hooks powers steering skills; do install -d -o root -g root -m 0755 "$KIRO_DIR/$d"; done
TOKEN_FILE="$HOME_DIR/.config/wiregraft/d1-token"
tmp="$(mktemp)"
trap 'rm -f "$tmp"' EXIT
sed -e "s|@OPS_DIR@|$OPS_DIR|g" -e "s|@API_URL@|${WG_API_URL%/}|g" -e "s|@TOKEN_FILE@|$TOKEN_FILE|g" "$OPS_DIR/hardening/mcp.json.in" >"$tmp"
if grep -q "@[A-Z_]*@" "$tmp"; then die "unrendered placeholder in mcp.json"; fi
install -o root -g root -m 0644 "$tmp" "$KIRO_DIR/settings/mcp.json"
install -o root -g root -m 0644 "$OPS_DIR/permissions.example.yaml" "$KIRO_DIR/settings/permissions.yaml"
for f in "$KIRO_DIR/settings/mcp.json" "$KIRO_DIR/settings/permissions.yaml" "$KIRO_DIR/settings" "$KIRO_DIR"; do
  chattr +i "$f" || die "chattr +i failed on $f (file system without immutable attributes?)"
done
say "~$KIRO_USER/.kiro: root-owned, immutable; settings/mcp.json and settings/permissions.yaml installed"

# ---- 6. the D1 token (read by wg-mcp running as kiro-ops; the agent's fs_read denies the path)
install -d -o "$KIRO_USER" -g "$KIRO_USER" -m 0700 "$HOME_DIR/.config"
install -d -o root -g "$KIRO_USER" -m 0750 "$HOME_DIR/.config/wiregraft"
install -o root -g "$KIRO_USER" -m 0440 "$D1_TOKEN_SRC" "$TOKEN_FILE"
say "D1 token installed at $TOKEN_FILE (root:$KIRO_USER 0440)"

# ---- 7. per-UID egress: wg-api only (+ DNS, + optional Kiro service CIDRs)
UID_NUM="$(id -u "$KIRO_USER")"
join() { local IFS=','; echo "$*"; }
{
  echo "# Generated by ops/hardening/setup-kiro-ops.sh. Egress for $KIRO_USER (uid $UID_NUM): wg-api only (T-P5)."
  echo "table inet wiregraft_kiro_ops {"
  echo "  chain output {"
  echo "    type filter hook output priority 0; policy accept;"
  echo "    meta skuid $UID_NUM ct state established,related accept"
  [ "$KIRO_ALLOW_LOOPBACK" = "1" ] && echo "    meta skuid $UID_NUM oif \"lo\" accept"
  [ "${#api4[@]}" -gt 0 ] && echo "    meta skuid $UID_NUM ip daddr { $(join "${api4[@]}") } tcp dport $WG_API_PORT accept"
  [ "${#api6[@]}" -gt 0 ] && echo "    meta skuid $UID_NUM ip6 daddr { $(join "${api6[@]}") } tcp dport $WG_API_PORT accept"
  if [ "${#dns4[@]}" -gt 0 ]; then
    echo "    meta skuid $UID_NUM ip daddr { $(join "${dns4[@]}") } udp dport 53 accept"
    echo "    meta skuid $UID_NUM ip daddr { $(join "${dns4[@]}") } tcp dport 53 accept"
  fi
  if [ "${#dns6[@]}" -gt 0 ]; then
    echo "    meta skuid $UID_NUM ip6 daddr { $(join "${dns6[@]}") } udp dport 53 accept"
    echo "    meta skuid $UID_NUM ip6 daddr { $(join "${dns6[@]}") } tcp dport 53 accept"
  fi
  [ "${#kiro4[@]}" -gt 0 ] && echo "    meta skuid $UID_NUM ip daddr { $(join "${kiro4[@]}") } tcp dport 443 accept"
  [ "${#kiro6[@]}" -gt 0 ] && echo "    meta skuid $UID_NUM ip6 daddr { $(join "${kiro6[@]}") } tcp dport 443 accept"
  echo "    meta skuid $UID_NUM counter reject"
  echo "  }"
  echo "}"
} >"$tmp"
nft -c -f "$tmp" || die "generated nftables rules do not parse"
install -d -m 0755 "$(dirname "$NFT_FILE")"
install -o root -g root -m 0644 "$tmp" "$NFT_FILE"
nft list table inet wiregraft_kiro_ops >/dev/null 2>&1 && nft delete table inet wiregraft_kiro_ops
nft -f "$NFT_FILE"
say "egress rules loaded from $NFT_FILE (make them persistent: include it from /etc/nftables.conf)"

say "done. Now run: OPS_DIR=$OPS_DIR WG_API_URL=$WG_API_URL bash $OPS_DIR/hardening/check-kiro-ops.sh"
