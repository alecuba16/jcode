use std::collections::HashSet;

use crate::session::{self, Session};

use super::super::{PreviewMessage, loading::PREVIEW_MESSAGE_LIMIT};

pub(in crate::tui::session_picker) fn build_messages_preview(
    session: &Session,
) -> Vec<PreviewMessage> {
    build_messages_preview_with_offset(session).0
}

/// Trailing preview messages plus the number of user prompts dropped from the
/// head, so the preview can number prompts globally like the live chat.
pub(in crate::tui::session_picker) fn build_messages_preview_with_offset(
    session: &Session,
) -> (Vec<PreviewMessage>, usize) {
    let rendered = session::render_messages(session);
    let skip = rendered.len().saturating_sub(PREVIEW_MESSAGE_LIMIT);
    // Long tool runs must not push the user's own prompts out of the preview.
    // Before the trailing window keep only (the newest) human prompts.
    let is_prompt =
        |msg: &session::RenderedMessage| msg.role == "user" && !msg.content.trim().is_empty();
    let older: Vec<usize> = (0..skip).filter(|&i| is_prompt(&rendered[i])).collect();
    let kept_from = older.len().saturating_sub(PREVIEW_MESSAGE_LIMIT);
    let hidden_prompts = kept_from;
    let keep: HashSet<usize> = older[kept_from..].iter().copied().collect();
    let preview = rendered
        .into_iter()
        .enumerate()
        .filter(|(i, _)| *i >= skip || keep.contains(i))
        .map(|(_, msg)| msg)
        .map(crate::tui::DisplayMessage::from_rendered_message)
        .map(|msg| PreviewMessage {
            role: msg.role,
            content: msg.content,
            tool_calls: msg.tool_calls,
            tool_data: msg.tool_data,
            duration_secs: msg.duration_secs,
            title: msg.title,
            timestamp: None,
        })
        .collect();
    (preview, hidden_prompts)
}
