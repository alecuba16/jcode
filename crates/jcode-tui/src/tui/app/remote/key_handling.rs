mod loop_commands;
#[path = "key_handling/rewind.rs"]
mod rewind;
mod session_commands;
mod submit;
mod update;
use rewind::*;
#[path = "key_handling_runtime_commands.rs"]
mod runtime_commands;
use runtime_commands::{
    apply_remote_effort_direction, apply_remote_speed_direction, request_remote_service_tier,
    ssh_runtime_command,
};

use super::session_persistence::set_remote_improve_mode;
use super::*;
use crate::tui::app as app_mod;
use crate::tui::app::PendingRemoteRewindNotice;
use crate::tui::core;

#[cfg(test)]
mod ssh_runtime_routing_tests {
    #[test]
    fn ssh_runtime_aliases_preserve_arguments_and_confirmation() {
        for (input, command, args) in [
            ("/logout openai", "logout", vec!["openai"]),
            (
                "/logout openai confirm",
                "logout",
                vec!["openai", "confirm"],
            ),
            ("/wrapped status", "productivity", vec!["status"]),
            ("/goals", "initiatives", vec![]),
            ("/model-status", "provider_test_coverage", vec![]),
            ("/z", "premium", vec!["normal"]),
            ("/zz", "premium", vec!["toggle-one"]),
            ("/zzz", "premium", vec!["toggle-zero"]),
            ("/zstatus", "premium", vec!["status"]),
        ] {
            let (actual, actual_args) = super::ssh_runtime_command(input).unwrap();
            assert_eq!(actual, command, "{input}");
            assert_eq!(actual_args, args, "{input}");
        }
        for input in [
            "/contextual skill",
            "/home/vm/info",
            "/logout-custom-skill",
            "/improve-custom-skill",
            "/fast-default-custom",
        ] {
            assert!(super::ssh_runtime_command(input).is_none(), "{input}");
        }
    }
}

pub(in crate::tui::app) use submit::submit_prepared_remote_enter_input;
#[cfg(test)]
pub(in crate::tui::app) use update::reload_stale_remote_server_before_update;
pub(in crate::tui::app) use update::{
    handle_remote_char_input, handle_remote_update_command, send_interleave_now,
};

impl App {
    pub(super) async fn handle_account_picker_command_remote(
        &mut self,
        remote: &mut RemoteConnection,
        command: crate::tui::account_picker::AccountPickerCommand,
    ) -> Result<()> {
        match command {
            crate::tui::account_picker::AccountPickerCommand::OpenAccountCenter {
                provider_filter,
            } => self.open_account_center(provider_filter.as_deref()),
            crate::tui::account_picker::AccountPickerCommand::OpenAddReplaceFlow {
                provider_filter,
            } => self.open_account_add_replace_flow(provider_filter.as_deref()),
            crate::tui::account_picker::AccountPickerCommand::SubmitInput(input) => {
                crate::tui::app::auth::handle_account_command_remote(self, &input, remote).await?;
            }
            crate::tui::account_picker::AccountPickerCommand::PromptValue {
                prompt,
                command_prefix,
                empty_value,
                status_notice,
            } => self.prompt_account_value(prompt, command_prefix, empty_value, status_notice),
            crate::tui::account_picker::AccountPickerCommand::PromptNew { provider } => {
                self.prompt_new_account_label(provider)
            }
            other => {
                if let Some(command) = crate::tui::app::auth::account_command_from_picker(&other) {
                    crate::tui::app::auth::execute_account_command_remote(self, command, remote)
                        .await?;
                }
            }
        }
        Ok(())
    }
}

pub(in crate::tui::app) async fn handle_remote_key(
    app: &mut App,
    code: KeyCode,
    modifiers: KeyModifiers,
    remote: &mut RemoteConnection,
) -> Result<()> {
    handle_remote_key_internal(app, code, modifiers, remote, None).await
}

#[path = "key_handling/key_events.rs"]
mod key_events;
pub(in crate::tui::app) use key_events::handle_remote_key_event;
use key_events::handle_remote_key_internal;

fn queue_prepared_remote_input(app: &mut App, prepared: input::PreparedInput) {
    input::stage_queued_input(app, prepared);
}

#[cfg(test)]
mod recovery_queue_guard_tests {
    use super::*;

    #[test]
    fn image_queue_preserves_payload_and_order() {
        let mut app = app_mod::tests::create_test_app();
        app.queued_messages.push("already queued".to_string());
        let images = vec![("image/png".to_string(), "private image payload".to_string())];
        queue_prepared_remote_input(
            &mut app,
            input::PreparedInput {
                raw_input: "[pasted text]".to_string(),
                expanded: "expanded private prompt".to_string(),
                file_chips: Vec::new(),
                images: images.clone(),
            },
        );
        assert!(app.input.is_empty());
        assert_eq!(app.queued_images, images);
        assert_eq!(
            app.queued_messages,
            vec!["already queued", "expanded private prompt"]
        );
    }

    #[test]
    fn image_queue_recall_preserves_distinct_markers_and_payloads() {
        let mut app = app_mod::tests::create_test_app();
        for data in ["first", "second"] {
            app.input = "inspect [image 1]".into();
            app.pending_images.push(("image/png".into(), data.into()));
            input::queue_message(&mut app);
        }
        assert!(input::retrieve_pending_message_for_edit(&mut app));
        assert_eq!(app.input, "inspect [image 1]\n\ninspect [image 2]");
        assert_eq!(app.pending_images[0].1, "first");
        assert_eq!(app.pending_images[1].1, "second");
        assert!(app.queued_images.is_empty());
    }

    #[test]
    fn text_queue_staging_preserves_submission_order() {
        let mut app = app_mod::tests::create_test_app();
        app.queued_messages.push("first".to_string());
        queue_prepared_remote_input(
            &mut app,
            input::PreparedInput {
                raw_input: "second".to_string(),
                expanded: "expanded second".to_string(),
                file_chips: Vec::new(),
                images: Vec::new(),
            },
        );
        assert_eq!(app.queued_messages, vec!["first", "expanded second"]);
    }
}

/// The composer can hot-reload independently of its daemon. Catch a stale
/// connection before dispatching a turn, queueing or steering with a clip.
fn take_remote_draft(app: &mut App, remote: &RemoteConnection) -> Option<input::PreparedInput> {
    if app.intercept_login_or_chat_key() {
        return None;
    }
    input::promote_dropped_images(app);
    if let Some(reason) = remote.video_send_error(&app.pending_images) {
        app.push_display_message(DisplayMessage::error(reason));
        return None;
    }
    Some(input::take_promoted_input(app))
}

/// Everything a plain Enter does with the composer contents in a remote
/// session: slash commands, shell commands, and prompts. Shared by the key
/// handler and by the turn-end dispatcher for commands queued with Ctrl+Enter.
pub(in crate::tui::app) async fn submit_remote_enter_input(
    app: &mut App,
    remote: &mut RemoteConnection,
) -> Result<()> {
    if app.activate_picker_from_preview() {
        return Ok(());
    }
    if !app.input.is_empty() {
        let command = input::expand_paste_placeholders(app, &app.input)
            .trim()
            .to_string();
        if !app_mod::commands_cloud::check_cloud_handoff_input(app, &command) {
            return Ok(());
        }
        if app.cloud_handoff_blocks_work()
            && app_mod::commands_cloud::parse_cloud_command(app.input.trim()).is_none()
        {
            app.set_status_notice(
                "Cloud handoff pending. Use /cloud cancel before submitting more work.",
            );
            return Ok(());
        }
        let Some(prepared) = take_remote_draft(app, remote) else {
            return Ok(());
        };
        return submit_prepared_remote_enter_input(app, remote, prepared).await;
    }
    Ok(())
}
