use super::LiveTurnProgress;
use super::session_index;

/// Resolves `<tenant>/<session>` to a saved gateway session file, rejecting traversal.
pub(super) fn admin_session_path(
    storage_root: &std::path::Path,
    rest: &str,
) -> Option<std::path::PathBuf> {
    let (tenant, session) = rest.split_once('/')?;
    let ok = |v: &str| {
        !v.is_empty()
            && v.len() <= 128
            && v.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    };
    (ok(tenant) && ok(session)).then(|| {
        storage_root
            .join("tenants")
            .join(tenant)
            .join("sessions")
            .join(format!("{session}.json"))
    })
}

/// Saved transcripts are only written when a turn completes. Merge the turn
/// checkpoint so sessions whose first (or latest) turn is still running, or
/// died mid-turn, still show their conversation including the pending prompt.
pub(super) fn admin_transcript_view(
    transcript: Option<Vec<u8>>,
    checkpoint: Option<Vec<u8>>,
    progress: Option<LiveTurnProgress>,
) -> Option<Vec<u8>> {
    let checkpoint: Option<serde_json::Value> =
        checkpoint.and_then(|b| serde_json::from_slice(&b).ok());
    let unfinished = checkpoint
        .as_ref()
        .and_then(|c| c.get("unfinished").or_else(|| c.get("in_flight")))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or_default();
    let pending = checkpoint
        .as_ref()
        .filter(|_| unfinished || transcript.is_none());
    let mut saved: serde_json::Value = match &transcript {
        Some(bytes) => serde_json::from_slice(bytes).ok()?,
        None => serde_json::json!({ "turns": [] }),
    };
    let encode = |mut view| {
        session_index::redact_replay(&mut view);
        serde_json::to_vec(&view).ok()
    };
    let Some(cp) = pending else {
        return transcript.and_then(|_| encode(saved));
    };
    let prompt = cp["prompt"].as_str().unwrap_or_default();
    let mut history = cp["context"]["history"]
        .as_array()
        .cloned()
        .or_else(|| {
            saved["context"]["history"]
                .as_array()
                .filter(|h| !h.is_empty())
                .cloned()
        })
        .or_else(|| saved["relay_history"].as_array().cloned())
        .unwrap_or_default();
    match &cp["context"]["current_message"] {
        serde_json::Value::Null if !prompt.is_empty() => history.push(serde_json::json!({
            "role": "user",
            "content": [{"type": "text", "text": prompt}],
        })),
        serde_json::Value::Null => {}
        message => history.push(message.clone()),
    }
    if history.is_empty() {
        return transcript.and_then(|_| encode(saved));
    }
    // The viewer prefers `context.history`; drop the stale one so the merged
    // relay history (which includes the pending turn) is shown.
    if let Some(obj) = saved.as_object_mut() {
        obj.remove("context");
        obj.insert("relay_history".into(), serde_json::Value::Array(history));
        obj.insert("in_flight".into(), unfinished.into());
        // An abandoned checkpoint still has a prompt, but no running agent.
        obj.insert("live_progress".into(), serde_json::json!(progress));
        obj.insert("turn_started_at".into(), cp["updated_at_unix_s"].clone());
    }
    encode(saved)
}
