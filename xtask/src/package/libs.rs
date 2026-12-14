//! The shared libraries rinchmon opens at run time, and the packages that
//! provide them.
//!
//! The libraries the binary links are found by each format's own tool
//! (`dpkg-shlibdeps`, RPM's dependency generator, `namcap`). These are the
//! ones its dependencies open with `dlopen` instead, which no tool can see:
//! winit opens the Wayland, X11 and xkbcommon libraries, and wgpu the
//! Vulkan loader.
//!
//! How the list was found (2026-12-14): the sonames the binary names
//! (`strings target/dist/rinchmon | grep -oE 'lib[^ ]+\.so[.0-9]*'`), then
//! which of them it loads, from `/proc/<pid>/maps` and
//! `LD_DEBUG=files` ("dynamically loaded by"), on Wayland and on X11, with
//! the GPU and the software renderer. On Wayland it ran with the X11
//! libraries made unloadable, so they are not needed there. Debian's
//! package names are `dpkg -S` of each library. Libraries those libraries
//! link (`libxcb-xkb`, `libXext`) come with their packages and are not
//! listed. `libEGL` and `libwayland-egl` are named but never loaded: wgpu
//! uses Vulkan, and rinch falls back to software, not GL.
//! `libnvidia-ml.so.1` comes with NVIDIA's driver, is opened only where an
//! NVIDIA card is (the README's "GPUs"), and is no dependency.
//!
//! The Arch packages' `depends` and `optdepends` are written in
//! `packaging/arch/*/PKGBUILD`; a test checks they agree with this list.

/// When the app needs a library.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Need {
    /// Whatever the session: a dependency.
    Always,
    /// To open its window on Wayland: recommended.
    Wayland,
    /// To open its window on X11: recommended.
    X11,
    /// To draw on the GPU, without which it draws in software: recommended.
    Gpu,
}

/// A library rinchmon opens at run time.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Library {
    /// Its soname, as the binary asks for it.
    pub(crate) soname: &'static str,
    /// The Debian and Ubuntu package that provides it.
    pub(crate) deb: &'static str,
    /// The Arch Linux package that provides it.
    pub(crate) arch: &'static str,
    /// When it is needed.
    pub(crate) need: Need,
}

/// Every library rinchmon opens at run time.
pub(crate) const OPENED: &[Library] = &[
    lib(
        "libxkbcommon.so.0",
        "libxkbcommon0",
        "libxkbcommon",
        Need::Always,
    ),
    lib(
        "libwayland-client.so.0",
        "libwayland-client0",
        "wayland",
        Need::Wayland,
    ),
    lib("libX11.so.6", "libx11-6", "libx11", Need::X11),
    lib("libX11-xcb.so.1", "libx11-xcb1", "libx11", Need::X11),
    lib("libxcb.so.1", "libxcb1", "libxcb", Need::X11),
    lib(
        "libxkbcommon-x11.so.0",
        "libxkbcommon-x11-0",
        "libxkbcommon-x11",
        Need::X11,
    ),
    lib("libXi.so.6", "libxi6", "libxi", Need::X11),
    lib("libXrandr.so.2", "libxrandr2", "libxrandr", Need::X11),
    lib("libXfixes.so.3", "libxfixes3", "libxfixes", Need::X11),
    lib(
        "libvulkan.so.1",
        "libvulkan1",
        "vulkan-icd-loader",
        Need::Gpu,
    ),
];

const fn lib(soname: &'static str, deb: &'static str, arch: &'static str, need: Need) -> Library {
    Library {
        soname,
        deb,
        arch,
        need,
    }
}

/// The package names `name` picks from the libraries [`OPENED`] that are
/// needed (`required`) or only recommended (`!required`), in order, each
/// once.
pub(crate) fn packages(
    required: bool,
    name: impl Fn(&Library) -> &'static str,
) -> Vec<&'static str> {
    let mut names = Vec::new();
    for library in OPENED {
        let name = name(library);
        if (library.need == Need::Always) == required && !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_package_that_provides_two_libraries_is_named_once() {
        let arch = packages(false, |l| l.arch);
        assert_eq!(arch.iter().filter(|&&p| p == "libx11").count(), 1);
        assert_eq!(packages(true, |l| l.deb), ["libxkbcommon0"]);
        assert!(packages(false, |l| l.deb).contains(&"libvulkan1"));
    }
}
