use super::*;

impl App {
    pub(crate) const AUTO_RETRY_MAX_ATTEMPTS: u8 = 3;

    pub(crate) fn auto_retry_provider_profile_key(&self) -> Option<String> {
        let remote_name = self
            .is_remote
            .then_some(self.remote_provider_name.as_deref())
            .flatten()
            .map(str::trim)
            .filter(|name| !name.is_empty());
        let Some(remote_name) = remote_name else {
            return self.session.provider_key.clone();
        };
        if let Some(profile_id) =
            crate::provider_catalog::openai_compatible_profile_id_for_display_name(remote_name)
        {
            return Some(profile_id.to_string());
        }
        if crate::config::config().providers.contains_key(remote_name) {
            return Some(remote_name.to_string());
        }
        let normalized = remote_name.to_ascii_lowercase();
        let key = match normalized.as_str() {
            "jcode" | "jcode subscription" => "jcode",
            "anthropic" | "claude" | "claude cli" => "claude",
            "openai" => "openai",
            "azure openai" => "azure-openai",
            "github copilot" | "copilot" => "copilot",
            "openrouter" => "openrouter",
            "cursor" => "cursor",
            "gemini" | "google" => "gemini",
            "antigravity" => "antigravity",
            "bedrock" | "aws bedrock" => "bedrock",
            other => other,
        };
        Some(key.to_string())
    }

    pub(crate) fn effective_auto_retry_base_delay_secs(&self) -> u64 {
        if let Some(key) = self.auto_retry_provider_profile_key()
            && let Some(profile) = crate::config::config().providers.get(&key)
            && let Some(value) = profile.auto_retry_base_delay_secs
        {
            return jcode_config_types::clamp_auto_retry_base_delay_secs(value);
        }
        jcode_config_types::clamp_auto_retry_base_delay_secs(
            crate::config::config().provider.auto_retry_base_delay_secs,
        )
    }

    pub(crate) fn effective_auto_retry_enabled(&self) -> bool {
        if let Some(key) = self.auto_retry_provider_profile_key()
            && let Some(profile) = crate::config::config().providers.get(&key)
            && let Some(value) = profile.auto_retry_enabled
        {
            return value;
        }
        crate::config::config().provider.auto_retry_enabled
    }

    pub(crate) fn effective_auto_retry_max_attempts(&self) -> u8 {
        if let Some(key) = self.auto_retry_provider_profile_key()
            && let Some(profile) = crate::config::config().providers.get(&key)
            && let Some(value) = profile.auto_retry_max_attempts
        {
            return value;
        }
        crate::config::config().provider.auto_retry_max_attempts
    }
}

pub(super) fn drop_pending_remote_retry(app: &mut App) -> bool {
    if app
        .rate_limit_pending_message
        .as_ref()
        .is_some_and(|pending| pending.is_system)
    {
        app.rate_limit_pending_message = None;
    } else {
        app.restore_terminal_remote_retry_input();
    }
    if matches!(app.status, ProcessingStatus::WaitingForNetwork { .. }) {
        app.status = ProcessingStatus::Idle;
        app.status_detail = None;
    }
    app.restore_failed_input_to_box();
    app.push_display_message(DisplayMessage::system(
        "Auto-retry disabled; not resending pending remote message.".to_string(),
    ));
    true
}
