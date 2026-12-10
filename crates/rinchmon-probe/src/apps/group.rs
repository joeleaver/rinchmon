//! Which group a process's cgroup puts it in: a pure function of the
//! cgroup's path.
//!
//! The names it knows are the ones systemd defines, not any one system's:
//! `user-<uid>.slice`, `user@<uid>.service`, `session-<n>.scope`,
//! `init.scope` and `app.slice` (`systemd.special(7)`, and systemd's
//! "Desktop Environment Integration" for `app.slice` and the `app-*`
//! units). The uid is read from the path, whichever it is. A path systemd
//! did not make, such as the `/openrc.<service>` of `OpenRC`, is no unit.

/// What sort of group a systemd unit is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UnitKind {
    /// An app the user started, in `user@<uid>.service/app.slice`.
    App,
    /// Any other unit of a user's systemd: the desktop's own services
    /// (`session.slice`, `background.slice`), the manager itself
    /// (`init.scope`), and slices of the user's own.
    UserService,
    /// A login session (`user-<uid>.slice/session-<n>.scope`): what was
    /// started outside the user's systemd, such as the display manager's
    /// session.
    Login,
    /// A unit of the system's systemd (`system.slice` and the like).
    System,
}

/// The group a cgroup path puts its processes in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grouping<'a> {
    /// The systemd unit `unit`, whose cgroup is `cgroup` (the start of the
    /// process's path, up to and including the unit). Processes in cgroups
    /// below a unit's are in the unit.
    Unit {
        /// The unit's cgroup path.
        cgroup: &'a str,
        /// The unit's name, such as `app-org.kde.konsole-2574662.scope`.
        unit: &'a str,
        /// What sort of unit it is.
        kind: UnitKind,
    },
    /// A transient scope made by `systemd-run --scope` (`run-*.scope`):
    /// its processes belong with the process that started them.
    Transient,
    /// No unit: the root cgroup, or a path systemd did not make. The
    /// process is grouped by its parents instead.
    None,
}

/// The group the cgroup path `path` (from the v2 hierarchy, or systemd's
/// own on cgroup v1) puts its processes in.
///
/// The unit is the first `.service` or `.scope` in the path, below the
/// user's manager (`user@<uid>.service`) when the path is under one.
#[must_use]
pub fn grouping(path: &str) -> Grouping<'_> {
    let mut offset = 0;
    let mut user_manager = false;
    let mut slice_below_manager = None;
    for component in path.split('/') {
        let end = offset + component.len();
        offset = end + 1;
        if component.is_empty() {
            continue;
        }
        if !user_manager && is_user_manager(component) {
            user_manager = true;
            continue;
        }
        // A unit's type is what follows its last dot; systemd's names are
        // case-sensitive.
        let unit_type = component.rsplit_once('.').map(|(_, unit_type)| unit_type);
        match unit_type {
            Some("slice") => {
                if user_manager && slice_below_manager.is_none() {
                    slice_below_manager = Some(component);
                }
                continue;
            }
            Some("service" | "scope") => {}
            _ => continue,
        }
        let scope = unit_type == Some("scope");
        if scope && component.starts_with("run-") {
            return Grouping::Transient;
        }
        let kind = if user_manager {
            if slice_below_manager == Some("app.slice") {
                UnitKind::App
            } else {
                UnitKind::UserService
            }
        } else if scope && component.starts_with("session-") {
            UnitKind::Login
        } else {
            UnitKind::System
        };
        return Grouping::Unit {
            cgroup: &path[..end],
            unit: component,
            kind,
        };
    }
    Grouping::None
}

/// Whether `component` is a user's systemd manager, `user@<uid>.service`.
fn is_user_manager(component: &str) -> bool {
    component
        .strip_prefix("user@")
        .and_then(|rest| rest.strip_suffix(".service"))
        .is_some_and(|uid| !uid.is_empty() && uid.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const USER: &str = "/user.slice/user-1000.slice/user@1000.service";

    fn unit(path: &str) -> (String, &str, UnitKind) {
        match grouping(path) {
            Grouping::Unit { cgroup, unit, kind } => (cgroup.to_owned(), unit, kind),
            other => panic!("{path} is {other:?}"),
        }
    }

    #[test]
    fn apps_are_units_in_the_app_slice() {
        // Paths as captured on the dev machine.
        let path = format!("{USER}/app.slice/app-com.anthropic.Claude-1507891.scope");
        assert_eq!(
            unit(&path),
            (
                path.clone(),
                "app-com.anthropic.Claude-1507891.scope",
                UnitKind::App
            )
        );
        let path = format!("{USER}/app.slice/app-google\\x2dchrome@f23281ee.service");
        assert_eq!(unit(&path).2, UnitKind::App);
    }

    #[test]
    fn a_cgroup_below_a_unit_is_in_the_unit() {
        let unit_path = format!("{USER}/app.slice/app-flatpak-com.example.App-12.scope");
        let path = format!("{unit_path}/sub/deeper");
        assert_eq!(unit(&path).0, unit_path);
    }

    #[test]
    fn other_user_units_are_services() {
        for slice in [
            "session.slice/plasma-kwin_wayland.service",
            "background.slice/plasma-krunner.service",
            "builds.slice/builds-ci.slice/runner@1.service",
            "init.scope",
        ] {
            let path = format!("{USER}/{slice}");
            assert_eq!(unit(&path).2, UnitKind::UserService, "{path}");
        }
    }

    #[test]
    fn system_units_and_logins() {
        assert_eq!(
            unit("/system.slice/system-cups.slice/cups.service"),
            (
                "/system.slice/system-cups.slice/cups.service".to_owned(),
                "cups.service",
                UnitKind::System
            )
        );
        assert_eq!(unit("/init.scope").2, UnitKind::System);
        assert_eq!(
            unit("/user.slice/user-1000.slice/session-1.scope").2,
            UnitKind::Login
        );
    }

    #[test]
    fn transient_scopes_and_the_root_have_no_group_of_their_own() {
        let path = format!("{USER}/app.slice/run-p2524743-i6727918.scope");
        assert_eq!(grouping(&path), Grouping::Transient);
        assert_eq!(grouping("/"), Grouping::None);
        assert_eq!(grouping(""), Grouping::None);
        assert_eq!(grouping("/user.slice"), Grouping::None);
    }
}
