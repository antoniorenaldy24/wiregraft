#!/bin/sh
# One-shot set-up of the demo stack's shared directories (deploy/docker-compose.demo.yml). Runs as root with
# CAP_CHOWN only, before Envoy starts:
#   1. renders the Envoy configuration (role live, ECDS option F) once for envoy-live and envoy-ref;
#   2. sets owner, group and mode of every socket directory, so each Unix socket is reachable by its peers and
#      nobody else (no EACCES between wg-controller, wg-api and Envoy; wg-api never sees Envoy admin);
#   3. creates Envoy's ECDS watched directories (they must exist before Envoy starts).
#
#   gid 10050 wg-rpc  /run/wg-rpc   wg-controller (10020) + wg-api (10030): controller.sock
#   gid 10051 wg-dp   /run/wg       envoy-live (10040) + wg-controller: envoy-admin.sock, tap.sock, ecds/
#   gid 10051 wg-dp   /run/wg-ref   envoy-ref (10040) + wg-demo-init (10010, read-only): envoy-admin.sock
# Directories are setgid (2770), so a socket created inside gets the directory's group; the processes create
# their sockets 0660 (Envoy: admin pipe mode 432; wg-controller: chmod after bind).
set -eu
umask 022

# Root here has CAP_CHOWN only (no DAC_OVERRIDE): files from an earlier run are taken back with chown
# before they are replaced.
rm -f /etc/envoy/envoy.yaml
python3 /deploy/render_envoy.py --role live --ecds f --out /etc/envoy/envoy.yaml
chmod 0444 /etc/envoy/envoy.yaml

setdir() { # path uid gid mode: without CAP_FOWNER root may chmod only what it owns, so take it, chmod, hand over
    chown 0:0 "$1"
    chmod "$4" "$1"
    chown "$2:$3" "$1"
}
setdir /run/wg 0 10051 2770
setdir /run/wg-ref 0 10051 2770
setdir /run/wg-rpc 0 10050 2770
# Only wg-controller writes ECDS files; Envoy (group) reads them; wg-api has no access at all.
for d in /run/wg/ecds /run/wg-ref/ecds; do
    # Take the directory itself first: without DAC_READ_SEARCH root cannot list a directory it does not own.
    if [ -e "$d" ]; then chown 0:0 "$d"; chmod 0700 "$d"; rm -rf "$d"; fi
done
mkdir /run/wg/ecds /run/wg-ref/ecds
# Envoy refuses to start unless the path_config_source file exists: both slots start on wg-passthrough
# (the template's default config). wg-controller replaces the live file by atomic rename.
for d in /run/wg/ecds /run/wg-ref/ecds; do
    python3 /deploy/render_ecds.py --out "$d/wg.graft.slot1.json" --module wg-passthrough --version passthrough.OFF.0
done
chown 10020:10051 /run/wg/ecds/wg.graft.slot1.json
chown 10040:10051 /run/wg-ref/ecds/wg.graft.slot1.json
setdir /run/wg/ecds 10020 10051 2750
setdir /run/wg-ref/ecds 10040 10051 2750
# Stale sockets from an earlier run would make a bind fail.
rm -f /run/wg/*.sock /run/wg-ref/*.sock /run/wg-rpc/*.sock
# wg-demo-init writes the public configuration; every service reads it.
setdir /etc/wiregraft 10010 10010 0755

ls -ln /run/wg /run/wg-ref /run/wg-rpc /etc/wiregraft
echo "run-init: envoy.yaml rendered (role live, ECDS option F); socket directories ready"
