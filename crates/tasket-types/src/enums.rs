use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownValue {
    pub kind: &'static str,
    pub value: String,
}

impl fmt::Display for UnknownValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unknown {} {:?}", self.kind, self.value)
    }
}

impl std::error::Error for UnknownValue {}

/// An enum with one string per variant: `as_str`, `FromStr`, `Display` and serde all
/// use that string, so JSON and the database cannot drift apart.
macro_rules! string_enum {
    ($(#[$meta:meta])* pub enum $name:ident { $($(#[$vmeta:meta])* $variant:ident => $text:literal,)+ }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        #[cfg_attr(test, derive(ts_rs::TS))]
        pub enum $name { $($(#[$vmeta])* #[cfg_attr(test, ts(rename = $text))] $variant,)+ }

        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant,)+];

            pub fn as_str(self) -> &'static str {
                match self { $($name::$variant => $text,)+ }
            }
        }

        impl FromStr for $name {
            type Err = UnknownValue;

            fn from_str(text: &str) -> Result<Self, UnknownValue> {
                match text {
                    $($text => Ok($name::$variant),)+
                    _ => Err(UnknownValue { kind: stringify!($name), value: text.to_owned() }),
                }
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(self.as_str())
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let text = String::deserialize(deserializer)?;
                text.parse().map_err(serde::de::Error::custom)
            }
        }

        #[cfg(feature = "schemars")]
        impl schemars::JsonSchema for $name {
            fn schema_name() -> std::borrow::Cow<'static, str> {
                stringify!($name).into()
            }

            fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
                schemars::json_schema!({ "type": "string", "enum": [$($text,)+] })
            }
        }
    };
}

string_enum! {
    pub enum TaskStatus {
        Queued => "queued",
        InProgress => "in_progress",
        /// The agent asked the user a question on the task.
        Blocked => "blocked",
        Done => "done",
        Cancelled => "cancelled",
    }
}

impl TaskStatus {
    pub fn is_open(self) -> bool {
        matches!(self, Self::Queued | Self::InProgress | Self::Blocked)
    }
}

string_enum! {
    pub enum TaskKind {
        Task => "task",
        /// A question of its own, which an agent asks apart from any task: on hold from
        /// the start, with the question as its body, and closed by the user's answer.
        Question => "question",
    }
}

#[allow(clippy::derivable_impls)] // `string_enum!` writes the enum, so no `#[default]`.
impl Default for TaskKind {
    fn default() -> Self {
        Self::Task
    }
}

string_enum! {
    pub enum Client {
        ClaudeCode => "claude-code",
        Codex => "codex",
        Other => "other",
    }
}

string_enum! {
    /// Which tasks an agent takes without being asked when its turn ends.
    pub enum AutoTake {
        /// Tasks assigned to the agent by name.
        Named => "named",
        /// Those, then the pool of the agent's project.
        NamedAndProject => "named_and_project",
    }
}

string_enum! {
    /// Where an agent's conversation stands, as its hooks report it.
    pub enum Turn {
        Busy => "busy",
        Idle => "idle",
        /// Its last turn ended with a question to the user.
        Waiting => "waiting",
    }
}

string_enum! {
    pub enum CommentKind {
        Note => "note",
        Question => "question",
        Answer => "answer",
    }
}

string_enum! {
    /// Where a task was filed from.
    pub enum Source {
        App => "app",
        Browser => "browser",
        Cli => "cli",
        Mcp => "mcp",
    }
}

string_enum! {
    /// Why a Claude Code or Codex session started, from the SessionStart hook.
    pub enum SessionSource {
        Startup => "startup",
        Resume => "resume",
        Clear => "clear",
        Compact => "compact",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn string_forms_round_trip() {
        for status in TaskStatus::ALL {
            assert_eq!(status.as_str().parse::<TaskStatus>(), Ok(*status));
            let json = serde_json::to_string(status).unwrap();
            assert_eq!(json, format!("\"{}\"", status.as_str()));
            assert_eq!(serde_json::from_str::<TaskStatus>(&json).unwrap(), *status);
        }
        assert_eq!(Client::ClaudeCode.to_string(), "claude-code");
        assert!("nope".parse::<Turn>().is_err());
    }
}

string_enum! {
    /// The image types an attachment may have, as MIME types.
    pub enum ImageType {
        Png => "image/png",
        Jpeg => "image/jpeg",
        Webp => "image/webp",
    }
}
