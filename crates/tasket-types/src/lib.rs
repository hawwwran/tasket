//! Types shared by the Tasket server, its clients and the browser extension.
//!
//! Entities as the server returns them, request bodies of the REST API, and the
//! events of the SSE stream. Every enum has one string form, used both in JSON
//! and in the database.

mod api;
mod capture;
mod entity;
mod enums;
mod event;
mod image;
#[cfg(feature = "paths")]
pub mod paths;
#[cfg(test)]
mod typescript;

pub use api::*;
pub use capture::*;
pub use entity::*;
pub use enums::*;
pub use event::*;
pub use image::*;

pub type TaskId = i64;
pub type AgentId = i64;
pub type EventId = i64;
pub type PairingId = i64;
pub type AttachmentId = i64;
/// Milliseconds since the Unix epoch.
pub type Millis = i64;

/// Name shown as the author of what the user writes.
pub const USER_NAME: &str = "user";

/// The largest attachment the server takes, in bytes. Claude's API takes images up to
/// 5 MB as base64, which is 4/3 of the bytes, so an agent can be shown any attachment.
pub const MAX_ATTACHMENT: usize = 3 * 1024 * 1024;

/// Images one task may take, and the bytes they may take together. The `task` tool
/// hands an agent all of them at once, and Claude's API takes at most 32 MB in a
/// request, the agent's history included.
pub const MAX_TASK_IMAGES: usize = 4;
pub const MAX_TASK_IMAGE_BYTES: usize = 4 * 1024 * 1024;

/// The server's port unless its config sets another (plan section 9).
pub const DEFAULT_PORT: u16 = 7787;

/// The desktop app's id: its Wayland app id, `.desktop` file and icon name.
pub const APP_ID: &str = "com.hawwwran.tasket";
