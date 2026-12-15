#!/bin/bash
# Downloads the .deb and .rpm files of every published release that is not
# a pre-release into DIR, each checked against its release's SHA256SUMS.
# Run by .github/workflows/repository.yml; needs gh, with GH_TOKEN and
# GH_REPO set.
#
# Usage: fetch-releases.sh DIR
set -euo pipefail

out=$1
mkdir -- "$out"

# Drafts are not releases yet, and a pre-release is not for the stable
# suite.
mapfile -t tags < <(gh release list --exclude-drafts --exclude-pre-releases \
  --limit 1000 --json tagName --jq '.[].tagName')
if [ "${#tags[@]}" -eq 0 ]; then
  echo "no published release to put in the repository" >&2
  exit 1
fi

for tag in "${tags[@]}"; do
  work=$(mktemp -d)
  gh release download "$tag" --dir "$work" \
    --pattern '*.deb' --pattern '*.rpm' --pattern SHA256SUMS
  (
    cd "$work"
    shopt -s nullglob
    packages=(*.deb *.rpm)
    if [ "${#packages[@]}" -eq 0 ]; then
      echo "$tag has no .deb or .rpm" >&2
      exit 1
    fi
    # Each package must be listed, and match: a file the release does not
    # vouch for is never published.
    for file in "${packages[@]}"; do
      line=$(awk -v name="$file" '$2 == name' SHA256SUMS)
      if [ -z "$line" ]; then
        echo "$tag: $file is not in its SHA256SUMS" >&2
        exit 1
      fi
      printf '%s\n' "$line"
    done | sha256sum --check --strict
  )
  for file in "$work"/*.deb "$work"/*.rpm; do
    if [ -e "$out/${file##*/}" ]; then
      echo "$tag: ${file##*/} is also in another release" >&2
      exit 1
    fi
    mv -- "$file" "$out/"
  done
  rm -r -- "$work"
done
ls -l -- "$out"
