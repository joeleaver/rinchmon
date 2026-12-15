# Packaging

How rinchmon's packages are made, what they depend on and why, and how a
release is cut. The code is in [`xtask/src/dist.rs`](../xtask/src/dist.rs)
and [`xtask/src/package/`](../xtask/src/package); the release workflow is
[`.github/workflows/release.yml`](../.github/workflows/release.yml).

## One layout

`cargo xtask dist [--prefix /usr] [--destdir <dir>]` builds the `dist`
profile (release, with symbols stripped, and no features, so never
`debug`) and installs this under `<destdir><prefix>`:

| Path | From |
| --- | --- |
| `bin/rinchmon` | the build |
| `share/applications/io.github.joeleaver.rinchmon.desktop` | `assets/applications/` |
| `share/icons/hicolor/{scalable,symbolic}/apps/…` | `assets/icons/` |
| `share/metainfo/io.github.joeleaver.rinchmon.metainfo.xml` | `assets/metainfo/` |
| `share/man/man1/rinchmon.1.gz` | `assets/man/` (gzipped) |
| `share/licenses/rinchmon/LICENSE-{APACHE,MIT}` | the repository |
| `share/licenses/rinchmon/THIRD-PARTY-LICENSES` | `cargo about` |

The desktop entry and the metainfo are checked by their specifications'
validators (`desktop-file-validate`, `appstreamcli validate`) in CI on
every push, and again as shipped in the release workflow. They are not
checked during the build, because the oldest build image's `appstreamcli`
predates tags the metainfo uses.

Everything under `assets/` is installed under `share/` at the same relative
path, so a new asset needs no code. The list is tested in
`xtask/src/dist_tests.rs`. `THIRD-PARTY-LICENSES` holds the notice of every
crate built into the binary, which their licences (MIT, BSD, MPL…) require
of a binary distribution. `packaging/about.toml` lists the licences
accepted; a crate under any other fails the build until someone decides.
It needs [`cargo-about`](https://github.com/EmbarkStudios/cargo-about) 0.9
(`cargo install cargo-about --locked --features cli`).

Every format is made from this one layout, so no file is listed twice:

- `cargo xtask package [--out <dir>] [deb] [rpm] [tar]` stages the layout
  with prefix `/usr` and builds each format from it with `dpkg-deb`,
  `rpmbuild` and `tar`. Besides `cargo-about` it needs `dpkg-dev` and `rpm`
  (the Debian package names), as `packaging/ci/install-build-deps.sh`
  installs them.
- The Arch PKGBUILDs run `cargo xtask dist` (source) or unpack the release
  tarball (`-bin`) and copy the tree into `$pkgdir`.

The packages run no maintainer scripts. Besides the layout, the `.deb` and
the `.rpm` install the files that add rinchmon's package repository
([Repositories](#repositories)). The icon cache and the desktop
database are refreshed by the distributions' own triggers (the
`hicolor-icon-theme` and `desktop-file-utils` triggers on Debian, file
triggers on Fedora and openSUSE, pacman hooks on Arch).

The packages' own metadata does not vary between builds of one commit:
every time stamp is `SOURCE_DATE_EPOCH` (the last commit's time when it is
unset), files and directories get fixed modes, archives are sorted and
owned by root, and the `.rpm` names a fixed build host. The binary is not
yet bit-for-bit reproducible: it holds the paths of the checkout and of
Cargo's registry it was built from, in panic messages.

## Dependencies

The binary links only libc, libm, libgcc_s and libfontconfig; the `.deb`'s
and `.rpm`'s dependencies on them are found by `dpkg-shlibdeps` and
`rpmbuild` from the binary itself. Everything else is opened at run time,
so no tool sees it. Those libraries are listed, with how each was found, in
[`xtask/src/package/libs.rs`](../xtask/src/package/libs.rs): the binary's
strings, then `/proc/<pid>/maps` and `LD_DEBUG=files` of the window on
Wayland and on X11, with the GPU and with the software renderer.

| Library | Needed for | Kind of dependency |
| --- | --- | --- |
| libxkbcommon | the keyboard, on every display | required |
| libwayland-client | the window on Wayland | recommended |
| libX11, libX11-xcb, libxcb, libxkbcommon-x11, libXi, libXrandr, libXfixes | the window on X11 | recommended |
| libvulkan (the loader) | the GPU renderer | recommended |

Wayland, X11 and Vulkan are recommended, not required. A Wayland session
does not need an X11 library (tested by making them unloadable: the window
still opens), and without Vulkan rinch draws in software. apt, dnf and
zypper install recommended packages by default. Not dependencies:
libnvidia-ml, which comes with NVIDIA's driver and is used when present;
libEGL and libwayland-egl, which are named in the binary but never loaded.
`cargo xtask check-release` fails if the PKGBUILDs' `depends` and
`optdepends` drift from this table.

## Build environment and supported systems

The release workflow builds in `ubuntu:22.04`, pinned by digest, on x86_64
and aarch64 runners. The binary then needs glibc 2.35 at most, so it runs
on:

- Ubuntu 22.04 LTS and later, Debian 12 and later;
- Fedora, AlmaLinux and RHEL 10, openSUSE Tumbleweed;
- Arch Linux (whose PKGBUILD builds from source anyway).

RHEL 9 (glibc 2.34) and openSUSE Leap 15 (glibc 2.31) are older and not
supported; supporting them would mean building in an older image.

Before the release is drafted, the workflow installs each package on the
systems above, with recommended packages, starts the window under Xvfb
(`packaging/ci/smoke-test.sh`; in headless weston on EL10, which has no X
server), and removes it again, checking that nothing
is left. lintian checks the `.deb`, rpmlint the `.rpm`, namcap the
PKGBUILDs and the Arch packages. `packaging/ci/install-build-deps.sh` sets
up the build image; running it in `ubuntu:22.04` with Docker reproduces a
release build locally.

## Cutting a release

1. Set the version in the workspace's `Cargo.toml`.
2. Add a `<release version="…" date="…">` to the top of
   `assets/metainfo/io.github.joeleaver.rinchmon.metainfo.xml`.
3. In both PKGBUILDs, set `_version` to the version as tagged and `pkgver`
   to it without its `-` (`1.0.0-rc.1` is `pkgver=1.0.0rc.1`, which pacman
   orders before `1.0.0`), and reset `pkgrel` to 1.
4. Merge, then tag the commit `v<version>` and push the tag.

The workflow first runs `cargo xtask check-release <tag>`, which fails if
any of those disagree with the tag. When every check passes it uploads the
`.deb`s, `.rpm`s, tarballs, the PKGBUILDs and their `.SRCINFO` (the `-bin`
one with the tarballs' checksums filled in, ready for the AUR) and
`SHA256SUMS` to a **draft** release. Publishing is a separate step, done
by hand once the run is green and the draft's files have been checked
(`gh release edit v<version> --draft=false --latest`); a release already
published is never changed by a later run. Publishing it starts the
repository workflow, which adds its packages to the apt and dnf
repositories ([Repositories](#repositories)).

Running the workflow by hand (`workflow_dispatch`) does all of this for a
branch except checking the version and drafting the release: a dry run of
the packaging.

## Repositories

rinchmon's apt repository and its dnf and zypper repository are served from
GitHub Pages, at <https://joeleaver.github.io/rinchmon/>, and built by
[`.github/workflows/repository.yml`](../.github/workflows/repository.yml)
whenever a release is published (and by hand: `workflow_dispatch`, whose
`deploy` input off makes it a dry run). The scripts it runs are in
[`packaging/repository/`](../packaging/repository).

### The site

The workflow keeps nothing between runs. It downloads the `.deb`s and
`.rpm`s of every published release that is not a pre-release
(`fetch-releases.sh`, each file checked against its release's
`SHA256SUMS`), and builds the whole site from them (`build-site.sh`):

| Path | What |
| --- | --- |
| `apt/pool/main/r/rinchmon/` | every `.deb` |
| `apt/dists/stable/main/binary-{amd64,arm64}/Packages{,.gz}` | their index, by `apt-ftparchive` |
| `apt/dists/stable/{Release,InRelease,Release.gpg}` | the indexes' hashes, signed |
| `rpm/{x86_64,aarch64}/` | every `.rpm`, signed with `rpmsign`, and `repodata/` by `createrepo_c`, with `repomd.xml.asc` |
| `key.asc` | the public key |
| `rinchmon.sources`, `rinchmon.repo`, `rinchmon-zypper.repo` | the files that add the repository, as the packages install them (`cargo xtask repo-files`) |
| `index.html` | how to add it ([`packaging/repository/index.html`](../packaging/repository/index.html)) |

The `.rpm`s are signed as copies: a release's own files never change. Every
time stamp in the site, the `Release` file's `Date` included, is the newest
package's build time, so the same releases give the same tree, all but the
signatures. The `Release` file has no `Valid-Until`: the site is rebuilt
only when a release is published, and an expiry would lapse in between.

Before it deploys, the workflow serves the site on the runner and, in
containers of Ubuntu 22.04, Debian 12 and 13, Fedora, AlmaLinux 10 and
openSUSE Tumbleweed on both architectures, adds the repository from the
site's own files and installs rinchmon from it with every signature
checked (`test-install.sh` and `check-install.sh`). It deploys only if all pass.
The same test runs locally against a site built with a throwaway key:

```bash
export GNUPGHOME=$(mktemp -d)
gpg --batch --passphrase '' --quick-generate-key 'test <test@invalid>' rsa4096 sign never
fpr=$(gpg --with-colons --list-secret-keys | awk -F: '$1 == "fpr" { print $10; exit }')
gpg --armor --export > "$GNUPGHOME/test.asc"
cargo xtask repo-files --key "$GNUPGHOME/test.asc" --out "$GNUPGHOME/config"
REPO_KEY_ID=$fpr packaging/repository/build-site.sh <dir of .deb and .rpm> "$GNUPGHOME/config" "$GNUPGHOME/site"
packaging/repository/test-install.sh debian:13 "$GNUPGHOME/site" "$fpr"
```

`build-site.sh` needs `apt-utils`, `createrepo-c`, `rpm` and `gnupg`, as
Ubuntu names them.

### The signing key

An RSA-4096 key with no expiry, "rinchmon package repository", fingerprint
`06B5695B06967379A1448D32664CE11A8D3DBD48`. Its secret half is only in the
secrets `REPO_SIGNING_KEY` (armored, with no passphrase) and
`REPO_SIGNING_KEY_FINGERPRINT` of the `repo-signing` environment, which
only `main` and tags `v*` may use. Only the job that signs declares that
environment, and it compiles nothing: `cargo xtask repo-files` and the
download of the releases run in a job before it, with no access to the
key, and reach it as an artifact. It imports the key into a keyring of its
own, stops `gpg-agent` and deletes the keyring when it ends, failed or not,
and and fails unless it is the key whose public half is
[`packaging/repository/key.asc`](../packaging/repository/key.asc) and
whose fingerprint the README and `index.html` show. Changing the key means
changing all of these together, and the packages carry the new key only
from the next release.

### Deploying

The `github-pages` and `repo-signing` environments decide which refs may
deploy and sign. A run started by a published release runs on its tag, so
both must allow tags `v*` as well as `main`.

The site changes only when the workflow runs. Deleting a release, or
turning it back into a draft or a pre-release, does not take its packages
off the site: run the workflow by hand afterwards, and the next site is
built without them.

### Packages that add the repository

From 0.1.1, the `.deb` and the `.rpm` add the repository themselves, as
Chrome's and VS Code's packages do, with no maintainer scripts. The files
are written by [`xtask/src/package/repo.rs`](../xtask/src/package/repo.rs),
and the site serves the same bytes, so a package installed where the
README's commands were run takes the files over without a question.

| Package | Installs | As |
| --- | --- | --- |
| `.deb` | `/etc/apt/sources.list.d/rinchmon.sources` (deb822, its key inside as `Signed-By`) | conffile |
| `.rpm` | `/etc/yum.repos.d/rinchmon.repo`, `/etc/zypp/repos.d/rinchmon.repo` (`gpgcheck=1`, `repo_gpgcheck=1`), and `/etc/pki/rpm-gpg/RPM-GPG-KEY-rinchmon` | `%config(noreplace)` |

- **Upgrade:** an unchanged file is replaced; one the user changed (say,
  `Enabled: no` or `enabled=0`) is kept, and dpkg asks or rpm puts the new
  one beside it as `.rpmnew`. So a new key arrives with the package, unless
  someone changed the key file by hand.
- **Removal:** dpkg keeps a conffile until the package is purged, so the
  apt source carries its own key: a keyring under `/usr/share/keyrings`
  would be removed with the package, leaving a source whose key is gone,
  and every `apt update` after it would fail. `apt purge` removes it. RPM
  removes the files with the package (a changed one is kept as `.rpmsave`,
  which neither dnf nor zypper reads). The key dnf or zypper imported into
  RPM's database stays, as every repository's does.
- **lintian:** Debian keeps apt sources for packages named `*-apt-source`,
  so lintian's `package-installs-apt-sources` is overridden in the package
  (`/usr/share/lintian/overrides/rinchmon`), with the reason.
- **An unreachable repository:** dnf skips it (`skip_if_unavailable`), so
  an outage of the site never stops a system's other updates. zypper has no
  such setting: its refresh warns that the repository could not be read
  (and exits 106), and goes on with the others.
- **zypper and the key:** zypper does not read `gpgkey` as a trusted key;
  on the first refresh it shows the key's fingerprint and asks whether to
  trust it. Answer yes once, or trust it beforehand with `sudo rpm --import
  /etc/pki/rpm-gpg/RPM-GPG-KEY-rinchmon` (as the README's commands do).
  `zypper --gpg-auto-import-keys refresh` also accepts it, but accepts any
  repository's new key without showing it, so the README does not use it.
  dnf reads `gpgkey`, and asks once before importing it (`-y` answers).

The release workflow's install tests check that an installed package
fetches the live repository with its own files and key, that the apt source
still works after `apt remove`, and that purging or erasing removes the
files. They need the live repository: deploy it (run the repository
workflow) before the first release, or dry run, that carries these files.

### Not yet

- **The AUR**: the workflow's PKGBUILD and `.SRCINFO` artifacts pushed to
  `aur.archlinux.org` for `rinchmon` and `rinchmon-bin`. The owner provides
  an AUR account, with its SSH key as an Actions secret.
- **Later, COPR and OBS**: they build from source without network access,
  so they need a source tarball with the crates vendored (`cargo vendor`)
  and an `.spec` that builds from it.

## The polkit helper

Actions that need root (ending another user's process, raising a
priority) will go through a small helper run by `pkexec`, decided on its
own. It goes into the same layout, so every format made from it gets the
helper at once:

- `libexec/rinchmon/rinchmon-helper`: the helper binary. `cargo xtask dist`
  will build it with `rinchmon` and install it at 0755, which is new code
  in `dist.rs`. Arch puts such helpers in `lib/rinchmon/` instead, so the
  install directory becomes an option of `dist` that the PKGBUILDs set.
- `share/polkit-1/actions/io.github.joeleaver.rinchmon.policy`: its polkit
  action, under `assets/polkit-1/actions/`, which `dist` installs to
  `share/` as it does every asset, with no code.

The packages would then recommend or depend on polkit's `pkexec`, under
each distribution's package name for it. Nothing in the packages is
privileged until then: no setuid file, no file capability.

## Running from source after installing

Until rinchmon has a system-wide desktop entry, rinch writes a hidden one
(`NoDisplay=true`, `X-Rinch-Stub=true`) to
`~/.local/share/applications/io.github.joeleaver.rinchmon.desktop` when the
window opens, so that Wayland compositors find its icon. That user entry
takes precedence over the package's, so on a machine where rinchmon was run
before it was installed, it stays hidden from the application menu after
installing. rinch does not yet remove its stub once a system entry exists;
until it does, delete that file by hand.
