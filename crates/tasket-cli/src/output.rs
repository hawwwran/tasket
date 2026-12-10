//! Printing to standard output. `println!` panics when the reader is gone
//! (`tasket agents | head -1`), as Rust ignores SIGPIPE; `say!` ends the process quietly
//! instead, since nobody reads the rest.

use std::io::{self, BufRead, IsTerminal, Write};

use anyhow::{Context, bail};

/// What a shell reports for a process SIGPIPE ended. Not 0: output was lost, and an
/// install that stops at a closed pipe may not have applied its changes yet.
const BROKEN_PIPE: i32 = 128 + 13;

macro_rules! say {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        if let Err(err) = writeln!(std::io::stdout(), $($arg)*) {
            $crate::output::unwritable(err)
        }
    }};
}

pub(crate) use say;

/// Whether the user agrees to the changes shown: `yes` when `--yes` was given, else the
/// answer to `question` on the terminal, where anything but yes is no.
pub(crate) fn agreed(question: &str, yes: bool) -> anyhow::Result<bool> {
    if yes {
        return Ok(true);
    }
    if !io::stdin().is_terminal() {
        bail!("nothing changed: standard input is not a terminal to ask on; pass --yes to apply");
    }
    let mut out = io::stdout();
    if let Err(err) = write!(out, "{question} [y/N] ").and_then(|()| out.flush()) {
        unwritable(err);
    }
    let mut answer = String::new();
    io::stdin()
        .lock()
        .read_line(&mut answer)
        .context("reading the answer")?;
    Ok(is_yes(&answer))
}

fn is_yes(answer: &str) -> bool {
    matches!(answer.trim().to_lowercase().as_str(), "y" | "yes")
}

/// A warning on standard error, for what a command could not do and went on without. The
/// app tells it by its prefix (`host::warning` there) and shows it with what the command
/// said last.
pub(crate) fn warn(message: &str) {
    // Not `eprintln!`: standard error may be gone, and that would panic.
    let _ = writeln!(io::stderr(), "tasket: warning: {message}");
}

pub(crate) fn unwritable(err: io::Error) -> ! {
    if err.kind() == io::ErrorKind::BrokenPipe {
        std::process::exit(BROKEN_PIPE);
    }
    // Not `eprintln!`: standard error may be gone too, and that would panic.
    let _ = writeln!(io::stderr(), "tasket: writing to standard output: {err}");
    std::process::exit(1);
}

#[cfg(test)]
mod tests {
    use super::is_yes;

    #[test]
    fn only_yes_applies() {
        for answer in ["y\n", "Y", " yes \n", "YES"] {
            assert!(is_yes(answer), "{answer:?}");
        }
        for answer in ["", "\n", "n", "no", "yep", "y es"] {
            assert!(!is_yes(answer), "{answer:?}");
        }
    }
}
