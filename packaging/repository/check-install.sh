#!/bin/sh
# Run by test-install.sh, as root in a container with the site at /site:
# adds the repository from the site's own files, its address changed to
# URL, and installs rinchmon from it with every signature checked. Fails
# unless the version installed is the newest and, for an .rpm, it is
# signed by KEY_ID.
#
# Usage: check-install.sh URL DEB_VERSION RPM_VERSION KEY_ID
set -eu

url=$1
deb_version=$2
rpm_version=$3
key_id=$(echo "$4" | tr 'A-F' 'a-f')
# The long key id: what rpm prints, and the end of the fingerprint.
long_id=$(echo "$key_id" | tail -c 17)
site=https://joeleaver.github.io/rinchmon

fail() {
  echo "check-install: $*" >&2
  exit 1
}
local_copy() { # local_copy NAME: a site file, pointing at the local server
  sed "s|$site|$url|g" "/site/$1"
}

if command -v apt-get >/dev/null; then
  export DEBIAN_FRONTEND=noninteractive
  # Not the package's own name, which its conffile takes.
  local_copy rinchmon.sources >/etc/apt/sources.list.d/rinchmon-test.sources
  apt-get update >/tmp/update.log 2>&1 || { cat /tmp/update.log; fail "apt-get update failed"; }
  cat /tmp/update.log
  # A warning is a signature or index apt did not accept.
  if grep -q '^[WE]:' /tmp/update.log; then fail "apt-get update warned"; fi
  candidate=$(apt-cache policy rinchmon | sed -n 's/^ *Candidate: //p')
  [ "$candidate" = "$deb_version" ] || fail "apt offers $candidate, not $deb_version"
  apt-get install --yes --no-install-recommends rinchmon
  installed=$(dpkg-query --show --showformat '${Version}' rinchmon)
  [ "$installed" = "$deb_version" ] || fail "installed $installed, not $deb_version"
else
  mkdir -p /etc/pki/rpm-gpg
  cp /site/key.asc /etc/pki/rpm-gpg/RPM-GPG-KEY-rinchmon
  # A repository that fails is skipped by the site's file; here it must
  # fail the test.
  if command -v zypper >/dev/null; then
    mkdir -p /etc/zypp/repos.d
    local_copy rinchmon-zypper.repo |
      sed 's/^\[rinchmon\]$/[rinchmon-test]/' >/etc/zypp/repos.d/rinchmon-test.repo
    # zypper asks before it trusts a key; trusting it in rpm answers that.
    rpm --import /etc/pki/rpm-gpg/RPM-GPG-KEY-rinchmon
    zypper --non-interactive refresh rinchmon-test
    zypper --non-interactive install --no-recommends rinchmon
  else
    local_copy rinchmon.repo |
      sed -e 's/^\[rinchmon\]$/[rinchmon-test]/' \
        -e 's/^skip_if_unavailable=.*/skip_if_unavailable=False/' \
        >/etc/yum.repos.d/rinchmon-test.repo
    # --assumeyes also accepts the key the repository names, as a user
    # answering dnf's question does.
    dnf --assumeyes --setopt=install_weak_deps=False install rinchmon
  fi
  installed=$(rpm -q --qf '%{VERSION}-%{RELEASE}' rinchmon)
  [ "$installed" = "$rpm_version" ] || fail "installed $installed, not $rpm_version"
  # The header's signature, as rpm 4 and rpm 6 both print it.
  signature=$(rpm -q --qf '%{RSAHEADER:pgpsig}' rinchmon)
  echo "signature: $signature"
  echo "$signature" | grep -q "Key ID $long_id\$" || fail "rinchmon is not signed by $key_id"
fi
echo "check-install: rinchmon $installed installed from the repository"
