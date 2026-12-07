//! The host's `tasket`, which the app runs for what acts on the machine rather than on the
//! queue: starting the server, and checking and installing the integrations (plan section
//! 10, Integrations). For now the one beside this binary or on PATH; inside the Flatpak it
//! is the one in `~/.local/share/tasket/bin`, run through `flatpak-spawn --host` (Phase 3b).

use std::path::PathBuf;
use std::process::{Output, Stdio};
use std::time::Duration;

use tasket_types::paths;

pub(crate) fn tasket() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|exe| paths::sibling_or_on_path(&exe, "tasket"))
}

/// Runs `tasket` with `args`, with no terminal to ask on. A run is given up after `limit`,
/// or when the app ends during it; then it is stopped with the `claude` commands it
/// started, so a hang keeps neither the view nor the ending app waiting.
pub(crate) async fn run(
    tasket: PathBuf,
    args: Vec<&'static str>,
    limit: Duration,
) -> Result<Output, String> {
    let shown = tasket.display().to_string();
    let mut command = tokio::process::Command::new(&tasket);
    command
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);
    let child = command
        .spawn()
        .map_err(|err| format!("running {shown}: {err}"))?;
    let mut group = Group(child.id());
    match tokio::time::timeout(limit, child.wait_with_output()).await {
        Ok(output) => {
            group.0 = None;
            output.map_err(|err| format!("running {shown}: {err}"))
        }
        Err(_) => Err(format!(
            "{shown} did not finish within {} s and was stopped",
            limit.as_secs()
        )),
    }
}

/// A run's process group, which its leader's pid names: killed when the run is given up,
/// right as the leader is, long before that pid could come round for another process.
struct Group(Option<u32>);

impl Drop for Group {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Some(group) = self.0.and_then(|pid| libc::pid_t::try_from(pid).ok()) {
            // SAFETY: killpg only sends a signal; a group that is gone gives ESRCH.
            unsafe { libc::killpg(group, libc::SIGKILL) };
        }
    }
}

/// What a `tasket` that failed said, without its `tasket: ` prefix.
pub(crate) fn complaint(output: &Output) -> String {
    let said = String::from_utf8_lossy(&output.stderr);
    let said = said.trim();
    match said.strip_prefix("tasket: ").unwrap_or(said) {
        "" => format!("tasket failed ({})", output.status),
        said => said.to_owned(),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::time::Instant;

    use super::*;

    #[tokio::test]
    async fn a_run_past_its_limit_is_stopped_with_what_it_started() {
        let marker = std::env::temp_dir().join(format!("tasket-host-{}", std::process::id()));
        let _ = std::fs::remove_file(&marker);
        let script =
            Box::leak(format!("(sleep 1; touch {}) & sleep 30", marker.display()).into_boxed_str());
        let started = Instant::now();
        let ran = run(
            "/bin/sh".into(),
            vec!["-c", script],
            Duration::from_millis(300),
        )
        .await;
        assert!(ran.unwrap_err().contains("did not finish"));
        assert!(started.elapsed() < Duration::from_secs(5));
        // The background child belonged to the group, so it never got to its touch.
        std::thread::sleep(Duration::from_millis(1500));
        assert!(!marker.exists(), "a child of the stopped run lived on");
    }

    #[tokio::test]
    async fn a_run_within_its_limit_gives_its_output() {
        let ran = run(
            "/bin/sh".into(),
            vec!["-c", "echo hi; echo oops >&2; exit 3"],
            Duration::from_secs(10),
        )
        .await
        .unwrap();
        assert_eq!(ran.stdout, b"hi\n");
        assert_eq!(complaint(&ran), "oops");
    }
}
