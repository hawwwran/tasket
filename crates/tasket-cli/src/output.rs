//! Printing to standard output. `println!` panics when the reader is gone
//! (`tasket agents | head -1`), as Rust ignores SIGPIPE; `say!` ends the process quietly
//! instead, since nobody reads the rest.

use std::io::{self, Write};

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

pub(crate) fn unwritable(err: io::Error) -> ! {
    if err.kind() == io::ErrorKind::BrokenPipe {
        std::process::exit(BROKEN_PIPE);
    }
    // Not `eprintln!`: standard error may be gone too, and that would panic.
    let _ = writeln!(io::stderr(), "tasket: writing to standard output: {err}");
    std::process::exit(1);
}
