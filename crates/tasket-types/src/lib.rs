//! Types shared by the Tasket server, its clients and the browser extension.
//!
//! Entities as the server returns them, request bodies of the REST API, and the
//! events of the SSE stream. Every enum has one string form, used both in JSON
//! and in the database.

mod api;
mod attachment;
mod capture;
mod entity;
mod enums;
mod event;
mod image;
#[cfg(feature = "paths")]
pub mod paths;
pub mod points;
#[cfg(test)]
mod typescript;

pub use api::*;
pub use attachment::*;
pub use capture::*;
pub use entity::*;
pub use enums::*;
pub use event::*;
pub use image::*;
pub use points::{Choice, Pick, Point};

pub type TaskId = i64;
pub type AgentId = i64;
pub type CommentId = i64;
pub type EventId = i64;
pub type PairingId = i64;
pub type AttachmentId = i64;
/// An app connected through tasket-probe; the server forgets it when it goes.
pub type AppId = u64;
/// Milliseconds since the Unix epoch.
pub type Millis = i64;

/// Name shown as the author of what the user writes.
pub const USER_NAME: &str = "user";

/// The largest image an agent is shown inside a tool's answer, in bytes: Claude's API
/// takes images up to 5 MB as base64, which is 4/3 of the bytes. A larger one is attached
/// all the same, and the agent opens it from its file (`Attachment::inline`).
pub const MAX_IMAGE: usize = 3 * 1024 * 1024;

/// The most pixels of an image a client decodes to show it as a picture, about 100 MB in
/// memory. A file of a few MiB may hold far more: that one is listed as a file.
pub const MAX_PICTURE_PIXELS: u64 = 24_000_000;

/// The largest attachment.
pub const MAX_FILE: usize = 10 * 1024 * 1024;

/// The bytes a task's attachments may take together, its comments' included.
pub const MAX_TASK_ATTACHMENTS: usize = 50 * 1024 * 1024;

/// The images one answer of the `task` tool hands an agent, and the bytes they may take
/// together: Claude's API takes at most 32 MB in a request, the agent's history included.
/// The rest it opens from their files.
pub const MAX_TASK_IMAGES: usize = 4;
pub const MAX_TASK_IMAGE_BYTES: usize = 4 * 1024 * 1024;

/// The server's port unless its config sets another (plan section 9).
pub const DEFAULT_PORT: u16 = 7787;

/// The desktop app's id: its Wayland app id, `.desktop` file and icon name.
pub const APP_ID: &str = "com.hawwwran.tasket";

/// The released browser extension's id, which the key it is signed with gives it, so a
/// pairing outlives updates (plan, Phase 3b). `extension/release.json` holds the key's
/// public half; the development build has no key and another id.
pub const EXTENSION_ID: &str = "fkhengkdpbohahkncljcfggaegpphmbe";

/// Where Chrome gets the released extension and its updates: hwnhub's channel. Like the
/// id, it never changes once a version is out.
pub const EXTENSION_UPDATE_URL: &str =
    "https://hawwwran.github.io/hwnhub/chrome/com.hawwwran.tasket/updates.xml";

#[cfg(test)]
mod tests {
    #[test]
    fn the_extension_build_names_the_same_id_and_update_url() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../extension/release.json");
        let text = std::fs::read_to_string(path).unwrap();
        let release: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(release["id"], super::EXTENSION_ID);
        assert_eq!(release["update_url"], super::EXTENSION_UPDATE_URL);
    }
}
