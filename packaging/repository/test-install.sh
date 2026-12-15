#!/bin/bash
# Serves a built repository site on this machine and, in a container of
# IMAGE, adds the repository as the site tells users to, with signature
# checking on, and installs rinchmon from it: what
# .github/workflows/repository.yml checks before it deploys. Needs Docker
# (or Podman, as DOCKER=podman), python3, and dpkg or rpm to read the
# packages' versions.
#
# Usage: test-install.sh IMAGE SITE KEY_ID
#
# The container installs the newest version for this machine's
# architecture, and its signature must be KEY_ID's (a fingerprint).
set -euo pipefail

image=$1
site=$(cd -- "$2" && pwd)
key_id=$3
# An empty or short id would match any signature, or none.
case $key_id in
  *[!0-9A-Fa-f]* | '') echo "test-install: KEY_ID must be a fingerprint, not '$key_id'" >&2; exit 2 ;;
esac
if [ "${#key_id}" -ne 40 ]; then
  echo "test-install: KEY_ID must be a 40-digit fingerprint, not '$key_id'" >&2
  exit 2
fi
here=$(cd -- "$(dirname -- "$0")" && pwd)
docker=${DOCKER:-docker}

work=$(mktemp -d)
cleanup() {
  if [ -n "${server:-}" ]; then kill "$server" 2>/dev/null || true; fi
  rm -rf -- "$work"
}
trap cleanup EXIT

# A port of the system's choosing, read back from the server's first line.
python3 -u -m http.server --bind 127.0.0.1 --directory "$site" 0 >"$work/server.log" 2>&1 &
server=$!
for _ in $(seq 50); do
  port=$(sed -n 's/^Serving HTTP on .* port \([0-9]*\) .*/\1/p' "$work/server.log")
  if [ -n "$port" ]; then break; fi
  sleep 0.1
done
if [ -z "${port:-}" ]; then
  cat "$work/server.log" >&2
  exit 1
fi

# The newest version for this architecture, by each format's own ordering
# (`sort -V` puts `~` first, as dpkg and rpm do).
case $(uname -m) in
  x86_64) deb_arch=amd64 rpm_arch=x86_64 ;;
  aarch64) deb_arch=arm64 rpm_arch=aarch64 ;;
  *) echo "no packages for $(uname -m)" >&2; exit 1 ;;
esac
deb_version=$(find "$site/apt/pool" -name "rinchmon_*_$deb_arch.deb" -printf '%f\n' |
  sed 's/^rinchmon_\(.*\)_[^_]*\.deb$/\1/' | sort -V | tail -n 1)
rpm_version=$(find "$site/rpm/$rpm_arch" -maxdepth 1 -name "rinchmon-*.$rpm_arch.rpm" -printf '%f\n' |
  sed "s/^rinchmon-\(.*\)\.$rpm_arch\.rpm$/\1/" | sort -V | tail -n 1)

"$docker" run --rm --network host \
  --volume "$site:/site:ro" \
  --volume "$here/check-install.sh:/check-install.sh:ro" \
  "$image" sh /check-install.sh "http://127.0.0.1:$port" "$deb_version" "$rpm_version" "$key_id"
