//! Persisted Pi session parsing shared by search and source reconciliation.
//!
//! Full-file parsing keeps native messages/model changes plus exact
//! `quill-tracking` custom entries. Notify validation remains a bounded header
//! probe before a path enters either pipeline.

use std::fmt;
use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
#[cfg(test)]
use std::path::PathBuf;

use serde::Deserialize;
use serde_json::Value;

use crate::models::{PiProtocolV2ErrorCode, PiProtocolV2SpanReceipt, PiProtocolV2TrackingEntry};

mod skills;

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PiSessionHeader {
    pub(crate) version: Option<u64>,
    pub(crate) id: String,
    pub(crate) timestamp: String,
    pub(crate) cwd: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PiSessionEntryBase {
    pub(crate) id: String,
    pub(crate) parent_id: Option<String>,
    pub(crate) timestamp: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub(crate) struct PiMessageEntry {
    #[serde(flatten)]
    pub(crate) base: PiSessionEntryBase,
    pub(crate) message: Value,
    #[serde(skip)]
    pub(crate) source_ordinal: u64,
    #[serde(skip)]
    pub(crate) tool_output: Option<String>,
    #[serde(skip)]
    pub(crate) tool_details: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PiModelChangeEntry {
    #[serde(flatten)]
    pub(crate) base: PiSessionEntryBase,
    pub(crate) provider: String,
    pub(crate) model_id: String,
    #[serde(skip)]
    pub(crate) source_ordinal: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PiTrackingEntry {
    pub(crate) base: PiSessionEntryBase,
    pub(crate) source_ordinal: u64,
    pub(crate) tracking: PiProtocolV2TrackingEntry,
}

/// A persisted `tool_span`/`thinking_span` receipt. A malformed span is kept
/// as `None` so the fold can count it into a bounded diagnostic instead of
/// rejecting the source or guessing a duration.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PiSpanEntry {
    pub(crate) source_ordinal: u64,
    pub(crate) span: Option<PiProtocolV2SpanReceipt>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PiSummaryKind {
    Compaction,
    BranchSummary,
    Usage,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PiSummaryEntry {
    pub(crate) base: PiSessionEntryBase,
    pub(crate) source_ordinal: u64,
    pub(crate) kind: PiSummaryKind,
    pub(crate) value: Value,
}

/// A `session_info` entry restating the session's display name. Pi appends a
/// new entry on every rename, and a cleared name arrives as an absent or empty
/// `name`.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PiSessionInfoEntry {
    #[serde(flatten)]
    pub(crate) base: PiSessionEntryBase,
    pub(crate) name: Option<String>,
    #[serde(skip)]
    pub(crate) source_ordinal: u64,
}

/// Extension-injected context that participates in the LLM conversation.
/// `display` governs Pi's own TUI rendering only, so hidden entries are still
/// evidence of what shaped the session.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PiCustomMessageEntry {
    #[serde(flatten)]
    pub(crate) base: PiSessionEntryBase,
    pub(crate) custom_type: String,
    #[serde(default)]
    pub(crate) content: String,
    #[serde(skip)]
    pub(crate) source_ordinal: u64,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PiThinkingLevelChangeEntry {
    #[serde(flatten)]
    pub(crate) base: PiSessionEntryBase,
    pub(crate) thinking_level: String,
    #[serde(skip)]
    pub(crate) source_ordinal: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PiSession {
    pub(crate) header: PiSessionHeader,
    pub(crate) entries: Vec<PiMessageEntry>,
    pub(crate) model_changes: Vec<PiModelChangeEntry>,
    pub(crate) tracking_entries: Vec<PiTrackingEntry>,
    pub(crate) span_entries: Vec<PiSpanEntry>,
    pub(crate) summary_entries: Vec<PiSummaryEntry>,
    pub(crate) thinking_level_changes: Vec<PiThinkingLevelChangeEntry>,
    pub(crate) session_infos: Vec<PiSessionInfoEntry>,
    pub(crate) custom_messages: Vec<PiCustomMessageEntry>,
    pub(crate) skill_loads: Vec<crate::sessions::SkillLoad>,
}

#[derive(Debug)]
pub(crate) enum PiSessionParseError {
    UnsupportedVersion(u64),
    ResourceLimit(&'static str),
    Stream(crate::transcript_identity::StableTranscriptReadError),
    InvalidTrackingEntry {
        source_ordinal: u64,
        code: PiProtocolV2ErrorCode,
        message: String,
    },
    #[cfg(test)]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
}

impl fmt::Display for PiSessionParseError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ResourceLimit(message) => formatter.write_str(message),
            Self::Stream(error) => error.fmt(formatter),
            Self::UnsupportedVersion(version) => {
                write!(formatter, "pi session version {version} is unsupported")
            }
            Self::InvalidTrackingEntry {
                source_ordinal,
                code,
                message,
            } => write!(
                formatter,
                "invalid quill-tracking entry at source ordinal {source_ordinal}: {code:?}: {message}"
            ),
            #[cfg(test)]
            Self::Read { path, source } => {
                write!(formatter, "read pi session {}: {source}", path.display())
            }
        }
    }
}

impl std::error::Error for PiSessionParseError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            #[cfg(test)]
            Self::Read { source, .. } => Some(source),
            Self::Stream(error) => Some(error),
            Self::ResourceLimit(_)
            | Self::UnsupportedVersion(_)
            | Self::InvalidTrackingEntry { .. } => None,
        }
    }
}

impl From<crate::transcript_identity::StableTranscriptReadError> for PiSessionParseError {
    fn from(error: crate::transcript_identity::StableTranscriptReadError) -> Self {
        Self::Stream(error)
    }
}

/// Limits apply to one record and retained evidence, not whole-file buffering.
const MAX_PI_RECORD_BYTES: u64 = crate::transcript_identity::RETAINED_TRANSCRIPT_MAX_BYTES;
const MAX_PI_RETAINED_BYTES: usize = 256 * 1024 * 1024;
const MAX_PI_RECORDS: u64 = 100_000;

pub(crate) fn read_stable_pi_session(
    path: &Path,
) -> Result<
    (
        PiSession,
        crate::transcript_identity::ModelSourceFastFingerprint,
        String,
    ),
    PiSessionParseError,
> {
    crate::transcript_identity::read_stable_stream(path, 4 * 1024 * 1024 * 1024, |reader| {
        let mut ordinal = 0;
        let mut failure = None;
        let mut line = Vec::new();
        let records = std::iter::from_fn(|| {
            loop {
                line.clear();
                let count = match Read::take(&mut *reader, MAX_PI_RECORD_BYTES + 1)
                    .read_until(b'\n', &mut line)
                {
                    Ok(count) => count,
                    Err(error) => {
                        failure = Some(PiSessionParseError::Stream(
                            crate::transcript_identity::StableTranscriptReadError::Read(error),
                        ));
                        return None;
                    }
                };
                if count == 0 {
                    return None;
                }
                if count as u64 > MAX_PI_RECORD_BYTES || ordinal >= MAX_PI_RECORDS {
                    failure = Some(PiSessionParseError::ResourceLimit(
                        "Pi transcript exceeds 256 MiB record or 100000 record streaming budget",
                    ));
                    return None;
                }
                let current = ordinal;
                ordinal += 1;
                if std::str::from_utf8(&line).is_err() {
                    failure = Some(PiSessionParseError::ResourceLimit(
                        "Pi transcript is not valid UTF-8",
                    ));
                    return None;
                }
                if let Ok(value) = serde_json::from_slice::<Value>(&line)
                    && value.is_object()
                {
                    return Some((current, value));
                }
            }
        });
        let parsed = parse_pi_session_records(records);
        if let Some(error) = failure {
            return Err(error);
        }
        parsed?.ok_or(PiSessionParseError::ResourceLimit(
            "missing supported Pi session header",
        ))
    })
}

// Keep precisely the evidence consumers use. In particular, tool output/details
// already have display caps; images and thinking bodies were never indexed.
fn compact_message(entry: &mut PiMessageEntry) {
    let Some(message) = entry.message.as_object_mut() else {
        return;
    };
    if message.get("role").and_then(Value::as_str) == Some("toolResult") {
        entry.tool_output = message
            .get("content")
            .map(crate::sessions::pi_message_text)
            .map(|text| crate::sessions::truncate(&text, 10_240));
        entry.tool_details = crate::sessions::pi_tool_result_details(message.get("details"));
        message.remove("details");
        if let Some(Value::Array(content)) = message.get_mut("content") {
            content.retain(|block| block.get("type").and_then(Value::as_str) == Some("image"));
        } else {
            message.remove("content");
        }
    }
    if let Some(Value::Array(content)) = message.get_mut("content") {
        for block in content {
            if let Some(object) = block.as_object_mut()
                && matches!(
                    object.get("type").and_then(Value::as_str),
                    Some("image" | "thinking")
                )
            {
                object.retain(|key, _| key == "type");
            }
        }
    }
}

fn retained_size(value: &Value) -> usize {
    struct Counter(usize);
    impl std::io::Write for Counter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0 += bytes.len();
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut counter = Counter(0);
    serde_json::to_writer(&mut counter, value).expect("JSON value serialization");
    counter.0
}

#[cfg(test)]
pub(crate) fn parse_pi_session_file(
    path: Option<&Path>,
) -> Result<Option<PiSession>, PiSessionParseError> {
    let Some(path) = path else {
        return Ok(None);
    };
    let contents = match std::fs::read_to_string(path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(source) => {
            return Err(PiSessionParseError::Read {
                path: path.to_path_buf(),
                source,
            });
        }
    };
    parse_pi_session_jsonl(&contents)
}

/// Parent session id of a pi-subagents child transcript, or `None` for an
/// independent session.
///
/// pi-subagents writes each child run as
/// `<timestamp>_<parent-uuid>/<run-id>/run-N/session.jsonl` beside the
/// parent's own transcript. That directory edge, not timing, cwd, filenames,
/// or models, is the parent link; every other shape stays a flat session.
/// The live tracker and retained analytics share this one rule.
pub(crate) fn pi_subagent_parent_session_id(path: &Path) -> Option<&str> {
    let run_dir = path.parent()?;
    let run_index = run_dir.file_name()?.to_str()?.strip_prefix("run-")?;
    if run_index.is_empty()
        || !run_index.bytes().all(|byte| byte.is_ascii_digit())
        || path.file_name().is_none_or(|name| name != "session.jsonl")
    {
        return None;
    }
    let run_id = run_dir.parent()?.file_name()?.to_str()?;
    if run_id.trim().is_empty() || run_id.chars().any(char::is_control) {
        return None;
    }
    let parent_dir = run_dir.parent()?.parent()?.file_name()?.to_str()?;
    let (timestamp, parent_session_id) = parent_dir.rsplit_once('_')?;
    (pi_runtime_timestamp(timestamp) && pi_session_uuid(parent_session_id))
        .then_some(parent_session_id)
}

/// Pi's runtime directory timestamp is fixed-width UTC with millisecond
/// precision, distinct from arbitrary directory names.
fn pi_runtime_timestamp(value: &str) -> bool {
    value.len() == 24
        && value.as_bytes()[4] == b'-'
        && value.as_bytes()[7] == b'-'
        && value.as_bytes()[10] == b'T'
        && value.as_bytes()[13] == b'-'
        && value.as_bytes()[16] == b'-'
        && value.as_bytes()[19] == b'-'
        && value.as_bytes()[23] == b'Z'
        && value
            .bytes()
            .enumerate()
            .filter(|(index, _)| ![4, 7, 10, 13, 16, 19, 23].contains(index))
            .all(|(_, byte)| byte.is_ascii_digit())
}

/// Pi session ids in tree parent directories are UUIDs, not arbitrary names.
fn pi_session_uuid(value: &str) -> bool {
    value.len() == 36
        && [8, 13, 18, 23]
            .iter()
            .all(|index| value.as_bytes()[*index] == b'-')
        && value
            .bytes()
            .enumerate()
            .filter(|(index, _)| ![8, 13, 18, 23].contains(index))
            .all(|(_, byte)| byte.is_ascii_hexdigit())
}

pub(crate) fn read_pi_session_header(path: &Path) -> Option<PiSessionHeader> {
    let mut line = String::new();
    BufReader::new(File::open(path).ok()?)
        .take(64 * 1024)
        .read_line(&mut line)
        .ok()?;
    let value = serde_json::from_str::<Value>(&line).ok()?;
    if value.get("type").and_then(Value::as_str) != Some("session") {
        return None;
    }
    let header = serde_json::from_value::<PiSessionHeader>(value).ok()?;
    matches!(header.version.unwrap_or(1), 2 | 3).then_some(header)
}

pub(crate) fn parse_pi_session_jsonl(
    contents: &str,
) -> Result<Option<PiSession>, PiSessionParseError> {
    parse_pi_session_records(contents.lines().enumerate().filter_map(|(ordinal, line)| {
        serde_json::from_str::<Value>(line)
            .ok()
            .map(|value| (ordinal as u64, value))
    }))
}

pub(crate) fn parse_pi_session_records(
    records: impl IntoIterator<Item = (u64, Value)>,
) -> Result<Option<PiSession>, PiSessionParseError> {
    let mut records = records.into_iter();
    let Some((_header_ordinal, header_value)) = records.next() else {
        return Ok(None);
    };
    if header_value.get("type").and_then(Value::as_str) != Some("session") {
        return Ok(None);
    }
    let Ok(header) = serde_json::from_value::<PiSessionHeader>(header_value) else {
        return Ok(None);
    };
    let version = header.version.unwrap_or(1);
    if !matches!(version, 2 | 3) {
        return Err(PiSessionParseError::UnsupportedVersion(version));
    }

    let mut entries = Vec::new();
    let mut model_changes = Vec::new();
    let mut tracking_entries = Vec::new();
    let mut span_entries = Vec::new();
    let mut summary_entries = Vec::new();
    let mut thinking_level_changes = Vec::new();
    let mut session_infos = Vec::new();
    let mut custom_messages = Vec::new();
    let mut skill_loads = Vec::new();
    let mut retained = 0usize;
    for (source_ordinal, mut value) in records {
        // Pi extension messages can interleave text and large image blocks.
        if value.get("type").and_then(Value::as_str) == Some("custom_message")
            && let Some(content) = value.get_mut("content").filter(|v| v.is_array())
        {
            *content = Value::String(crate::sessions::pi_message_text(content));
        }
        let loads = skills::extract_skill_loads(&value, &header.cwd);
        for load in &loads {
            retained = retained.saturating_add(
                std::mem::size_of_val(load)
                    + load.message_id.len()
                    + load.timestamp.len()
                    + load.tool_name.len()
                    + load.access.skill_name.len()
                    + load.access.skill_path.len()
                    + load.cwd.len(),
            );
        }
        skill_loads.extend(loads);
        if matches!(
            value.get("type").and_then(Value::as_str),
            Some(
                "model_change"
                    | "compaction"
                    | "branch_summary"
                    | "usage"
                    | "thinking_level_change"
                    | "session_info"
                    | "custom_message"
            )
        ) || (value.get("type").and_then(Value::as_str) == Some("custom")
            && value.get("customType").and_then(Value::as_str) == Some("quill-tracking"))
        {
            retained = retained.saturating_add(retained_size(&value));
        }
        if retained > MAX_PI_RETAINED_BYTES {
            return Err(PiSessionParseError::ResourceLimit(
                "Pi retained evidence exceeds 256 MiB memory budget",
            ));
        }
        match value.get("type").and_then(Value::as_str) {
            Some("message") => {
                if let Ok(mut entry) = serde_json::from_value::<PiMessageEntry>(value) {
                    entry.source_ordinal = source_ordinal;
                    compact_message(&mut entry);
                    retained = retained
                        .saturating_add(retained_size(&entry.message))
                        .saturating_add(entry.tool_output.as_ref().map_or(0, String::len))
                        .saturating_add(entry.tool_details.as_ref().map_or(0, String::len))
                        .saturating_add(
                            entry.base.id.len()
                                + entry.base.timestamp.len()
                                + entry.base.parent_id.as_ref().map_or(0, String::len),
                        );
                    if retained > MAX_PI_RETAINED_BYTES {
                        return Err(PiSessionParseError::ResourceLimit(
                            "Pi retained evidence exceeds 256 MiB memory budget",
                        ));
                    }
                    if version == 2
                        && entry.message.get("role").and_then(Value::as_str) == Some("hookMessage")
                    {
                        entry.message["role"] = Value::String("custom".into());
                    }
                    entries.push(entry);
                }
            }
            Some("model_change") => {
                if let Ok(mut entry) = serde_json::from_value::<PiModelChangeEntry>(value) {
                    entry.source_ordinal = source_ordinal;
                    model_changes.push(entry);
                }
            }
            Some(entry_type @ ("compaction" | "branch_summary" | "usage")) => {
                if let Ok(base) = PiSessionEntryBase::deserialize(&value) {
                    summary_entries.push(PiSummaryEntry {
                        base,
                        source_ordinal,
                        kind: match entry_type {
                            "compaction" => PiSummaryKind::Compaction,
                            "branch_summary" => PiSummaryKind::BranchSummary,
                            _ => PiSummaryKind::Usage,
                        },
                        value,
                    });
                }
            }
            Some("thinking_level_change") => {
                if let Ok(mut entry) = serde_json::from_value::<PiThinkingLevelChangeEntry>(value) {
                    entry.source_ordinal = source_ordinal;
                    thinking_level_changes.push(entry);
                }
            }
            Some("session_info") => {
                if let Ok(mut entry) = serde_json::from_value::<PiSessionInfoEntry>(value) {
                    entry.source_ordinal = source_ordinal;
                    session_infos.push(entry);
                }
            }
            Some("custom_message") => {
                if let Ok(mut entry) = serde_json::from_value::<PiCustomMessageEntry>(value) {
                    entry.source_ordinal = source_ordinal;
                    custom_messages.push(entry);
                }
            }
            Some("custom")
                if value.get("customType").and_then(Value::as_str) == Some("quill-tracking") =>
            {
                let is_span = matches!(
                    value.pointer("/data/event").and_then(Value::as_str),
                    Some("tool_span" | "thinking_span")
                );
                // Lifecycle entries keep their id/parent/timestamp base; a
                // span receipt is consumed by ordinal alone.
                let base = (!is_span)
                    .then(|| PiSessionEntryBase::deserialize(&value))
                    .transpose()
                    .map_err(|error| PiSessionParseError::InvalidTrackingEntry {
                        source_ordinal,
                        code: PiProtocolV2ErrorCode::InvalidEntry,
                        message: error.to_string(),
                    })?;
                let mut wire = value;
                let object = wire
                    .as_object_mut()
                    .expect("custom entry must be an object");
                object.remove("id");
                object.remove("parentId");
                object.remove("timestamp");
                // Older reporters emitted a self-reference on same-file resume.
                // Repair only that persisted shape, then run every strict check.
                if let Some(data) = object.get_mut("data").and_then(Value::as_object_mut)
                    && data.get("event").and_then(Value::as_str) == Some("session_start")
                    && data.get("reason").and_then(Value::as_str) == Some("resume")
                    && data.get("session_id").and_then(Value::as_str).is_some()
                    && data.get("previous_session_id") == data.get("session_id")
                {
                    data.remove("previous_session_id");
                }
                let bytes =
                    serde_json::to_vec(&wire).expect("JSON value serialization cannot fail");
                match base {
                    None => span_entries.push(PiSpanEntry {
                        source_ordinal,
                        span: crate::pi_tracking::decode_protocol_v2_span_receipt(&bytes).ok(),
                    }),
                    Some(base) => {
                        let tracking =
                            crate::pi_tracking::decode_protocol_v2_tracking_entry(&bytes).map_err(
                                |error| PiSessionParseError::InvalidTrackingEntry {
                                    source_ordinal,
                                    code: error.code,
                                    message: error.message,
                                },
                            )?;
                        tracking_entries.push(PiTrackingEntry {
                            base,
                            source_ordinal,
                            tracking,
                        });
                    }
                }
            }
            _ => {}
        }
    }
    Ok(Some(PiSession {
        header,
        entries,
        model_changes,
        tracking_entries,
        span_entries,
        summary_entries,
        thinking_level_changes,
        session_infos,
        custom_messages,
        skill_loads,
    }))
}

#[cfg(test)]
#[path = "pi_session/stream_tests.rs"]
mod stream_tests;

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{
        PiSessionParseError, parse_pi_session_file, parse_pi_session_jsonl, read_pi_session_header,
    };

    const V3: &str = include_str!("../tests/fixtures/pi_sessions/v3.jsonl");
    const V2: &str = include_str!("../tests/fixtures/pi_sessions/v2.jsonl");
    const V1: &str = include_str!("../tests/fixtures/pi_sessions/v1.jsonl");
    const NOISE: &str = include_str!("../tests/fixtures/pi_sessions/noise.jsonl");

    // @lat: [[pi-session-parser-tests#Pi Session Parser Test Specs#V3 Message Entries]]
    #[test]
    fn parses_v3_header_and_message_entries() {
        let session = parse_pi_session_jsonl(V3)
            .expect("parse v3 session")
            .expect("v3 session");

        assert_eq!(session.header.id, "session-v3");
        assert_eq!(session.header.timestamp, "2026-08-14T08:00:00.000Z");
        assert_eq!(session.header.cwd, "/work/quill");
        assert_eq!(session.entries.len(), 3);
        assert_eq!(session.entries[0].base.id, "root");
        assert_eq!(session.entries[0].base.parent_id, None);
        assert_eq!(session.entries[0].message["role"], "user");
        assert_eq!(session.entries[2].base.parent_id.as_deref(), Some("root"));
        assert_eq!(
            session.entries[2].base.timestamp,
            "2026-08-14T08:00:09.000Z"
        );
        assert_eq!(session.model_changes.len(), 1);
        assert_eq!(session.model_changes[0].provider, "anthropic");
        assert_eq!(session.model_changes[0].model_id, "claude-sonnet-4-5");
        assert_eq!(session.summary_entries.len(), 2);
        assert_eq!(session.summary_entries[0].base.id, "compact");
        assert_eq!(
            session.summary_entries[0].kind,
            super::PiSummaryKind::Compaction
        );
        assert_eq!(session.summary_entries[1].base.id, "summary");
        assert_eq!(
            session.summary_entries[1].kind,
            super::PiSummaryKind::BranchSummary
        );
        assert_eq!(session.thinking_level_changes.len(), 1);
        assert_eq!(session.thinking_level_changes[0].base.id, "thinking");
        assert_eq!(session.thinking_level_changes[0].thinking_level, "high");
        assert_eq!(session.thinking_level_changes[0].source_ordinal, 3);
        assert_eq!(
            session
                .session_infos
                .iter()
                .map(|entry| (entry.source_ordinal, entry.name.as_deref()))
                .collect::<Vec<_>>(),
            vec![(10, Some("First name")), (12, Some("Latest name"))]
        );
        assert_eq!(session.custom_messages.len(), 1);
        assert_eq!(session.custom_messages[0].base.id, "injected");
        assert_eq!(session.custom_messages[0].custom_type, "lat-reminder");
        assert_eq!(session.custom_messages[0].content, "injected reminder");
        assert_eq!(session.custom_messages[0].source_ordinal, 11);
    }

    // @lat: [[pi-session-parser-tests#Pi Session Parser Test Specs#V2 Hook Messages]]
    #[test]
    fn parses_v2_and_normalizes_hook_message_role() {
        let session = parse_pi_session_jsonl(V2)
            .expect("parse v2 session")
            .expect("v2 session");

        assert_eq!(session.entries[0].message["role"], "custom");
    }

    // @lat: [[pi-session-parser-tests#Pi Session Parser Test Specs#Unsupported V1]]
    #[test]
    fn reports_v1_as_unsupported() {
        assert!(matches!(
            parse_pi_session_jsonl(V1),
            Err(PiSessionParseError::UnsupportedVersion(1))
        ));
    }

    // @lat: [[pi-session-parser-tests#Pi Session Parser Test Specs#Malformed And Unknown Input]]
    #[test]
    fn skips_malformed_lines_unknown_entries_and_invalid_messages() {
        let session = parse_pi_session_jsonl(NOISE)
            .expect("parse noisy session")
            .expect("noisy session");

        assert_eq!(session.entries.len(), 1);
        assert_eq!(session.entries[0].base.id, "kept");
    }

    // @lat: [[pi-session-parser-tests#Pi Session Parser Test Specs#Persisted Tracking Entries]]
    #[test]
    fn rejects_invalid_quill_tracking_entries_in_supported_sessions() {
        let invalid = format!(
            "{}\n{}\n",
            V3.lines().next().expect("v3 header"),
            serde_json::json!({
                "type": "custom",
                "id": "tracking",
                "parentId": null,
                "timestamp": "2026-08-14T08:00:01.000Z",
                "customType": "quill-tracking",
                "data": {
                    "schema": 999,
                    "reporter": {
                        "protocol": crate::pi_tracking::PI_PROTOCOL_V2,
                        "version": crate::pi_tracking::PI_PROTOCOL_V2_REPORTER_VERSION,
                        "quill_build": crate::pi_tracking::PI_PROTOCOL_V2_QUILL_BUILD,
                        "capability_digest": crate::pi_tracking::PI_PROTOCOL_V2_CAPABILITY_DIGEST
                    },
                    "unexpected": true
                }
            })
        );

        assert!(matches!(
            parse_pi_session_jsonl(&invalid),
            Err(PiSessionParseError::InvalidTrackingEntry {
                source_ordinal: 1,
                code: crate::models::PiProtocolV2ErrorCode::TrackingSchemaMismatch,
                ..
            })
        ));
    }

    // @lat: [[pi-session-parser-tests#Pi Session Parser Test Specs#Persisted Tracking Entries]]
    #[test]
    fn span_receipts_route_to_the_span_decoder_and_keep_malformed_spans() {
        let span = |id: &str, extra: serde_json::Value| {
            let mut data = serde_json::json!({
                "schema": crate::pi_tracking::PI_PROTOCOL_V2_TRACKING_SCHEMA,
                "reporter": {
                    "protocol": crate::pi_tracking::PI_PROTOCOL_V2,
                    "version": crate::pi_tracking::PI_PROTOCOL_V2_REPORTER_VERSION,
                    "quill_build": crate::pi_tracking::PI_PROTOCOL_V2_QUILL_BUILD,
                    "capability_digest": crate::pi_tracking::PI_PROTOCOL_V2_CAPABILITY_DIGEST
                },
                "session_id": "session-v3",
                "event": "tool_span",
                "tool_call_id": "call-1"
            });
            data.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            serde_json::json!({
                "type": "custom",
                "id": id,
                "parentId": null,
                "timestamp": "2026-08-14T08:00:01.000Z",
                "customType": "quill-tracking",
                "data": data
            })
            .to_string()
        };
        let contents = format!(
            "{}\n{}\n{}\n",
            V3.lines().next().expect("v3 header"),
            span(
                "ok",
                serde_json::json!({"started_at_ms": 10, "ended_at_ms": 30})
            ),
            span(
                "bad",
                serde_json::json!({"started_at_ms": 30, "ended_at_ms": 10})
            ),
        );
        let session = parse_pi_session_jsonl(&contents)
            .expect("spans never fail the parse")
            .expect("session");
        assert!(session.tracking_entries.is_empty());
        assert_eq!(
            session
                .span_entries
                .iter()
                .map(|entry| (entry.source_ordinal, entry.span.is_some()))
                .collect::<Vec<_>>(),
            vec![(1, true), (2, false)]
        );
    }

    // @lat: [[pi-session-parser-tests#Pi Session Parser Test Specs#Ephemeral Sessions]]
    #[test]
    fn no_file_is_an_ephemeral_no_op() {
        assert!(matches!(parse_pi_session_file(None), Ok(None)));
        assert!(matches!(
            parse_pi_session_file(Some(Path::new("/definitely/missing/pi.jsonl"))),
            Ok(None)
        ));
    }

    // @lat: [[pi-session-parser-tests#Pi Session Parser Test Specs#Bounded Header Probe]]
    #[test]
    fn header_probe_reads_supported_identity() {
        let root = tempfile::tempdir().expect("tempdir");
        let transcript = root.path().join("session.jsonl");
        std::fs::write(&transcript, V3).expect("write transcript");

        let header = read_pi_session_header(&transcript).expect("read header");
        assert_eq!(header.id, "session-v3");
        assert_eq!(header.cwd, "/work/quill");
    }
}
