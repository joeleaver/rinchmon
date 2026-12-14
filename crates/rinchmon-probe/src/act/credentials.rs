//! Who acts, and on whom: rinchmon's own credentials and a process's, from
//! the files under `/proc`, parsed by pure functions.

use crate::error::ParseError;
use crate::parse::counter;

/// `CAP_KILL`'s bit (`include/uapi/linux/capability.h`): send any signal
/// to any process.
const CAP_KILL: u32 = 5;

/// `CAP_SYS_NICE`'s bit: change any process's priority, in either
/// direction.
const CAP_SYS_NICE: u32 = 23;

/// A process's user ids, from the `Uid:` line of `/proc/<pid>/status`, as
/// the reader's user namespace numbers them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Uids {
    /// The real user id: who started it.
    pub real: u32,
    /// The effective user id: whose rights it uses.
    pub effective: u32,
    /// The saved set-user-id: the id it may switch back to.
    pub saved: u32,
}

/// Parses the `Uid:` line of `/proc/<pid>/status`: the real, effective,
/// saved and file-system ids.
///
/// # Errors
///
/// A [`ParseError`] naming the line, when the line is missing or an id is
/// not a number.
pub fn parse_uids(status: &str) -> Result<Uids, ParseError> {
    let (number, value) = line(status, "Uid")?;
    let mut ids = value.split_ascii_whitespace();
    let mut next = |name| {
        counter(ids.next(), number, name).and_then(|id| {
            u32::try_from(id).map_err(|_| ParseError::new(number, format!("`{name}` is too big")))
        })
    };
    Ok(Uids {
        real: next("real uid")?,
        effective: next("effective uid")?,
        saved: next("saved uid")?,
    })
}

/// Parses the `CapEff:` line of `/proc/<pid>/status`: the capabilities in
/// effect, one bit each, in hexadecimal.
///
/// # Errors
///
/// A [`ParseError`] naming the line, when the line is missing or not
/// hexadecimal.
pub fn parse_effective_capabilities(status: &str) -> Result<u64, ParseError> {
    hexadecimal(status, "CapEff")
}

/// The signals a process handles, from its `/proc/<pid>/status` (its
/// `SigCgt` line): bit `n - 1` set when it has a handler for signal `n`.
///
/// # Errors
///
/// A [`ParseError`] naming the line, when the line is missing or not
/// hexadecimal.
pub fn parse_caught_signals(status: &str) -> Result<u64, ParseError> {
    hexadecimal(status, "SigCgt")
}

/// How many threads a process has, from its `/proc/<pid>/status` (its
/// `Threads` line). A main thread that has ended still counts while
/// another runs: the process is collected only once all have ended.
///
/// # Errors
///
/// A [`ParseError`] naming the line, when the line is missing or not a
/// number.
pub fn parse_threads(status: &str) -> Result<u32, ParseError> {
    let (number, value) = line(status, "Threads")?;
    value
        .trim()
        .parse()
        .map_err(|_| ParseError::new(number, "`Threads` is not a number"))
}

/// The hexadecimal mask on `status`'s `key` line.
fn hexadecimal(status: &str, key: &str) -> Result<u64, ParseError> {
    let (number, value) = line(status, key)?;
    u64::from_str_radix(value.trim(), 16)
        .map_err(|_| ParseError::new(number, format!("`{key}` is not hexadecimal")))
}

/// The line of `status` that starts `key:`, with its 1-based number and
/// what follows the colon.
fn line<'a>(status: &'a str, key: &str) -> Result<(usize, &'a str), ParseError> {
    status
        .lines()
        .enumerate()
        .find_map(|(index, line)| {
            let (name, value) = line.split_once(':')?;
            (name == key).then_some((index + 1, value))
        })
        .ok_or_else(|| ParseError::new(1, format!("no `{key}` line")))
}

/// Whether `uid_map`, the contents of `/proc/self/uid_map`, is the initial
/// user namespace's: every id mapped to itself (`user_namespaces(7)`).
///
/// A namespace made by a privileged process could map itself the same way;
/// its capabilities would then be taken as the whole system's, and an
/// action they do not reach would fail with `EPERM`, which is shown.
#[must_use]
pub fn is_initial_user_namespace(uid_map: &str) -> bool {
    let mut lines = uid_map.lines();
    let whole = lines
        .next()
        .is_some_and(|line| line.split_ascii_whitespace().eq(["0", "0", "4294967295"]));
    whole && lines.next().is_none()
}

/// The rights rinchmon acts with.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Credentials {
    /// Its own pid, as its pid namespace numbers it.
    pub pid: u32,
    /// Its user ids.
    pub uids: Uids,
    /// Its session's id.
    pub session: u32,
    /// Whether it holds `CAP_KILL` over every process: in effect, and in
    /// the initial user namespace.
    pub cap_kill: bool,
    /// Whether it holds `CAP_SYS_NICE` over every process, likewise.
    pub cap_sys_nice: bool,
}

impl Credentials {
    /// Its credentials from its own `status`, its pid and session id
    /// (from its `stat`) and its `uid_map`.
    ///
    /// A capability counts only in the initial user namespace: one held in
    /// another reaches only that namespace's processes (`CAP_KILL`) or none
    /// (`CAP_SYS_NICE`, which `setpriority(2)` checks in the initial one),
    /// and which processes those are is not known here.
    ///
    /// # Errors
    ///
    /// A [`ParseError`] when `status` lacks its `Uid` or `CapEff` line.
    pub fn parse(
        status: &str,
        (pid, session): (u32, u32),
        uid_map: &str,
    ) -> Result<Self, ParseError> {
        let uids = parse_uids(status)?;
        let capabilities = parse_effective_capabilities(status)?;
        let global = is_initial_user_namespace(uid_map);
        let has = |bit: u32| global && capabilities & (1 << bit) != 0;
        Ok(Self {
            pid,
            uids,
            session,
            cap_kill: has(CAP_KILL),
            cap_sys_nice: has(CAP_SYS_NICE),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A status as the kernel writes it, cut to the lines read here.
    const STATUS: &str = "Name:\tsleep\nUid:\t1000\t1001\t1002\t1003\n\
                          Gid:\t1000\t1000\t1000\t1000\nCapInh:\t0000000000000000\n\
                          CapPrm:\t0000000000000000\nCapEff:\t0000000000800020\n\
                          Threads:\t3\nSigCgt:\t0000000000004001\n";

    const INITIAL: &str = "         0          0 4294967295\n";

    #[test]
    fn uids_are_real_effective_and_saved() {
        let uids = parse_uids(STATUS).expect("a Uid line");
        assert_eq!(
            uids,
            Uids {
                real: 1000,
                effective: 1001,
                saved: 1002
            }
        );
    }

    #[test]
    fn a_missing_or_bad_uid_line_says_so() {
        assert_eq!(
            parse_uids("Name:\tx\n"),
            Err(ParseError::new(1, "no `Uid` line"))
        );
        let short = "Name:\tx\nUid:\t1000\n";
        assert_eq!(
            parse_uids(short),
            Err(ParseError::new(2, "`effective uid` is missing"))
        );
    }

    #[test]
    fn capabilities_count_only_in_the_initial_namespace() {
        let me = Credentials::parse(STATUS, (42, 7), INITIAL).expect("credentials");
        assert!(me.cap_kill && me.cap_sys_nice);
        assert_eq!((me.pid, me.session), (42, 7));
        // A container's root: its capabilities reach only its namespace.
        let nested = "         0     100000      65536\n";
        let me = Credentials::parse(STATUS, (42, 7), nested).expect("credentials");
        assert!(!me.cap_kill && !me.cap_sys_nice);
    }

    #[test]
    fn an_ordinary_user_has_no_capabilities() {
        let status = STATUS.replace("0000000000800020", "0000000000000000");
        let me = Credentials::parse(&status, (42, 1), INITIAL).expect("credentials");
        assert!(!me.cap_kill && !me.cap_sys_nice);
    }

    #[test]
    fn threads_and_caught_signals_are_read() {
        assert_eq!(parse_threads(STATUS), Ok(3));
        // SIGHUP (1) and SIGTERM (15).
        assert_eq!(parse_caught_signals(STATUS), Ok((1 << 0) | (1 << 14)));
        assert_eq!(
            parse_threads("Threads:\tmany\n"),
            Err(ParseError::new(1, "`Threads` is not a number"))
        );
        assert_eq!(
            parse_caught_signals("SigCgt:\tzz\n"),
            Err(ParseError::new(1, "`SigCgt` is not hexadecimal"))
        );
    }

    #[test]
    fn only_the_whole_identity_map_is_initial() {
        assert!(is_initial_user_namespace(INITIAL));
        assert!(!is_initial_user_namespace("0 0 4294967295\n1 1 1\n"));
        assert!(!is_initial_user_namespace("0 1000 1\n"));
        assert!(!is_initial_user_namespace(""));
    }
}
