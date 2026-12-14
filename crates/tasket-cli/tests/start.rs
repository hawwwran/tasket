//! A client starts a server through a launcher that hands it over and ends at once, as the
//! Flatpak's `flatpak-spawn --host ... setsid -f tasket` does (plan, Phase 3b).
#![cfg(unix)]

use std::process::Command;
use std::time::{Duration, Instant};

use tasket_client::Client;
use tasket_types::ServerEntry;
use tasket_types::paths::{DataDir, ServersFolder};

#[tokio::test]
async fn a_launcher_that_ends_at_once_still_starts_the_server() {
    let dir = tempfile::tempdir().unwrap();
    let data = DataDir::at(dir.path().join("data"));
    // A free port of its own and no notifications, so the user's server is not disturbed.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut launcher = Command::new("sh");
    launcher.args([
        "-c",
        &format!(r#"exec setsid -f "$0" "$@" --port {port} --no-notifications"#),
        env!("CARGO_BIN_EXE_tasket"),
    ]);
    // A runtime dir of its own, so that apps with tasket-probe do not list this server.
    let servers = ServersFolder::at(dir.path().join("run/tasket"));
    launcher.env("XDG_RUNTIME_DIR", dir.path().join("run"));

    let client = Client::connect_or_start_with(&data, launcher)
        .await
        .unwrap();

    let pid = client.health().await.unwrap().pid;
    let entry: ServerEntry =
        serde_json::from_slice(&std::fs::read(servers.entry(port)).unwrap()).unwrap();
    assert_eq!(entry.pid, pid);
    assert_eq!(entry.data_dir, std::fs::canonicalize(data.path()).unwrap());
    assert!(
        Command::new("kill")
            .arg(pid.to_string())
            .status()
            .unwrap()
            .success()
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    while std::path::Path::new(&format!("/proc/{pid}")).exists() {
        assert!(Instant::now() < deadline, "the server did not stop");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(!servers.entry(port).exists(), "the server left its entry");
}
