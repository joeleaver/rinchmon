#!/bin/sh
# Checks, in the release workflow's Debian and Ubuntu containers, that the
# apt source the rinchmon package installs works: apt fetches rinchmon's
# live repository with it, every signature checked with the key inside it,
# with no warning about it, and offers rinchmon from it.
set -eu
source=/etc/apt/sources.list.d/rinchmon.sources
repository=https://joeleaver.github.io/rinchmon/apt

test -f "$source" || { echo "$source is missing" >&2; exit 1; }
log=$(mktemp)
if ! apt-get update >"$log" 2>&1; then
  cat "$log"
  exit 1
fi
cat "$log"
if grep '^[WE]:' "$log" | grep -F "$repository"; then
  echo "apt warned about rinchmon's repository" >&2
  exit 1
fi
apt-cache policy rinchmon | tee "$log"
grep -qF "$repository stable/main" "$log"
rm -f -- "$log"
