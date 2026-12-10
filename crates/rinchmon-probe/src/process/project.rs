//! The project a working folder belongs to, named the way people think of
//! it: the repository, and the worktree when it is not the main one.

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
///   folder, and the worktree by its own. A folder `/src/rinch/.claude/
///   worktrees/lucid-liskov` whose `.git` says `gitdir:
///   /src/rinch/.git/worktrees/lucid-liskov` is `rinch`, worktree
///   `lucid-liskov`.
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
