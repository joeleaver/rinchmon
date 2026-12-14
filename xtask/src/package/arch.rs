//! The machine architectures packages are made for, by each format's name.

use crate::error::Error;

/// One architecture, as Rust, Debian and RPM name it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Arch {
    /// Rust's name (`std::env::consts::ARCH`), used in the tarball's name and
    /// by Arch Linux.
    pub(crate) rust: &'static str,
    /// Debian's name (`dpkg --print-architecture`).
    pub(crate) deb: &'static str,
    /// RPM's name (`rpm --eval %_arch`).
    pub(crate) rpm: &'static str,
}

impl Arch {
    /// The architecture this task was built for, which is the one the
    /// binary it builds runs on.
    pub(crate) fn host() -> Result<Self, Error> {
        Self::named(std::env::consts::ARCH, cfg!(target_endian = "little"))
    }

    /// The architecture Rust calls `rust`, of the given byte order. Only
    /// 64-bit architectures are listed: RPM's library dependencies are
    /// spelled for them (`()(64bit)`, in `rpm.rs`).
    pub(crate) fn named(rust: &'static str, little_endian: bool) -> Result<Self, Error> {
        let (deb, rpm) = match (rust, little_endian) {
            ("x86_64", true) => ("amd64", "x86_64"),
            ("aarch64", true) => ("arm64", "aarch64"),
            ("riscv64", true) => ("riscv64", "riscv64"),
            ("loongarch64", true) => ("loong64", "loongarch64"),
            ("powerpc64", true) => ("ppc64el", "ppc64le"),
            ("s390x", false) => ("s390x", "s390x"),
            _ => return Err(Error::UnsupportedArch(rust)),
        };
        Ok(Self { rust, deb, rpm })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_format_has_its_own_name() {
        let arm = Arch::named("aarch64", true).unwrap();
        assert_eq!(
            (arm.rust, arm.deb, arm.rpm),
            ("aarch64", "arm64", "aarch64")
        );
        let power = Arch::named("powerpc64", true).unwrap();
        assert_eq!((power.deb, power.rpm), ("ppc64el", "ppc64le"));
    }

    #[test]
    fn an_architecture_not_set_up_is_an_error() {
        assert!(matches!(
            Arch::named("powerpc64", false),
            Err(Error::UnsupportedArch(_))
        ));
        assert!(matches!(
            Arch::named("x86", true),
            Err(Error::UnsupportedArch(_))
        ));
        assert!(
            Arch::host().is_ok(),
            "the machine running the tests can be packaged for"
        );
    }
}
