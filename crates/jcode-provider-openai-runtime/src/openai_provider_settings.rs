use super::*;

pub(super) fn set_reasoning_effort(provider: &OpenAIProvider, effort: &str) -> Result<()> {
    let requested = effort.trim().to_ascii_lowercase();
    if !requested.is_empty()
        && requested != "persistent"
        && jcode_provider_core::canonical_reasoning_effort(&requested).is_none()
        && !jcode_base::prompt::is_swarm_effort(&requested)
    {
        anyhow::bail!(
            "Unsupported OpenAI reasoning effort '{}'; expected none|minimal|low|medium|high|xhigh|max|persistent|swarm",
            effort
        );
    }
    let normalized = OpenAIProvider::normalize_reasoning_effort(effort);
    if let Some(requested) = normalized.as_deref()
        && !jcode_base::prompt::is_swarm_effort(requested)
    {
        let available = provider.available_efforts();
        if !available.contains(&requested) {
            anyhow::bail!(
                "OpenAI reasoning effort '{}' is not supported by model '{}' (available: {})",
                requested,
                provider.model(),
                available
                    .into_iter()
                    .filter(|effort| !jcode_base::prompt::is_swarm_effort(effort))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
    }
    match provider.reasoning_effort.write() {
        Ok(mut guard) => {
            *guard = normalized;
            Ok(())
        }
        Err(poisoned) => {
            *poisoned.into_inner() = normalized;
            Ok(())
        }
    }
}

pub(super) fn set_service_tier(provider: &OpenAIProvider, service_tier: &str) -> Result<()> {
    let normalized = OpenAIProvider::normalize_service_tier(service_tier)?;
    if normalized
        .as_deref()
        .is_some_and(|tier| !provider.supports_service_tier(&provider.model(), tier))
    {
        anyhow::bail!(
            "Service tier '{}' is not supported for OpenAI model '{}'. Available tiers: {} (or off)",
            service_tier,
            provider.model(),
            provider.available_service_tiers().join(", ")
        );
    }
    let mut guard = provider
        .service_tier
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *guard = normalized;
    Ok(())
}

pub(super) fn set_transport(provider: &OpenAIProvider, transport: &str) -> Result<()> {
    if is_chatgpt_web_model(&provider.model()) {
        if transport.trim().eq_ignore_ascii_case("browser") {
            return Ok(());
        }
        anyhow::bail!(
            "The '{}' model always uses the browser transport; available transport: browser",
            CHATGPT_WEB_MODEL
        );
    }
    let mode = match transport.trim().to_ascii_lowercase().as_str() {
        "auto" => OpenAITransportMode::Auto,
        "https" | "http" | "sse" => OpenAITransportMode::HTTPS,
        "websocket" | "ws" | "wss" => OpenAITransportMode::WebSocket,
        other => anyhow::bail!(
            "Unknown transport '{}'. Use: auto, https, or websocket.",
            other
        ),
    };
    match provider.transport_mode.try_write() {
        Ok(mut guard) => {
            let clears_persistent_chain = matches!(mode, OpenAITransportMode::HTTPS);
            *guard = mode;
            drop(guard);
            if clears_persistent_chain {
                provider.clear_persistent_ws_try(
                    "switching OpenAI transport to HTTPS invalidated the websocket chain",
                );
            }
            Ok(())
        }
        Err(_) => Err(anyhow::anyhow!(
            "Cannot change transport while a request is in progress"
        )),
    }
}
