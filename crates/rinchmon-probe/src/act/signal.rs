//! The standard signals a person can send a process, by name: their
//! numbers differ between architectures (`signal(7)`), so each is the
//! platform's own constant.

use std::fmt;

/// What a signal does to a process that neither handles, blocks nor
/// ignores it: its default action (`signal(7)`, "Standard signals").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Effect {
    /// The process ends.
    Ends,
    /// The process ends, and may leave a core dump.
    EndsWithCore,
    /// The process stops until it is continued.
    Stops,
    /// A stopped process continues.
    Continues,
    /// Nothing happens.
    Ignored,
}

/// A standard signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Sig {
    /// `SIGHUP`: its terminal hung up, or (by convention for a daemon)
    /// reload its configuration.
    Hup,
    /// `SIGINT`: interrupt, as Ctrl+C at a terminal.
    Int,
    /// `SIGQUIT`: quit, as Ctrl+\ at a terminal.
    Quit,
    /// `SIGILL`: an illegal instruction.
    Ill,
    /// `SIGTRAP`: a trace or breakpoint trap.
    Trap,
    /// `SIGABRT`: abort, as `abort(3)` raises.
    Abrt,
    /// `SIGBUS`: a bus error.
    Bus,
    /// `SIGFPE`: an arithmetic error.
    Fpe,
    /// `SIGKILL`: ends it at once; it cannot be handled.
    Kill,
    /// `SIGUSR1`: the program's own meaning.
    Usr1,
    /// `SIGSEGV`: an invalid memory reference.
    Segv,
    /// `SIGUSR2`: the program's own meaning.
    Usr2,
    /// `SIGPIPE`: a write to a pipe nobody reads.
    Pipe,
    /// `SIGALRM`: a timer from `alarm(2)` went off.
    Alrm,
    /// `SIGTERM`: asks it to end; it may clean up first.
    Term,
    /// `SIGCHLD`: a child stopped or ended.
    Chld,
    /// `SIGCONT`: continues it if stopped.
    Cont,
    /// `SIGSTOP`: stops it; it cannot be handled.
    Stop,
    /// `SIGTSTP`: stop, as Ctrl+Z at a terminal.
    Tstp,
    /// `SIGTTIN`: a background read from its terminal.
    Ttin,
    /// `SIGTTOU`: a background write to its terminal.
    Ttou,
    /// `SIGURG`: urgent data on a socket.
    Urg,
    /// `SIGXCPU`: its CPU time limit was passed.
    Xcpu,
    /// `SIGXFSZ`: its file size limit was passed.
    Xfsz,
    /// `SIGVTALRM`: a virtual timer went off.
    Vtalrm,
    /// `SIGPROF`: a profiling timer went off.
    Prof,
    /// `SIGWINCH`: its terminal's window changed size.
    Winch,
    /// `SIGIO`: I/O is possible.
    Io,
    /// `SIGPWR`: the power is failing.
    Pwr,
    /// `SIGSYS`: a bad system call.
    Sys,
}

impl Sig {
    /// Every standard signal, in the order `kill -l` lists them on most
    /// architectures.
    pub const ALL: [Self; 30] = [
        Self::Hup,
        Self::Int,
        Self::Quit,
        Self::Ill,
        Self::Trap,
        Self::Abrt,
        Self::Bus,
        Self::Fpe,
        Self::Kill,
        Self::Usr1,
        Self::Segv,
        Self::Usr2,
        Self::Pipe,
        Self::Alrm,
        Self::Term,
        Self::Chld,
        Self::Cont,
        Self::Stop,
        Self::Tstp,
        Self::Ttin,
        Self::Ttou,
        Self::Urg,
        Self::Xcpu,
        Self::Xfsz,
        Self::Vtalrm,
        Self::Prof,
        Self::Winch,
        Self::Io,
        Self::Pwr,
        Self::Sys,
    ];

    /// Its name, as `kill -l` writes it with the `SIG` prefix.
    #[must_use]
    pub fn name(self) -> &'static str {
        self.describe().1
    }

    /// Its name in lower case without `SIG` (`term`), for a key.
    #[must_use]
    pub fn key(self) -> &'static str {
        self.describe().0
    }

    /// What it means, in a few words.
    #[must_use]
    pub fn meaning(self) -> &'static str {
        self.describe().2
    }

    /// Its default action.
    #[must_use]
    pub fn effect(self) -> Effect {
        self.describe().3
    }

    /// The signal whose [`key`](Self::key) is `key`.
    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|sig| sig.key() == key)
    }

    /// Its number on this architecture.
    #[must_use]
    pub fn number(self) -> i32 {
        self.raw().as_raw()
    }

    /// Its key, name, meaning and default action.
    fn describe(self) -> (&'static str, &'static str, &'static str, Effect) {
        use Effect::{Continues, Ends, EndsWithCore, Ignored, Stops};
        match self {
            Self::Hup => ("hup", "SIGHUP", "Hang up, or reload", Ends),
            Self::Int => ("int", "SIGINT", "Interrupt", Ends),
            Self::Quit => ("quit", "SIGQUIT", "Quit", EndsWithCore),
            Self::Ill => ("ill", "SIGILL", "Illegal instruction", EndsWithCore),
            Self::Trap => ("trap", "SIGTRAP", "Trace trap", EndsWithCore),
            Self::Abrt => ("abrt", "SIGABRT", "Abort", EndsWithCore),
            Self::Bus => ("bus", "SIGBUS", "Bus error", EndsWithCore),
            Self::Fpe => ("fpe", "SIGFPE", "Arithmetic error", EndsWithCore),
            Self::Kill => ("kill", "SIGKILL", "Kill", Ends),
            Self::Usr1 => ("usr1", "SIGUSR1", "User signal 1", Ends),
            Self::Segv => ("segv", "SIGSEGV", "Invalid memory reference", EndsWithCore),
            Self::Usr2 => ("usr2", "SIGUSR2", "User signal 2", Ends),
            Self::Pipe => ("pipe", "SIGPIPE", "Broken pipe", Ends),
            Self::Alrm => ("alrm", "SIGALRM", "Alarm clock", Ends),
            Self::Term => ("term", "SIGTERM", "Terminate", Ends),
            Self::Chld => ("chld", "SIGCHLD", "Child stopped or ended", Ignored),
            Self::Cont => ("cont", "SIGCONT", "Continue", Continues),
            Self::Stop => ("stop", "SIGSTOP", "Stop", Stops),
            Self::Tstp => ("tstp", "SIGTSTP", "Terminal stop", Stops),
            Self::Ttin => ("ttin", "SIGTTIN", "Background terminal read", Stops),
            Self::Ttou => ("ttou", "SIGTTOU", "Background terminal write", Stops),
            Self::Urg => ("urg", "SIGURG", "Urgent socket data", Ignored),
            Self::Xcpu => ("xcpu", "SIGXCPU", "CPU time limit passed", EndsWithCore),
            Self::Xfsz => ("xfsz", "SIGXFSZ", "File size limit passed", EndsWithCore),
            Self::Vtalrm => ("vtalrm", "SIGVTALRM", "Virtual alarm clock", Ends),
            Self::Prof => ("prof", "SIGPROF", "Profiling timer", Ends),
            Self::Winch => ("winch", "SIGWINCH", "Window size changed", Ignored),
            Self::Io => ("io", "SIGIO", "I/O possible", Ends),
            Self::Pwr => ("pwr", "SIGPWR", "Power failure", Ends),
            Self::Sys => ("sys", "SIGSYS", "Bad system call", EndsWithCore),
        }
    }

    /// The platform's signal.
    pub(super) fn raw(self) -> rustix::process::Signal {
        use rustix::process::Signal;
        match self {
            Self::Hup => Signal::HUP,
            Self::Int => Signal::INT,
            Self::Quit => Signal::QUIT,
            Self::Ill => Signal::ILL,
            Self::Trap => Signal::TRAP,
            Self::Abrt => Signal::ABORT,
            Self::Bus => Signal::BUS,
            Self::Fpe => Signal::FPE,
            Self::Kill => Signal::KILL,
            Self::Usr1 => Signal::USR1,
            Self::Segv => Signal::SEGV,
            Self::Usr2 => Signal::USR2,
            Self::Pipe => Signal::PIPE,
            Self::Alrm => Signal::ALARM,
            Self::Term => Signal::TERM,
            Self::Chld => Signal::CHILD,
            Self::Cont => Signal::CONT,
            Self::Stop => Signal::STOP,
            Self::Tstp => Signal::TSTP,
            Self::Ttin => Signal::TTIN,
            Self::Ttou => Signal::TTOU,
            Self::Urg => Signal::URG,
            Self::Xcpu => Signal::XCPU,
            Self::Xfsz => Signal::XFSZ,
            Self::Vtalrm => Signal::VTALARM,
            Self::Prof => Signal::PROF,
            Self::Winch => Signal::WINCH,
            Self::Io => Signal::IO,
            Self::Pwr => Signal::POWER,
            Self::Sys => Signal::SYS,
        }
    }
}

impl fmt::Display for Sig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_numbers_and_keys_agree() {
        let mut numbers = std::collections::HashSet::new();
        for sig in Sig::ALL {
            assert!(sig.name().starts_with("SIG"));
            assert_eq!(sig.key(), sig.name()[3..].to_ascii_lowercase());
            assert!(numbers.insert(sig.number()), "{sig} shares a number");
        }
    }

    #[test]
    fn the_four_named_actions_have_their_effects() {
        assert_eq!(Sig::Term.effect(), Effect::Ends);
        assert_eq!(Sig::Kill.effect(), Effect::Ends);
        assert_eq!(Sig::Stop.effect(), Effect::Stops);
        assert_eq!(Sig::Cont.effect(), Effect::Continues);
    }
}
