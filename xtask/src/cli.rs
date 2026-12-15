//! Reading `cargo xtask`'s command line.

use std::ffi::OsString;
use std::path::PathBuf;

use crate::package::Format;

/// How to run `cargo xtask`.
pub(crate) const USAGE: &str = "\
usage: cargo xtask <task>

tasks:
  check-file-sizes                         fail if a Rust source file is too long
  dist [--prefix DIR] [--destdir DIR]      build release and install the layout
                                           (prefix /usr, destdir target/stage)
  package [--out DIR] [deb|rpm|tar ...]    make packages from the layout
                                           (all three, in target/packages)
  check-release TAG                        fail unless TAG and everything that
                                           names the version agree
  repo-files --out DIR [--key FILE]        write the package repository's
                                           config files for its site (key
                                           packaging/repository/key.asc)";

/// A task and its options.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Task {
    /// `check-file-sizes`.
    CheckFileSizes,
    /// `dist`.
    Dist {
        /// `--prefix`, if given.
        prefix: Option<PathBuf>,
        /// `--destdir`, if given.
        destdir: Option<PathBuf>,
    },
    /// `package`.
    Package {
        /// `--out`, if given.
        out: Option<PathBuf>,
        /// The formats named, or all of them.
        formats: Vec<Format>,
    },
    /// `check-release`.
    CheckRelease {
        /// The tag.
        tag: String,
    },
    /// `repo-files`.
    RepoFiles {
        /// `--out`.
        out: PathBuf,
        /// `--key`, if given.
        key: Option<PathBuf>,
    },
}

/// The task `args` (without the program's name) ask for, or why they are
/// not one.
pub(crate) fn parse(args: Vec<OsString>) -> Result<Task, String> {
    let mut args = args.into_iter().map(|arg| {
        arg.into_string()
            .map_err(|arg| format!("not UTF-8: {}", arg.to_string_lossy()))
    });
    let task = args.next().transpose()?.ok_or("no task given")?;
    match task.as_str() {
        "check-file-sizes" => {
            let rest: Vec<_> = args.collect::<Result<_, _>>()?;
            no_more(&rest)?;
            Ok(Task::CheckFileSizes)
        }
        "dist" => {
            let (mut prefix, mut destdir) = (None, None);
            while let Some(flag) = args.next().transpose()? {
                match flag.as_str() {
                    "--prefix" => prefix = Some(value_of(&mut args, &flag)?),
                    "--destdir" => destdir = Some(value_of(&mut args, &flag)?),
                    _ => return Err(format!("unknown option {flag:?}")),
                }
            }
            Ok(Task::Dist { prefix, destdir })
        }
        "package" => {
            let (mut out, mut formats) = (None, Vec::new());
            while let Some(arg) = args.next().transpose()? {
                if arg == "--out" {
                    out = Some(value_of(&mut args, &arg)?);
                } else {
                    let format = arg.parse()?;
                    if !formats.contains(&format) {
                        formats.push(format);
                    }
                }
            }
            if formats.is_empty() {
                formats = Format::ALL.to_vec();
            }
            Ok(Task::Package { out, formats })
        }
        "check-release" => {
            let tag = args
                .next()
                .transpose()?
                .ok_or("check-release needs a tag")?;
            let rest: Vec<_> = args.collect::<Result<_, _>>()?;
            no_more(&rest)?;
            Ok(Task::CheckRelease { tag })
        }
        "repo-files" => {
            let (mut out, mut key) = (None, None);
            while let Some(flag) = args.next().transpose()? {
                match flag.as_str() {
                    "--out" => out = Some(value_of(&mut args, &flag)?),
                    "--key" => key = Some(value_of(&mut args, &flag)?),
                    _ => return Err(format!("unknown option {flag:?}")),
                }
            }
            let out = out.ok_or("repo-files needs --out")?;
            Ok(Task::RepoFiles { out, key })
        }
        _ => Err(format!("unknown task {task:?}")),
    }
}

fn value_of(
    args: &mut impl Iterator<Item = Result<String, String>>,
    flag: &str,
) -> Result<PathBuf, String> {
    match args.next().transpose()? {
        Some(value) => Ok(PathBuf::from(value)),
        None => Err(format!("{flag} needs a value")),
    }
}

fn no_more(rest: &[String]) -> Result<(), String> {
    match rest.first() {
        Some(extra) => Err(format!("unexpected argument {extra:?}")),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_words(line: &str) -> Result<Task, String> {
        parse(line.split_whitespace().map(OsString::from).collect())
    }

    #[test]
    fn dist_takes_a_prefix_and_a_destdir() {
        assert_eq!(
            parse_words("dist --prefix /usr/local --destdir /tmp/x"),
            Ok(Task::Dist {
                prefix: Some("/usr/local".into()),
                destdir: Some("/tmp/x".into()),
            })
        );
        assert_eq!(
            parse_words("dist"),
            Ok(Task::Dist {
                prefix: None,
                destdir: None
            })
        );
        assert!(parse_words("dist --prefix").is_err());
        assert!(parse_words("dist --bogus").is_err());
    }

    #[test]
    fn package_makes_every_format_unless_told() {
        assert_eq!(
            parse_words("package"),
            Ok(Task::Package {
                out: None,
                formats: Format::ALL.to_vec()
            })
        );
        assert_eq!(
            parse_words("package deb --out d deb"),
            Ok(Task::Package {
                out: Some("d".into()),
                formats: vec![Format::Deb]
            })
        );
        assert!(parse_words("package zip").is_err());
    }

    #[test]
    fn other_tasks() {
        assert_eq!(parse_words("check-file-sizes"), Ok(Task::CheckFileSizes));
        assert!(parse_words("check-file-sizes extra").is_err());
        assert_eq!(
            parse_words("check-release v1.0.0"),
            Ok(Task::CheckRelease {
                tag: "v1.0.0".into()
            })
        );
        assert!(parse_words("check-release").is_err());
        assert_eq!(
            parse_words("repo-files --out site --key k.asc"),
            Ok(Task::RepoFiles {
                out: "site".into(),
                key: Some("k.asc".into())
            })
        );
        assert!(parse_words("repo-files").is_err());
        assert!(parse_words("repo-files --out").is_err());
        assert!(parse_words("").is_err());
        assert!(parse_words("nonsense").is_err());
    }
}
