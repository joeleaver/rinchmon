//! The project a working folder belongs to, named the way people think of
//! it: the repository, and the worktree when it is not the main one.

use std::ffi::OsStr;
use std::io::ErrorKind;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use crate::source::Source;

/// The git repository a folder is in, as the reader found it walking up
/// from the folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RepoRoot<'a> {
    /// The folder that holds the repository's `.git`.
    pub root: &'a str,
    /// What its `.git` holds when it is a file rather than a folder: the
    /// line `gitdir: <path>` of a linked worktree or a submodule. `None`
    /// for a main worktree.
    pub git_file: Option<&'a str>,
}

/// A project: a repository, and which of its worktrees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    /// The repository's name: the folder of its main worktree.
    pub name: String,
    /// The linked worktree's name, its folder's; `None` for the main
    /// worktree.
    pub worktree: Option<String>,
}

/// The project of the working folder whose repository is `repo`: `None`
/// outside any repository.
///
/// - A main worktree is named by its folder: `/src/rinch` is `rinch`.
/// - A linked worktree's `.git` file points into the main repository's
///   `.git/worktrees/`: the project is named by the main repository's
///   folder, and the worktree by its own, wherever it is. A folder
///   `/work/fix-x` whose `.git` says `gitdir: /src/rinch/.git/worktrees/fix-x`
///   is `rinch`, worktree `fix-x`.
/// - A submodule's `.git` file points into its parent's `.git/modules/`:
///   it is a project of its own, named by its folder.
#[must_use]
pub fn project_of(repo: Option<RepoRoot<'_>>) -> Option<Project> {
    let repo = repo?;
    let folder = last_component(repo.root)?;
    let main = repo
        .git_file
        .and_then(|text| text.trim().strip_prefix("gitdir:"))
        .and_then(|gitdir| {
            let (main_git, _worktree) = gitdir.trim().rsplit_once("/worktrees/")?;
            last_component(main_git.strip_suffix("/.git")?)
        });
    Some(match main {
        Some(main) => Project {
            name: main.to_owned(),
            worktree: Some(folder.to_owned()),
        },
        None => Project {
            name: folder.to_owned(),
            worktree: None,
        },
    })
}

/// The last component of a path, without trailing slashes: `None` for the
/// root.
fn last_component(path: &str) -> Option<&str> {
    let path = path.trim_end_matches('/');
    let name = path.rsplit('/').next()?;
    (!name.is_empty()).then_some(name)
}

/// The git repository the working folder `cwd` of process `pid` is in, as
/// the kernel wrote the folder (any bytes): the nearest folder at or above
/// it that holds `.git`, named as the kernel names it, and what that `.git`
/// holds when it is a file. Looked up only when a working folder changes,
/// so it may allocate.
///
/// The folder is looked up through the process's own root
/// (`/proc/<pid>/root`), so a process in a container is looked up in its
/// container. The kernel writes the folder as seen from the reader's root:
/// for a process in another mount namespace that is a path inside its
/// root, and for one chrooted below the reader's root it is a path here
/// that starts with that root's, which is taken off. A folder that has
/// been deleted (the kernel adds ` (deleted)` to the link) is in no
/// repository.
///
/// A repository at the process's home folder or above it (`HOME` in the
/// environment it started with, `/proc/<pid>/environ`), or at `/`, is
/// none: a home folder kept in git would otherwise make everything under
/// it a project. Another user's environment cannot be read without
/// privilege, so for their processes only the rule for `/` applies.
pub(super) fn find_repo(source: &Source, pid: u32, cwd: &[u8]) -> Option<(String, Option<String>)> {
    if cwd.ends_with(b" (deleted)") {
        return None;
    }
    let root = source.proc_path(format!("{pid}/root"));
    let root_text = std::fs::read_link(&root).ok()?;
    let chrooted = root_text != Path::new("/");
    let inside = match cwd.strip_prefix(root_text.as_os_str().as_bytes()) {
        Some([]) if chrooted => b"/".as_slice(),
        Some(rest) if chrooted && rest.starts_with(b"/") => rest,
        _ => cwd,
    };
    let named = Path::new(OsStr::from_bytes(cwd)).ancestors();
    for (dir, name) in Path::new(OsStr::from_bytes(inside)).ancestors().zip(named) {
        let relative = dir.strip_prefix("/").unwrap_or(dir);
        let git = root.join(relative).join(".git");
        let git_file = match std::fs::symlink_metadata(&git) {
            Ok(meta) if meta.is_dir() => None,
            Ok(meta) if meta.is_file() => Some(std::fs::read_to_string(&git).ok()?),
            Ok(_) => continue,
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            // A folder that cannot be searched hides whether it is a
            // repository: no project, rather than a wrong one above it.
            Err(_) => return None,
        };
        // `HOME` is a path inside the process's root, as `dir` is.
        if at_or_above_home(dir, home(source, pid).as_deref()) {
            return None;
        }
        return Some((name.to_string_lossy().into_owned(), git_file));
    }
    None
}

/// Whether a repository at `root` holds the home folder `home`, or is the
/// root of the file system.
fn at_or_above_home(root: &Path, home: Option<&Path>) -> bool {
    root == Path::new("/") || home.is_some_and(|home| home.starts_with(root))
}

/// The home folder process `pid` started with: `HOME` in its environment.
fn home(source: &Source, pid: u32) -> Option<std::path::PathBuf> {
    let environ = std::fs::read(source.proc_path(format!("{pid}/environ"))).ok()?;
    environ
        .split(|&byte| byte == 0)
        .find_map(|entry| entry.strip_prefix(b"HOME="))
        .filter(|home| home.starts_with(b"/"))
        .map(|home| Path::new(OsStr::from_bytes(home)).to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[expect(
        clippy::unnecessary_wraps,
        reason = "it builds what `project_of` returns, to compare with it"
    )]
    fn project(name: &str, worktree: Option<&str>) -> Option<Project> {
        Some(Project {
            name: name.to_owned(),
            worktree: worktree.map(str::to_owned),
        })
    }

    #[test]
    fn outside_a_repository_there_is_no_project() {
        assert_eq!(project_of(None), None);
        let root = RepoRoot {
            root: "/",
            git_file: None,
        };
        assert_eq!(project_of(Some(root)), None);
    }

    #[test]
    fn a_main_worktree_is_named_by_its_folder() {
        let repo = RepoRoot {
            root: "/home/user/dev/rinchmon",
            git_file: None,
        };
        assert_eq!(project_of(Some(repo)), project("rinchmon", None));
    }

    #[test]
    fn a_linked_worktree_is_named_by_its_main_repository() {
        // As captured on the dev machine, the home folder renamed.
        let repo = RepoRoot {
            root: "/home/user/dev/rinch/.claude/worktrees/lucid-liskov-d3ba52",
            git_file: Some("gitdir: /home/user/dev/rinch/.git/worktrees/lucid-liskov-d3ba52\n"),
        };
        assert_eq!(
            project_of(Some(repo)),
            project("rinch", Some("lucid-liskov-d3ba52"))
        );
        // `git worktree add ../rinch-fix` beside the main one.
        let beside = RepoRoot {
            root: "/src/rinch-fix",
            git_file: Some("gitdir: /src/rinch/.git/worktrees/rinch-fix1"),
        };
        assert_eq!(
            project_of(Some(beside)),
            project("rinch", Some("rinch-fix"))
        );
    }

    #[test]
    fn a_submodule_is_a_project_of_its_own() {
        let repo = RepoRoot {
            root: "/src/app/vendor/lib",
            git_file: Some("gitdir: ../../.git/modules/vendor/lib"),
        };
        assert_eq!(project_of(Some(repo)), project("lib", None));
    }
}
