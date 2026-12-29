//! Wire protocol types for Erlang port communication.
//!
//! All messages are JSON objects with a `"type"` discriminator field.
//! Framing uses Erlang's `{packet, 4}` convention: 4-byte big-endian length prefix.

use serde::{Deserialize, Serialize};

use crate::error::CODE_FFI_ERROR;

/// The longest frame that Erlang can receive, in bytes. A longer one crashes its whole VM.
pub const MAX_FRAME_LEN: usize = i32::MAX as usize;

/// Commands sent from Erlang to the port driver.
#[derive(Debug, Deserialize)]
#[serde(tag = "type")]
pub enum Command {
    /// Load a plugin from a shared library path.
    #[serde(rename = "load")]
    Load {
        id: u64,
        path: String,
        #[serde(default)]
        config: Option<serde_json::Value>,
    },

    /// Load a plugin from a .rbp bundle.
    #[serde(rename = "load_bundle")]
    LoadBundle {
        id: u64,
        path: String,
        #[serde(default)]
        config: Option<serde_json::Value>,
        #[serde(default)]
        verify_signatures: Option<bool>,
        #[serde(default)]
        trusted_public_key: Option<String>,
        #[serde(default)]
        embedded_key_integrity_only: bool,
    },

    /// Make a JSON transport call.
    #[serde(rename = "call")]
    Call {
        id: u64,
        type_tag: String,
        payload: String,
    },

    /// Make a binary transport call (data is base64-encoded).
    #[serde(rename = "call_raw")]
    CallRaw {
        id: u64,
        message_id: u32,
        data: String,
    },

    /// Query the plugin lifecycle state.
    #[serde(rename = "get_state")]
    GetState { id: u64 },

    /// Get the number of requests rejected due to concurrency limits.
    #[serde(rename = "get_rejected_count")]
    GetRejectedCount { id: u64 },

    /// Set the plugin log level.
    #[serde(rename = "set_log_level")]
    SetLogLevel { id: u64, level: u8 },

    /// Shutdown the plugin.
    #[serde(rename = "shutdown")]
    Shutdown { id: u64 },
}

impl Command {
    /// Get the request id for correlation.
    pub fn id(&self) -> u64 {
        match self {
            Command::Load { id, .. }
            | Command::LoadBundle { id, .. }
            | Command::Call { id, .. }
            | Command::CallRaw { id, .. }
            | Command::GetState { id }
            | Command::GetRejectedCount { id }
            | Command::SetLogLevel { id, .. }
            | Command::Shutdown { id } => *id,
        }
    }
}

/// Read the `id` field from a frame that did not parse as a [`Command`].
///
/// Returns `None` if the frame is not a JSON object with an unsigned integer `id`.
pub fn frame_id(frame: &[u8]) -> Option<u64> {
    let value: serde_json::Value = serde_json::from_slice(frame).ok()?;
    value.get("id")?.as_u64()
}

/// Response sent from the port driver back to Erlang.
#[derive(Debug, Serialize)]
pub struct Response {
    #[serde(rename = "type")]
    pub msg_type: &'static str,
    pub id: u64,
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_code: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_message: Option<String>,
}

impl Response {
    /// Create a success response.
    pub fn ok(id: u64, data: serde_json::Value) -> Self {
        Self {
            msg_type: "response",
            id,
            status: "ok",
            data: Some(data),
            error_code: None,
            error_message: None,
        }
    }

    /// Create an error response.
    pub fn error(id: u64, code: u32, message: String) -> Self {
        Self {
            msg_type: "response",
            id,
            status: "error",
            data: None,
            error_code: Some(code),
            error_message: Some(message),
        }
    }

    /// Convert to a frame, or to one with an error if it would be longer than `max_len` bytes.
    pub fn to_frame(&self, max_len: usize) -> Option<Vec<u8>> {
        let frame = serde_json::to_vec(self).ok()?;
        if frame.len() <= max_len {
            return Some(frame);
        }
        let message = format!(
            "response of {} bytes is too large to send to Erlang (limit {max_len})",
            frame.len()
        );
        serde_json::to_vec(&Self::error(self.id, CODE_FFI_ERROR, message)).ok()
    }
}

/// Asynchronous log message sent from the port driver to Erlang.
#[derive(Debug, Serialize)]
pub struct LogMessage {
    #[serde(rename = "type")]
    pub msg_type: &'static str,
    pub level: u8,
    pub target: String,
    pub message: String,
}

impl LogMessage {
    pub fn new(level: u8, target: String, message: String) -> Self {
        Self {
            msg_type: "log",
            level,
            target,
            message,
        }
    }

    /// Convert to a frame, unless it would be longer than `max_len` bytes.
    pub fn to_frame(&self, max_len: usize) -> Option<Vec<u8>> {
        let frame = serde_json::to_vec(self).ok()?;
        (frame.len() <= max_len).then_some(frame)
    }
}

#[cfg(test)]
mod tests {
    #![allow(non_snake_case)]
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn Command___load___deserializes_correctly() {
        let json = r#"{"type": "load", "id": 1, "path": "/tmp/libplugin.so"}"#;

        let cmd: Command = serde_json::from_str(json).unwrap();

        assert_eq!(cmd.id(), 1);
        assert!(matches!(cmd, Command::Load { path, .. } if path == "/tmp/libplugin.so"));
    }

    #[test]
    fn Command___load_with_config___deserializes_correctly() {
        let json =
            r#"{"type": "load", "id": 2, "path": "/tmp/lib.so", "config": {"log_level": "debug"}}"#;

        let cmd: Command = serde_json::from_str(json).unwrap();

        assert_eq!(cmd.id(), 2);
        if let Command::Load { config, .. } = cmd {
            assert!(config.is_some());
        } else {
            panic!("expected Load command");
        }
    }

    #[test]
    fn Command___call___deserializes_correctly() {
        let json = r#"{"type": "call", "id": 3, "type_tag": "echo", "payload": "{\"message\": \"hello\"}"}"#;

        let cmd: Command = serde_json::from_str(json).unwrap();

        assert_eq!(cmd.id(), 3);
        assert!(matches!(cmd, Command::Call { type_tag, .. } if type_tag == "echo"));
    }

    #[test]
    fn Command___call_raw___deserializes_correctly() {
        let json = r#"{"type": "call_raw", "id": 4, "message_id": 1, "data": "AQID"}"#;

        let cmd: Command = serde_json::from_str(json).unwrap();

        assert_eq!(cmd.id(), 4);
        assert!(matches!(cmd, Command::CallRaw { message_id: 1, .. }));
    }

    #[test]
    fn Command___get_state___deserializes_correctly() {
        let json = r#"{"type": "get_state", "id": 5}"#;

        let cmd: Command = serde_json::from_str(json).unwrap();

        assert_eq!(cmd.id(), 5);
        assert!(matches!(cmd, Command::GetState { .. }));
    }

    #[test]
    fn Command___set_log_level___deserializes_correctly() {
        let json = r#"{"type": "set_log_level", "id": 6, "level": 3}"#;

        let cmd: Command = serde_json::from_str(json).unwrap();

        assert_eq!(cmd.id(), 6);
        assert!(matches!(cmd, Command::SetLogLevel { level: 3, .. }));
    }

    #[test]
    fn Command___get_rejected_count___deserializes_correctly() {
        let json = r#"{"type": "get_rejected_count", "id": 9}"#;

        let cmd: Command = serde_json::from_str(json).unwrap();

        assert_eq!(cmd.id(), 9);
        assert!(matches!(cmd, Command::GetRejectedCount { .. }));
    }

    #[test]
    fn Command___shutdown___deserializes_correctly() {
        let json = r#"{"type": "shutdown", "id": 7}"#;

        let cmd: Command = serde_json::from_str(json).unwrap();

        assert_eq!(cmd.id(), 7);
        assert!(matches!(cmd, Command::Shutdown { .. }));
    }

    #[test]
    fn Command___load_bundle___deserializes_correctly() {
        let json = r#"{"type": "load_bundle", "id": 8, "path": "/tmp/plugin.rbp", "verify_signatures": true}"#;

        let cmd: Command = serde_json::from_str(json).unwrap();

        assert_eq!(cmd.id(), 8);
        assert!(matches!(
            cmd,
            Command::LoadBundle {
                verify_signatures: Some(true),
                ..
            }
        ));
    }

    #[test]
    fn Response___ok___serializes_correctly() {
        let resp = Response::ok(1, serde_json::json!("active"));

        let json = serde_json::to_string(&resp).unwrap();

        assert!(json.contains(r#""type":"response""#));
        assert!(json.contains(r#""id":1"#));
        assert!(json.contains(r#""status":"ok""#));
        assert!(json.contains(r#""data":"active""#));
        assert!(!json.contains("error_code"));
    }

    #[test]
    fn Response___error___serializes_correctly() {
        let resp = Response::error(2, 6, "unknown message type".to_string());

        let json = serde_json::to_string(&resp).unwrap();

        assert!(json.contains(r#""status":"error""#));
        assert!(json.contains(r#""error_code":6"#));
        assert!(json.contains("unknown message type"));
        assert!(!json.contains(r#""data""#));
    }

    #[test]
    fn LogMessage___new___serializes_correctly() {
        let log = LogMessage::new(2, "hello_plugin".to_string(), "starting up".to_string());

        let json = serde_json::to_string(&log).unwrap();

        assert!(json.contains(r#""type":"log""#));
        assert!(json.contains(r#""level":2"#));
        assert!(json.contains(r#""target":"hello_plugin""#));
        assert!(json.contains(r#""message":"starting up""#));
    }

    #[test]
    fn Response___to_frame___at_limit___is_unchanged() {
        let response = Response::ok(7, serde_json::json!("x".repeat(500)));
        let expected = serde_json::to_vec(&response).unwrap();

        let frame = response.to_frame(expected.len());

        assert_eq!(frame, Some(expected));
    }

    #[test]
    fn Response___to_frame___over_limit___is_error_with_same_id() {
        let response = Response::ok(7, serde_json::json!("x".repeat(500)));
        let len = serde_json::to_vec(&response).unwrap().len();

        let frame = response.to_frame(len - 1).unwrap();

        let error: serde_json::Value = serde_json::from_slice(&frame).unwrap();
        assert_eq!(error["id"], 7);
        assert_eq!(error["status"], "error");
        assert_eq!(error["error_code"], 12);
        assert!(frame.len() < len);
    }

    #[test]
    fn LogMessage___to_frame___returns_only_frames_within_limit() {
        let message = LogMessage::new(2, "target".to_string(), "x".repeat(500));
        let expected = serde_json::to_vec(&message).unwrap();

        let at_limit = message.to_frame(expected.len());
        let over_limit = message.to_frame(expected.len() - 1);

        assert_eq!(at_limit, Some(expected));
        assert_eq!(over_limit, None);
    }

    #[test]
    fn frame_id___unparseable_command___returns_its_id() {
        let frame = br#"{"type": "call_raw", "id": 12, "message_id": 4294967296, "data": ""}"#;

        let parsed = serde_json::from_slice::<Command>(frame);

        assert!(parsed.is_err());
        assert_eq!(frame_id(frame), Some(12));
    }

    #[test]
    fn frame_id___not_json___returns_none() {
        assert_eq!(frame_id(b"not json"), None);
    }

    #[test]
    fn frame_id___id_not_an_unsigned_integer___returns_none() {
        assert_eq!(frame_id(br#"{"type": "call", "id": -1}"#), None);
    }
}
