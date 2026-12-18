use super::super::*;

pub(super) fn handle(
    app: &mut App,
    content: String,
    display_role: Option<String>,
    point: String,
    tools_skipped: Option<usize>,
) -> bool {
    crate::logging::info(&format!(
        "REMOTE_INTERRUPT_EVENT_RECEIVED kind=soft_interrupt_injected session={:?} point={} display_role={:?} tools_skipped={:?} content_bytes={} content_chars={} pending_soft_interrupts={}",
        app.remote_session_id,
        point,
        display_role,
        tools_skipped,
        content.len(),
        content.chars().count(),
        app.pending_soft_interrupts.len()
    ));
    let ops = app.stream_buffer.flush();
    app.apply_stream_ops(ops);
    if !app.streaming.streaming_text.is_empty() {
        let duration = app.display_turn_duration_secs();
        let flushed = app.take_streaming_text();
        let flushed = app.collapse_reasoning_for_commit(flushed);
        if !flushed.trim().is_empty() {
            app.push_display_message(DisplayMessage {
                role: "assistant".to_string(),
                content: flushed,
                tool_calls: vec![],
                duration_secs: duration,
                title: None,
                tool_data: None,
            });
        }
        app.push_turn_footer(duration);
    }
    let (role, swarm) =
        crate::tui::app::remote_notifications::prepare_remote_wake_display(display_role, &content);
    let injected_images = if jcode_session_types::transcript::is_human(&role) {
        app.mark_soft_interrupt_injected(&content)
    } else {
        Vec::new()
    };
    if let Some(swarm) = swarm {
        app.push_display_message(swarm);
    } else if role == "background_task" {
        if let Some(completed) =
            crate::message::parse_background_task_notification_markdown(&content)
        {
            let status = if completed.status.contains("completed") {
                crate::tui::BackgroundTaskRowStatus::Completed
            } else {
                crate::tui::BackgroundTaskRowStatus::Failed
            };
            let label = crate::message::background_task_display_label(
                &completed.tool_name,
                completed.display_name.as_deref(),
            );
            app.finish_background_task(completed.task_id, label, status);
        }
        app.push_display_message(DisplayMessage::background_task(content.clone()));
    } else if role == "file_activity"
        || (role == "system" && content.starts_with("⚠ File activity: "))
    {
        if app.file_activity_stack.is_none() {
            let row = crate::tui::app::remote_notifications::typed_file_activity_display_message(
                &content,
            )
            .unwrap_or_else(|| DisplayMessage::system(content.clone()));
            app.push_display_message(row);
        }
    } else if matches!(role.as_str(), "system" | "user")
        && let Some(summary) = crate::todo::auto_poke_display_summary(&content)
    {
        app.push_display_message(DisplayMessage::system(summary.to_owned()));
    } else if let Some(reminder) =
        crate::tui::app::turn::system_reminder::system_reminder_body(&content)
    {
        let annotates_swarm_row = app
            .display_messages()
            .last()
            .is_some_and(|message| message.role == "swarm");
        if !annotates_swarm_row && !reminder.is_empty() {
            let shown =
                crate::tui::app::turn::system_reminder::late_mcp_announcement_summary(reminder)
                    .unwrap_or_else(|| reminder.to_string());
            app.push_display_message(
                DisplayMessage::system(shown).with_title("Context notification"),
            );
        }
    } else if role == jcode_tui_messages::jarvis::JARVIS_USER_ROLE {
        app.push_display_message(DisplayMessage::jarvis_user(content.clone()));
        if !injected_images.is_empty() {
            app.publish_user_image_previews(&injected_images);
        }
    } else {
        let is_user = role == "user";
        let title = (role == "system").then(|| "Context notification".to_string());
        app.push_display_message(DisplayMessage {
            role,
            content,
            tool_calls: vec![],
            duration_secs: None,
            title,
            tool_data: None,
        });
        if is_user && !injected_images.is_empty() {
            app.publish_user_image_previews(&injected_images);
        }
    }
    if let Some(n) = tools_skipped {
        app.set_status_notice(format!("⚡ {} tool(s) skipped", n));
    }
    false
}
