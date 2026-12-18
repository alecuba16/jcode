use super::{App, expand_matching_paste, insert_input_text, paste_placeholder};

pub(in crate::tui::app) fn handle_text_paste(app: &mut App, text: String) {
    if app.pending_login.is_none()
        && app.input.trim().is_empty()
        && let Some(warning) = crate::provider_catalog::chat_key_warning(&text)
    {
        app.reject_chat_key(warning);
        return;
    }
    crate::logging::info(&format!(
        "Text paste: {} chars, {} lines",
        text.len(),
        text.lines().count()
    ));

    let line_count = text.lines().count().max(1);
    if line_count < 5 {
        insert_input_text(app, &text);
        return;
    }
    if expand_matching_paste(app, &text) {
        return;
    }

    let placeholder = paste_placeholder(&text);
    app.pasted_contents.push(text);
    insert_input_text(app, &placeholder);
}
