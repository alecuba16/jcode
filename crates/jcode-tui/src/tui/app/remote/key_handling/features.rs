use super::super::*;

pub(super) async fn handle_feature_review_commands(
    app: &mut App,
    remote: &mut RemoteConnection,
    trimmed: &str,
) -> Result<bool> {
    if trimmed == "/autoreview" || trimmed == "/autoreview status" {
        app.push_display_message(DisplayMessage::system(
            app_mod::commands::autoreview_status_message(app),
        ));
        return Ok(true);
    }

    if trimmed == "/autojudge" || trimmed == "/autojudge status" {
        app.push_display_message(DisplayMessage::system(
            app_mod::commands::autojudge_status_message(app),
        ));
        return Ok(true);
    }

    if trimmed == "/autoreview on" {
        remote
            .set_feature(crate::protocol::FeatureToggle::Autoreview, true)
            .await?;
        app.set_autoreview_feature_enabled(true);
        app.set_status_notice("Autoreview: ON");
        app.push_display_message(DisplayMessage::system(
            "Autoreview enabled for this session.".to_string(),
        ));
        return Ok(true);
    }

    if trimmed == "/autoreview off" {
        remote
            .set_feature(crate::protocol::FeatureToggle::Autoreview, false)
            .await?;
        app.set_autoreview_feature_enabled(false);
        app.set_status_notice("Autoreview: OFF");
        app.push_display_message(DisplayMessage::system(
            "Autoreview disabled for this session.".to_string(),
        ));
        return Ok(true);
    }

    if trimmed == "/autoreview now" {
        let parent_session_id = app_mod::commands::current_feedback_target_session_id(app);
        app_mod::commands::queue_review_spawn_remote(
            app,
            "Autoreview",
            parent_session_id.clone(),
            app_mod::commands::build_autoreview_startup_message(&parent_session_id),
            app_mod::commands::current_autoreview_model_override(app),
            None,
        );
        if app.is_processing {
            app.set_status_notice("Autoreview queued");
        } else {
            app.pending_split_request = false;
            begin_remote_split_launch(app, "Autoreview");
            if let Err(error) = remote.split().await {
                finish_remote_split_launch(app);
                app.pending_split_startup_message = None;
                app.pending_split_parent_session_id = None;
                app.pending_split_prompt = None;
                app.pending_split_model_override = None;
                app.pending_split_provider_key_override = None;
                app.pending_split_label = None;
                app.push_display_message(DisplayMessage::error(format!(
                    "Failed to launch autoreview session: {}",
                    error
                )));
                app.set_status_notice("Autoreview launch failed");
            }
        }
        return Ok(true);
    }

    if trimmed == "/autojudge on" {
        remote
            .set_feature(crate::protocol::FeatureToggle::Autojudge, true)
            .await?;
        app.set_autojudge_feature_enabled(true);
        app.set_status_notice("Autojudge: ON");
        app.push_display_message(DisplayMessage::system(
            "Autojudge enabled for this session.".to_string(),
        ));
        return Ok(true);
    }

    if trimmed == "/autojudge off" {
        remote
            .set_feature(crate::protocol::FeatureToggle::Autojudge, false)
            .await?;
        app.set_autojudge_feature_enabled(false);
        app.set_status_notice("Autojudge: OFF");
        app.push_display_message(DisplayMessage::system(
            "Autojudge disabled for this session.".to_string(),
        ));
        return Ok(true);
    }

    if trimmed == "/autojudge now" {
        let parent_session_id = app_mod::commands::current_feedback_target_session_id(app);
        app_mod::commands::queue_review_spawn_remote(
            app,
            "Autojudge",
            parent_session_id.clone(),
            app_mod::commands::build_autojudge_startup_message(&parent_session_id),
            app_mod::commands::current_autojudge_model_override(app),
            None,
        );
        if app.is_processing {
            app.set_status_notice("Autojudge queued");
        } else {
            app.pending_split_request = false;
            begin_remote_split_launch(app, "Autojudge");
            if let Err(error) = remote.split().await {
                finish_remote_split_launch(app);
                app.pending_split_startup_message = None;
                app.pending_split_parent_session_id = None;
                app.pending_split_prompt = None;
                app.pending_split_model_override = None;
                app.pending_split_provider_key_override = None;
                app.pending_split_label = None;
                app.push_display_message(DisplayMessage::error(format!(
                    "Failed to launch autojudge session: {}",
                    error
                )));
                app.set_status_notice("Autojudge launch failed");
            }
        }
        return Ok(true);
    }

    if trimmed == "/review" {
        let (model_override, provider_key_override) =
            app_mod::commands::current_review_model_override(app);
        let parent_session_id = app_mod::commands::current_feedback_target_session_id(app);
        app_mod::commands::queue_review_spawn_remote(
            app,
            "Review",
            parent_session_id.clone(),
            app_mod::commands::build_review_startup_message(&parent_session_id),
            model_override,
            provider_key_override,
        );
        if app.is_processing {
            app.set_status_notice("Review queued");
        } else {
            app.pending_split_request = false;
            begin_remote_split_launch(app, "Review");
            if let Err(error) = remote.split().await {
                finish_remote_split_launch(app);
                app.pending_split_startup_message = None;
                app.pending_split_parent_session_id = None;
                app.pending_split_prompt = None;
                app.pending_split_model_override = None;
                app.pending_split_provider_key_override = None;
                app.pending_split_label = None;
                app.push_display_message(DisplayMessage::error(format!(
                    "Failed to launch review session: {}",
                    error
                )));
                app.set_status_notice("Review launch failed");
            }
        }
        return Ok(true);
    }

    if trimmed == "/judge" {
        let (model_override, provider_key_override) =
            app_mod::commands::current_judge_model_override(app);
        let parent_session_id = app_mod::commands::current_feedback_target_session_id(app);
        app_mod::commands::queue_review_spawn_remote(
            app,
            "Judge",
            parent_session_id.clone(),
            app_mod::commands::build_judge_startup_message(&parent_session_id),
            model_override,
            provider_key_override,
        );
        if app.is_processing {
            app.set_status_notice("Judge queued");
        } else {
            app.pending_split_request = false;
            begin_remote_split_launch(app, "Judge");
            if let Err(error) = remote.split().await {
                finish_remote_split_launch(app);
                app.pending_split_startup_message = None;
                app.pending_split_parent_session_id = None;
                app.pending_split_prompt = None;
                app.pending_split_model_override = None;
                app.pending_split_provider_key_override = None;
                app.pending_split_label = None;
                app.push_display_message(DisplayMessage::error(format!(
                    "Failed to launch judge session: {}",
                    error
                )));
                app.set_status_notice("Judge launch failed");
            }
        }
        return Ok(true);
    }

    if trimmed.starts_with("/autoreview ") {
        app.push_display_message(DisplayMessage::error(
            "Usage: /autoreview [on|off|status|now]".to_string(),
        ));
        return Ok(true);
    }

    if trimmed.starts_with("/autojudge ") {
        app.push_display_message(DisplayMessage::error(
            "Usage: /autojudge [on|off|status|now]".to_string(),
        ));
        return Ok(true);
    }

    if trimmed.starts_with("/review ") {
        app.push_display_message(DisplayMessage::error("Usage: /review".to_string()));
        return Ok(true);
    }

    if trimmed.starts_with("/judge ") {
        app.push_display_message(DisplayMessage::error("Usage: /judge".to_string()));
        return Ok(true);
    }

    if trimmed == "/memory status" {
        let default_enabled = crate::config::config().features.memory;
        app.push_display_message(DisplayMessage::system(format!(
            "Memory feature: {} (config default: {})",
            if app.memory_enabled {
                "enabled"
            } else {
                "disabled"
            },
            if default_enabled {
                "enabled"
            } else {
                "disabled"
            }
        )));
        return Ok(true);
    }

    if trimmed == "/memory" {
        let new_state = !app.memory_enabled;
        remote
            .set_feature(crate::protocol::FeatureToggle::Memory, new_state)
            .await?;
        app.set_memory_feature_enabled(new_state);
        let label = if new_state { "ON" } else { "OFF" };
        app.set_status_notice(format!("Memory: {}", label));
        app.push_display_message(DisplayMessage::system(format!(
            "Memory feature {} for this session.",
            if new_state { "enabled" } else { "disabled" }
        )));
        return Ok(true);
    }

    if trimmed == "/memory on" {
        remote
            .set_feature(crate::protocol::FeatureToggle::Memory, true)
            .await?;
        app.set_memory_feature_enabled(true);
        app.set_status_notice("Memory: ON");
        app.push_display_message(DisplayMessage::system(
            "Memory feature enabled for this session.".to_string(),
        ));
        return Ok(true);
    }

    if trimmed == "/memory off" {
        remote
            .set_feature(crate::protocol::FeatureToggle::Memory, false)
            .await?;
        app.set_memory_feature_enabled(false);
        app.set_status_notice("Memory: OFF");
        app.push_display_message(DisplayMessage::system(
            "Memory feature disabled for this session.".to_string(),
        ));
        return Ok(true);
    }

    if trimmed.starts_with("/memory ") {
        app.push_display_message(DisplayMessage::error(
            "Usage: /memory [on|off|status]".to_string(),
        ));
        return Ok(true);
    }

    Ok(false)
}
