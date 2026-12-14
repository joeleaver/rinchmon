//! Running the programs the packaging tasks drive, and failing loudly when
//! they fail.

use std::process::{Command, Stdio};

use crate::error::Error;

/// The command line `command` runs, for messages.
pub(crate) fn describe(command: &Command) -> String {
    let mut line = command.get_program().to_string_lossy().into_owned();
    for arg in command.get_args() {
        line.push(' ');
        line.push_str(&arg.to_string_lossy());
    }
    line
}

/// Runs `command` with the terminal's output, and fails unless it succeeds.
pub(crate) fn run(command: &mut Command) -> Result<(), Error> {
    let status = command
        .status()
        .map_err(|source| spawn_error(command, source))?;
    if status.success() {
        Ok(())
    } else {
        Err(Error::Command {
            command: describe(command),
            status,
        })
    }
}

/// Runs `command` and answers what it printed on standard output; its
/// standard error goes to the terminal. Fails unless it succeeds.
pub(crate) fn output(command: &mut Command) -> Result<String, Error> {
    let out = command
        .stderr(Stdio::inherit())
        .output()
        .map_err(|source| spawn_error(command, source))?;
    if !out.status.success() {
        return Err(Error::Command {
            command: describe(command),
            status: out.status,
        });
    }
    String::from_utf8(out.stdout).map_err(|_| Error::NotUtf8 {
        command: describe(command),
    })
}

fn spawn_error(command: &Command, source: std::io::Error) -> Error {
    Error::Spawn {
        program: command.get_program().to_string_lossy().into_owned(),
        source,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failing_command_is_an_error_that_names_it() {
        let error = run(Command::new("false").arg("--flag")).unwrap_err();
        assert!(matches!(&error, Error::Command { command, .. } if command == "false --flag"));
        assert!(matches!(
            run(&mut Command::new("/nonexistent/program")),
            Err(Error::Spawn { .. })
        ));
    }

    #[test]
    fn output_answers_standard_output() {
        assert_eq!(output(Command::new("echo").arg("hi")).unwrap(), "hi\n");
        assert!(output(&mut Command::new("false")).is_err());
    }
}
