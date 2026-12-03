#!/usr/bin/env python3
"""Resolve and pin an Envoy image >= 1.39.1 (stdlib only).

Lists vX.Y.Z tags of envoyproxy/envoy from the Docker Hub API, picks the lowest
stable tag >= 1.39.1 (that is 1.39.1 when it exists), pulls it and writes the
repo digest to spike/go14/.env. Use --tag to force a specific tag (still >= 1.39.1).
"""
import argparse
import json
import re
import subprocess
import sys
import urllib.error
import urllib.request
from pathlib import Path

REPO = "envoyproxy/envoy"
MIN = (1, 39, 1)
ENV_FILE = Path(__file__).resolve().parent / ".env"
TAG_RE = re.compile(r"^v(\d+)\.(\d+)\.(\d+)$")
QUERIES = ["v1.39.", "v1.4", "v1.5", "v1.6", "v2."]


def fetch(url):
    req = urllib.request.Request(url, headers={"User-Agent": "wiregraft-go14-pin"})
    with urllib.request.urlopen(req, timeout=30) as resp:
        return json.load(resp)


def candidate_tags():
    found = set()
    for q in QUERIES:
        url = f"https://hub.docker.com/v2/repositories/{REPO}/tags?page_size=100&name={q}"
        pages = 0
        while url and pages < 6:
            data = fetch(url)
            for item in data.get("results", []):
                m = TAG_RE.match(item.get("name", ""))
                if m:
                    ver = tuple(int(x) for x in m.groups())
                    if ver >= MIN:
                        found.add(ver)
            url = data.get("next")
            pages += 1
    return sorted(found)


def run(cmd):
    return subprocess.run(cmd, capture_output=True, text=True)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--tag", help="force a tag such as v1.39.1 (must be >= 1.39.1)")
    args = ap.parse_args()

    if args.tag:
        m = TAG_RE.match(args.tag)
        if not m or tuple(int(x) for x in m.groups()) < MIN:
            print(f"--tag must look like vX.Y.Z and be >= 1.39.1, got {args.tag}", file=sys.stderr)
            return 2
        tag = args.tag
    else:
        try:
            tags = candidate_tags()
        except (urllib.error.URLError, OSError) as exc:
            print(f"Docker Hub API unreachable: {exc}\n"
                  "Re-run with network access, or pass --tag vX.Y.Z (>= 1.39.1) to skip the lookup.", file=sys.stderr)
            return 3
        if not tags:
            print("No stable vX.Y.Z tag >= 1.39.1 found on Docker Hub. Pass --tag once you know one.", file=sys.stderr)
            return 4
        tag = "v{}.{}.{}".format(*tags[0])
    print(f"selected tag: {tag}")

    pull = run(["docker", "pull", f"{REPO}:{tag}"])
    sys.stdout.write(pull.stdout)
    if pull.returncode != 0:
        sys.stderr.write(pull.stderr)
        return 5
    insp = run(["docker", "image", "inspect", f"{REPO}:{tag}", "--format", "{{index .RepoDigests 0}}"])
    digest_ref = insp.stdout.strip()
    if insp.returncode != 0 or "@sha256:" not in digest_ref:
        sys.stderr.write(insp.stderr or "no RepoDigest found\n")
        return 6
    digest = digest_ref.split("@", 1)[1]
    ENV_FILE.write_text(
        "# Written by pin_envoy.py. Same digest for live, envoy-ref and envoy-graft.\n"
        f"ENVOY_IMAGE={digest_ref}\nENVOY_TAG={tag}\nENVOY_DIGEST={digest}\n",
        encoding="utf-8", newline="\n")
    print(f"pinned {digest_ref}\nwrote {ENV_FILE}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
