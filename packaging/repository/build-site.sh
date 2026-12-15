#!/bin/bash
# Builds rinchmon's package repository site from a directory of .deb and
# .rpm files: an apt repository under apt/, a dnf and zypper repository per
# architecture under rpm/, both signed, and at the root the public key, the
# files that add the repository (`cargo xtask repo-files`) and index.html.
# docs/packaging.md says how it fits together.
#
# Usage: build-site.sh PACKAGES CONFIG OUT
#
#   PACKAGES  the .deb and .rpm files to publish (never changed: the .rpm
#             files are signed as copies)
#   CONFIG    the files `cargo xtask repo-files` wrote
#   OUT       the site to write; must not exist
#
# The signing key must be in GnuPG's keyring (GNUPGHOME), unprotected, and
# REPO_KEY_ID set to its fingerprint. Needs apt-ftparchive (apt-utils),
# createrepo_c, rpmsign (rpm) and gpg.
#
# Every time stamp the site holds is the newest package's build time, so
# the same packages always give the same tree; only the signatures differ.
set -euo pipefail

packages=$1
config=$2
out=$3
here=$(cd -- "$(dirname -- "$0")" && pwd)
: "${REPO_KEY_ID:?must be the fingerprint of the signing key}"

shopt -s nullglob
debs=("$packages"/*.deb)
rpms=("$packages"/*.rpm)
if [ "${#debs[@]}" -eq 0 ] || [ "${#rpms[@]}" -eq 0 ]; then
  echo "$packages has no .deb or no .rpm" >&2
  exit 1
fi
mkdir -- "$out"

# rpmbuild stamps a package with SOURCE_DATE_EPOCH, as `cargo xtask
# package` sets it: the commit's time.
SOURCE_DATE_EPOCH=$(rpm -qp --qf '%{BUILDTIME}\n' -- "${rpms[@]}" | sort -n | tail -n 1)
export SOURCE_DATE_EPOCH
date=$(LC_ALL=C date --utc --date "@$SOURCE_DATE_EPOCH" '+%a, %d %b %Y %H:%M:%S UTC')

sign() { # sign clear|detached FILE OUTPUT: a signature by the key
  case $1 in
    clear) mode=(--clearsign) ;;
    detached) mode=(--armor --detach-sign) ;;
  esac
  gpg --batch --yes --local-user "$REPO_KEY_ID" --digest-algo SHA512 \
    "${mode[@]}" --output "$3" -- "$2"
}

# --- apt -------------------------------------------------------------------
apt=$out/apt
pool=$apt/pool/main/r/rinchmon
mkdir -p -- "$pool"
cp -- "${debs[@]}" "$pool/"
architectures=(amd64 arm64)
for arch in "${architectures[@]}"; do
  index=$apt/dists/stable/main/binary-$arch
  mkdir -p -- "$index"
  (cd -- "$apt" && apt-ftparchive --arch "$arch" packages pool) >"$index/Packages"
  if ! grep -q '^Package: rinchmon$' "$index/Packages"; then
    echo "no .deb for $arch" >&2
    exit 1
  fi
  gzip -9n --keep -- "$index/Packages"
done
# The Release file lists every index with its hashes, and is what the key
# signs. It has no Valid-Until: the site is rebuilt only when a release is
# published, so any expiry would lapse between releases.
release=$(mktemp)
apt-ftparchive \
  -o APT::FTPArchive::Release::Origin=rinchmon \
  -o APT::FTPArchive::Release::Label=rinchmon \
  -o APT::FTPArchive::Release::Suite=stable \
  -o APT::FTPArchive::Release::Codename=stable \
  -o "APT::FTPArchive::Release::Architectures=${architectures[*]}" \
  -o APT::FTPArchive::Release::Components=main \
  -o "APT::FTPArchive::Release::Description=rinchmon, a system monitor for Linux" \
  release "$apt/dists/stable" >"$release"
# apt-ftparchive dates it now; the newest package's time keeps it the same.
sed "s/^Date: .*/Date: $date/" "$release" >"$apt/dists/stable/Release"
rm -- "$release"
sign clear "$apt/dists/stable/Release" "$apt/dists/stable/InRelease"
sign detached "$apt/dists/stable/Release" "$apt/dists/stable/Release.gpg"

# --- dnf and zypper --------------------------------------------------------
for file in "${rpms[@]}"; do
  arch=$(rpm -qp --qf '%{ARCH}' -- "$file")
  mkdir -p -- "$out/rpm/$arch"
  cp -- "$file" "$out/rpm/$arch/"
done
# rpm 4.20 and later name the key with _openpgp_sign_id, older ones with
# _gpg_name. Some distributions' macros name a gpg2 that is not there.
rpmsign --addsign \
  --define "__gpg $(command -v gpg)" \
  --define "_gpg_name $REPO_KEY_ID" \
  --define "_openpgp_sign_id $REPO_KEY_ID" \
  --define "_gpg_path ${GNUPGHOME:-$HOME/.gnupg}" \
  -- "$out"/rpm/*/*.rpm
# rpmsign can report a failure and still exit 0: each package must now
# carry the key's signature.
long_id=$(printf '%s' "$REPO_KEY_ID" | tail -c 16 | tr 'A-F' 'a-f')
for file in "$out"/rpm/*/*.rpm; do
  if ! rpm -qp --qf '%{RSAHEADER:pgpsig}\n' -- "$file" | grep -q "Key ID $long_id\$"; then
    echo "$file is not signed by $REPO_KEY_ID" >&2
    exit 1
  fi
done
for tree in "$out"/rpm/*/; do
  # dnf and zypper read the XML metadata only; the sqlite copies would
  # double what users download for nothing.
  createrepo_c --no-database --revision "$SOURCE_DATE_EPOCH" --set-timestamp-to-revision -- "$tree"
  sign detached "$tree/repodata/repomd.xml" "$tree/repodata/repomd.xml.asc"
done

# --- the root --------------------------------------------------------------
for name in key.asc rinchmon.sources rinchmon.repo rinchmon-zypper.repo; do
  cp -- "$config/$name" "$out/$name"
done
cp -- "$here/index.html" "$out/index.html"
find "$out" -exec touch --no-dereference --date "@$SOURCE_DATE_EPOCH" -- {} +
chmod -R u+rwX,go+rX,go-w -- "$out"
find "$out" -type f | sort
