use super::scroll_delta::{key_scroll_delta, mouse_scroll_delta};
use super::{App, DisplayMessage, RemoteConnection, Result, handle_remote_key_event};
use crossterm::event::{Event, KeyEventKind, MouseEventKind};
use ratatui::{DefaultTerminal, Terminal, backend::Backend};
use std::time::Instant;

pub(in crate::tui::app) async fn handle_terminal_event(
    app: &mut App,
    terminal: &mut DefaultTerminal,
    remote: &mut RemoteConnection,
    event: Option<std::result::Result<Event, std::io::Error>>,
) -> Result<bool> {
    let mut needs_redraw = apply_terminal_event(app, terminal, remote, event).await?;
    const MAX_DRAINED_EVENTS_PER_WAKE: usize = 32;
    for _ in 0..MAX_DRAINED_EVENTS_PER_WAKE {
        if let Ok(Some(event)) = crate::tui::terminal_events::try_read() {
            needs_redraw |= apply_terminal_event(app, terminal, remote, Some(Ok(event))).await?;
        } else {
            break;
        }
    }
    Ok(needs_redraw)
}

pub(in crate::tui::app) async fn apply_terminal_event<B: Backend>(
    app: &mut App,
    _terminal: &mut Terminal<B>,
    remote: &mut RemoteConnection,
    event: Option<std::result::Result<Event, std::io::Error>>,
) -> Result<bool> {
    let mut needs_redraw = false;
    let mut input_attribution = crate::tui::ui::FrameInputAttribution {
        event: None,
        scroll_delta: None,
        model_picker_open: app
            .inline_interactive_state
            .as_ref()
            .is_some_and(|state| state.kind == crate::tui::PickerKind::Model),
    };
    match event {
        Some(Ok(Event::FocusGained)) => {
            crate::tui::reapply_configured_terminal_modes_after_focus();
            input_attribution.event = Some("focus_gained".to_string());
            needs_redraw |= app.set_client_focused(true);
            app.note_client_focus(true);
        }
        Some(Ok(Event::FocusLost)) => {
            input_attribution.event = Some("focus_lost".to_string());
            app.set_client_focused(false);
        }
        Some(Ok(Event::Key(key))) => {
            let key = jcode_tui_core::korean_input::normalize_key_event(key);
            crate::tui::ui::note_key_event_read();
            input_attribution.event = Some(if app.remote_login.is_some() {
                "ssh_login_key".to_string()
            } else {
                format!("key:{:?}:{:?}", key.code, key.kind)
            });
            input_attribution.scroll_delta = key_scroll_delta(&key);
            app.note_client_interaction();
            let before_release =
                (key.kind == KeyEventKind::Release).then(|| app.key_release_visible_state());
            app.update_copy_badge_key_event(key);
            app.observe_voice_key_release(&key);
            if !app.handle_voice_key_event(&key)
                && matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat)
            {
                handle_remote_key_event(app, key, remote).await?;
                if let Some(selection) = app.pending_route_selection.take() {
                    app.cancel_pending_provider_failover("Provider auto-switch canceled");
                    app.pending_model_switch = None;
                    // Manual route selections persist the confirmed model as
                    // the config default, but a fallback offer is a recovery
                    // route, not a preference change: keep the saved default.
                    let persist = app.pending_fallback_resend.is_none();
                    match remote.set_route_selection(selection.clone(), persist).await {
                        Ok(id) => {
                            // Manual fallback offers use unrestricted SetRoute,
                            // but need the same exact acknowledgement fence as
                            // automatic failover before releasing their resend.
                            if app.pending_fallback_resend.is_some() {
                                app.pending_automatic_failover_route = Some(selection);
                                app.pending_automatic_failover_request_id = Some(id);
                                app.pending_automatic_failover_started = Some(Instant::now());
                            }
                            app.remote_model_switch_in_flight = true;
                            forward_pending_reasoning_effort(app, remote).await;
                        }
                        Err(error) => {
                            app.pending_reasoning_effort = None;
                            // A fallback-offer resend must not fire without its
                            // route switch; drop it with the failed request.
                            if let Some(payload) = app.pending_fallback_resend.take() {
                                app.restore_failover_payload(payload);
                            }
                            app.push_display_message(DisplayMessage::error(format!(
                                "Failed to request model switch: {}",
                                error
                            )));
                            app.set_status_notice("Model switch failed");
                        }
                    }
                } else if let Some(spec) = app.pending_model_switch.take() {
                    app.cancel_pending_provider_failover("Provider auto-switch canceled");
                    match remote.set_model(&spec, true).await {
                        Ok(_) => {
                            app.remote_model_switch_in_flight = true;
                            forward_pending_reasoning_effort(app, remote).await;
                        }
                        Err(error) => {
                            app.pending_reasoning_effort = None;
                            app.push_display_message(DisplayMessage::error(format!(
                                "Failed to request model switch: {}",
                                error
                            )));
                            app.set_status_notice("Model switch failed");
                        }
                    }
                }
                if let Some(selection) = app.pending_account_picker_action.take() {
                    if let crate::tui::AccountPickerAction::Switch { provider_id, label } =
                        selection
                    {
                        let command =
                            super::super::auth::AccountCommand::Switch { provider_id, label };
                        if let Err(error) =
                            super::super::auth::execute_account_command_remote(app, command, remote)
                                .await
                        {
                            app.push_display_message(DisplayMessage::error(format!(
                                "Failed to request remote account switch: {error}"
                            )));
                        }
                    } else {
                        app.remote_account_management_notice();
                    }
                }
            }
            needs_redraw =
                before_release.is_none_or(|before| before != app.key_release_visible_state());
            needs_redraw |= dispatch_compacted_history_load(app, remote).await;
        }
        Some(Ok(Event::Paste(text))) => {
            input_attribution.event = Some(format!("paste:{}", text.len()));
            app.note_client_interaction();
            app.handle_paste(text);
            needs_redraw = true;
        }
        Some(Ok(Event::Mouse(mouse))) => {
            input_attribution.event = Some(format!("mouse:{:?}", mouse.kind));
            input_attribution.scroll_delta = mouse_scroll_delta(&mouse);
            if !matches!(mouse.kind, MouseEventKind::Moved) {
                app.note_client_interaction();
                app.handle_mouse_event(mouse);
                needs_redraw = true;
                needs_redraw |= dispatch_compacted_history_load(app, remote).await;
            }
        }
        Some(Ok(Event::Resize(_, _))) => {
            input_attribution.event = Some("resize".to_string());
            needs_redraw = app.should_redraw_after_resize();
        }
        Some(Err(error)) => input_attribution.event = Some(format!("event_error:{}", error)),
        _ => input_attribution.event = Some("none".to_string()),
    }
    crate::tui::ui::set_frame_input_attribution(input_attribution);
    Ok(needs_redraw)
}

async fn forward_pending_reasoning_effort(app: &mut App, remote: &mut RemoteConnection) {
    let Some(effort) = app.pending_reasoning_effort.take() else {
        return;
    };
    match remote.set_reasoning_effort(&effort).await {
        Ok(()) => {
            app.remote_reasoning_effort = Some(effort);
            app.suppress_next_reasoning_effort_message = true;
        }
        Err(error) => {
            app.push_display_message(DisplayMessage::error(format!(
                "Failed to request reasoning effort '{}': {}",
                effort, error
            )));
            app.set_status_notice("Effort switch failed");
        }
    }
}

pub(in crate::tui::app) async fn dispatch_compacted_history_load(
    app: &mut App,
    remote: &mut RemoteConnection,
) -> bool {
    let Some(visible_messages) = app.take_pending_compacted_history_load() else {
        return false;
    };
    let recent_history = app.recent_history_window_active();
    match remote
        .get_compacted_history(visible_messages, recent_history)
        .await
    {
        Ok(id) => {
            if recent_history {
                app.recent_history_paging.request =
                    Some((id, app.display_messages_version, visible_messages));
            }
            true
        }
        Err(error) => {
            app.restore_pending_compacted_history_load(visible_messages);
            app.set_status_notice(format!("Failed to request older history: {}", error));
            true
        }
    }
}
