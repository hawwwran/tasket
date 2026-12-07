//! Starting a server when none runs (plan section 4, process model). A second client
//! starting one at the same moment is harmless: the server's lock lets one of them run,
//! and both clients wait for whichever answers.

use std::fs::OpenOptions;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use tasket_types::paths::{DATA_DIR_ENV, DataDir};

use crate::{ClientError, Result, http_client, io_error, running};

const WAIT: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(100);
const PROBE: Duration = Duration::from_millis(500);
/// How long to keep waiting after our server failed, in case another client's won.
const AFTER_EXIT: Duration = Duration::from_secs(2);
/// A log past this size is moved aside to `server.log.old` before the next start.
const LOG_LIMIT: u64 = 1024 * 1024;

/// Starts a server with `tasket`, a command that runs the `tasket` binary and takes `serve`
/// as its next argument.
pub(crate) async fn start(data: &DataDir, mut tasket: Command) -> Result<()> {
    data.create()
        .map_err(io_error(format!("creating {}", data.path().display())))?;
    let log_path = data.log();
    if std::fs::metadata(&log_path).is_ok_and(|meta| meta.len() > LOG_LIMIT) {
        let _ = std::fs::rename(&log_path, log_path.with_extension("log.old"));
    }
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .map_err(io_error(format!("opening {}", log_path.display())))?;
    let log_err = log
        .try_clone()
        .map_err(io_error(format!("opening {}", log_path.display())))?;

    // The binary is the launcher's last argument, if it has any.
    let shown = tasket
        .get_args()
        .last()
        .unwrap_or(tasket.get_program())
        .to_string_lossy()
        .into_owned();
    let command = &mut tasket;
    command
        .arg("serve")
        .env(DATA_DIR_ENV, data.path())
        // Not the caller's dir, which the long-lived server would keep busy.
        .current_dir(data.path())
        .stdin(Stdio::null())
        .stdout(log)
        .stderr(log_err);
    // Its own process group, so Ctrl+C in the terminal that started it does not stop it.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(command, 0);
    #[cfg(windows)]
    {
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        std::os::windows::process::CommandExt::creation_flags(
            command,
            DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP,
        );
    }
    let mut child = command
        .spawn()
        .map_err(io_error(format!("starting {shown} serve")))?;

    let http = http_client()?;
    let mut deadline = Instant::now() + WAIT;
    let mut exited = false;
    while Instant::now() < deadline {
        // Re-read each time: the new server writes its discovery file once it listens.
        let probe = tokio::time::timeout(PROBE, running(&http, data)).await;
        if matches!(probe, Ok(Some(_))) {
            // Reaps the server when it ends, if this process still runs then.
            std::thread::spawn(move || child.wait());
            return Ok(());
        }
        // Only a failure means the server ended: a launcher that hands it to the host,
        // such as `setsid -f`, ends at once with success.
        if !exited
            && let Ok(Some(status)) = child.try_wait()
            && !status.success()
        {
            exited = true;
            deadline = deadline.min(Instant::now() + AFTER_EXIT);
        }
        tokio::time::sleep(POLL).await;
    }
    let log = log_path.display().to_string();
    Err(if exited {
        ClientError::StartFailed { log }
    } else {
        ClientError::StartTimeout {
            seconds: WAIT.as_secs(),
            log,
        }
    })
}
