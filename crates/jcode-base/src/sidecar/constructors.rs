//! Sidecar construction: backend auto-selection and the configured
//! model/effort wiring for the memory extraction client.

use super::effort::normalized_memory_effort;
use super::{
    DEFAULT_MAX_TOKENS, LLM_BACKEND_AVAILABLE_CACHE, LLM_BACKEND_AVAILABLE_CACHE_TTL,
    LlmBackendAvailabilityCache, MEMORY_SIDECAR_DORMANT_CACHE, MEMORY_SIDECAR_DORMANT_CACHE_TTL,
    MemorySidecarDormantCache, MemorySidecarSelection, SIDECAR_CLAUDE_MODEL, SIDECAR_OPENAI_MODEL,
    Sidecar, SidecarBackend, auth,
};
use std::sync::Arc;
use std::time::Instant;

impl Sidecar {
    /// Create a new sidecar client, auto-selecting the best available backend.
    /// Prefers OpenAI (GPT-5.6 Luna with no reasoning) if creds exist, falls back to Claude.
    pub fn new() -> Self {
        let cfg = &crate::config::config().agents;
        let configured_model = cfg.memory_model.clone();
        let configured_backend = cfg.memory_sidecar_backend.clone();
        Self::with_session_memory_model(configured_model, configured_backend, None)
    }

    /// Create a sidecar with a session-level memory model override.
    ///
    /// Model resolution priority:
    /// 1. `session_memory_model` (marked via TUI model picker, persisted in Session)
    /// 2. `configured_model` (from config `memory_model` or env `JCODE_MEMORY_MODEL`)
    /// 3. Fallback based on `memory_sidecar_fallback` config:
    ///    - `"openai_claude"` (default): try OpenAI, then Claude, then active provider
    ///    - `"provider"`: use the active provider's current model
    ///    - `"none"`: return a dormant sidecar (no model)
    ///
    /// The fallback only applies when NO model is marked. An explicit
    /// `memory_sidecar_backend`, `memory_model`, or session-level marker wins
    /// even when the fallback is `"none"`.
    pub fn with_session_memory_model(
        configured_model: Option<String>,
        configured_backend: Option<String>,
        session_memory_model: Option<String>,
    ) -> Self {
        Self::with_session_memory_model_routed(
            configured_model,
            configured_backend,
            session_memory_model,
            None,
            None,
        )
    }

    /// Resolution plus the session's route for `provider`-backend forks. (Greptile 4835853556)
    /// `session_model` is the session's own model choice, used to build the
    /// route restore request so the fork requests the session's model, not
    /// the daemon's. (Greptile 4843499430)
    pub fn with_session_memory_model_routed(
        configured_model: Option<String>,
        configured_backend: Option<String>,
        session_memory_model: Option<String>,
        session_route: Option<(&str, &str)>,
        session_model: Option<&str>,
    ) -> Self {
        let selection = Self::resolve_memory_sidecar_selection(
            configured_model,
            configured_backend,
            session_memory_model,
        );
        Self::from_selection(selection, session_route, session_model)
    }

    /// Resolve the memory-sidecar selection for the given model inputs.
    /// Split out from [`Sidecar::with_session_memory_model`] so
    /// [`Sidecar::memory_sidecar_dormant`] answers the same question without
    /// building a client: does any level (session > config > persisted TUI
    /// marker) or explicit backend make a memory sidecar available, even when
    /// `memory_sidecar_fallback = "none"`?
    pub(super) fn resolve_memory_sidecar_selection(
        configured_model: Option<String>,
        configured_backend: Option<String>,
        session_memory_model: Option<String>,
    ) -> MemorySidecarSelection {
        // Session-level override wins over config-level.
        let effective_model = session_memory_model
            .filter(|m| !m.is_empty())
            .or_else(|| configured_model.filter(|m| !m.is_empty()));
        match configured_backend.as_deref().map(str::trim) {
            Some("provider") => {
                // Force dispatch through the active agent provider. When
                // a memory model is set (session or config), we pass it to
                // the forked provider via set_model. When unset, the
                // provider keeps its own default model.
                let override_model = effective_model.map(String::from);
                let model = override_model.clone().unwrap_or_else(|| {
                    crate::provider::active_provider_fork()
                        .map(|p| p.model())
                        .unwrap_or_else(|| "provider".to_string())
                });
                MemorySidecarSelection::Active {
                    backend: SidecarBackend::Provider,
                    model,
                    provider_model_override: override_model,
                    forced_backend: true,
                }
            }
            Some("openai") => MemorySidecarSelection::Active {
                backend: SidecarBackend::OpenAI,
                model: effective_model.unwrap_or_else(|| SIDECAR_OPENAI_MODEL.to_string()),
                provider_model_override: None,
                forced_backend: true,
            },
            Some("claude") => MemorySidecarSelection::Active {
                backend: SidecarBackend::Claude,
                model: effective_model.unwrap_or_else(|| SIDECAR_CLAUDE_MODEL.to_string()),
                provider_model_override: None,
                forced_backend: true,
            },
            _ => {
                // "auto" or unset: use the effective memory model if set to
                // route to the right backend. If no model is set, apply the
                // fallback setting.
                if let Some(model) = effective_model {
                    match crate::provider::provider_for_model(&model) {
                        Some("openai") => MemorySidecarSelection::Active {
                            backend: SidecarBackend::OpenAI,
                            model,
                            provider_model_override: None,
                            forced_backend: true,
                        },
                        Some("claude") => MemorySidecarSelection::Active {
                            backend: SidecarBackend::Claude,
                            model,
                            provider_model_override: None,
                            forced_backend: true,
                        },
                        _ => {
                            // Unknown model: route through the active provider.
                            MemorySidecarSelection::Active {
                                backend: SidecarBackend::Provider,
                                model: model.clone(),
                                provider_model_override: Some(model),
                                forced_backend: true,
                            }
                        }
                    }
                } else {
                    // No memory model set at any level. Apply the fallback.
                    let fallback = crate::config::config()
                        .agents
                        .memory_sidecar_fallback
                        .trim()
                        .to_ascii_lowercase();
                    match fallback.as_str() {
                        "provider" => {
                            let model = crate::provider::active_provider_fork()
                                .map(|p| p.model())
                                .unwrap_or_else(|| "provider".to_string());
                            MemorySidecarSelection::Active {
                                backend: SidecarBackend::Provider,
                                model,
                                provider_model_override: None,
                                forced_backend: true,
                            }
                        }
                        "none" => MemorySidecarSelection::Dormant,
                        _ => {
                            // "openai_claude" or unset: legacy auto-select.
                            let (b, m, _) = Self::auto_select_backend();
                            MemorySidecarSelection::Active {
                                backend: b,
                                model: m,
                                provider_model_override: None,
                                forced_backend: false,
                            }
                        }
                    }
                }
            }
        }
    }

    /// The configured `agents.memory_effort`, trimmed; provider-specific
    /// effort IDs stay intact until the selected transport validates them.
    pub(super) fn normalized_configured_memory_effort() -> Option<String> {
        normalized_memory_effort(crate::config::config().agents.memory_effort.clone())
    }

    /// Pin `agents.memory_effort` on a provider fork. The fork is independent
    /// of the main agent (per the Provider fork contract), so this never
    /// disturbs the user's live session effort. Providers without an effort
    /// knob reject; keep their default.
    pub(super) fn pin_memory_effort(
        provider: &Option<Arc<dyn crate::provider::Provider>>,
        effort: Option<&str>,
    ) {
        if let (Some(fork), Some(effort)) = (provider.as_ref(), effort)
            && let Err(err) = fork.set_reasoning_effort(effort)
        {
            crate::logging::warn(&format!(
                "Ignoring memory effort '{effort}' for provider sidecar: {err}"
            ));
        }
    }

    /// Build the client from an explicit resolution outcome. (Greptile 4835853556)
    fn from_selection(
        selection: MemorySidecarSelection,
        session_route: Option<(&str, &str)>,
        session_model: Option<&str>,
    ) -> Self {
        let (backend, model, provider_model_override, dormant, forced_backend) = match selection {
            MemorySidecarSelection::Active {
                backend,
                model,
                provider_model_override,
                forced_backend,
            } => (
                backend,
                model,
                provider_model_override,
                false,
                forced_backend,
            ),
            MemorySidecarSelection::Dormant => {
                (SidecarBackend::Provider, String::new(), None, true, false)
            }
        };

        // Fork the active provider for Provider-backend dispatch. The fork is
        // snapshotted here so the sidecar keeps a stable provider even if the
        // global active provider is swapped between construction and dispatch.
        // Check the backend first: fork refreshes catalogs and reapplies the
        // model, so OpenAI/Claude/dormant sidecars must not pay for a fork
        // they would only discard. (Greptile 4885794358)
        let provider = if backend == SidecarBackend::Provider && !dormant {
            Self::fork_with_session_route(session_route, session_model)
        } else {
            None
        };

        let effort = Self::normalized_configured_memory_effort();
        Self::pin_memory_effort(&provider, effort.as_deref());

        crate::logging::debug(&format!(
            "Sidecar backend selected: {} (model: {}, dormant: {})",
            match backend {
                SidecarBackend::OpenAI => "openai",
                SidecarBackend::Claude => "claude",
                SidecarBackend::Provider => "provider",
            },
            model,
            dormant
        ));

        Self {
            client: crate::provider::shared_http_client(),
            model,
            max_tokens: DEFAULT_MAX_TOKENS,
            backend,
            provider,
            // `agents.memory_effort` pins the reasoning effort on the OpenAI
            // sidecar path; the Claude path derives its thinking budget from
            // it per request (see `claude_reasoning_parts`).
            reasoning_override: effort,
            provider_model_override,
            dormant,
            forced_backend,
        }
    }

    /// Compatibility wrapper for existing tests that called the old
    /// `with_configured_model`. Delegates to `with_session_memory_model`
    /// with no session-level override.
    #[cfg(test)]
    pub(super) fn with_configured_model(
        configured_model: Option<String>,
        configured_backend: Option<String>,
    ) -> Self {
        Self::with_session_memory_model(configured_model, configured_backend, None)
    }

    /// Pick the best available sidecar backend.
    ///
    /// Preference order:
    /// 1. OpenAI GPT-5.6 Luna at reasoning=none if Codex creds exist.
    /// 2. Claude haiku (dedicated fast/cheap OAuth path) if Claude creds exist.
    /// 3. The live agent provider (works for EVERY provider jcode supports:
    ///    Copilot, Antigravity, Gemini, Cursor, Bedrock, OpenRouter, and even
    ///    OpenAI/Claude API-key setups), dispatched via `complete_simple`.
    ///
    /// Only when no provider is registered at all do we fall back to Claude,
    /// which then fails on use with a clear credentials error.
    fn auto_select_backend() -> (
        SidecarBackend,
        String,
        Option<Arc<dyn crate::provider::Provider>>,
    ) {
        if auth::codex::load_credentials().is_ok() {
            (
                SidecarBackend::OpenAI,
                SIDECAR_OPENAI_MODEL.to_string(),
                None,
            )
        } else if auth::claude::load_credentials().is_ok() {
            (
                SidecarBackend::Claude,
                SIDECAR_CLAUDE_MODEL.to_string(),
                None,
            )
        } else if let Some(provider) = crate::provider::active_provider_fork() {
            // Dispatch through whatever provider the user is running on. The
            // model string is informational here; the provider already has the
            // user's selected model and routes accordingly.
            (SidecarBackend::Provider, provider.model(), Some(provider))
        } else {
            // No credentials and no live provider: default to Claude so the
            // eventual error message is actionable.
            (
                SidecarBackend::Claude,
                SIDECAR_CLAUDE_MODEL.to_string(),
                None,
            )
        }
    }

    /// Whether a usable LLM backend is actually reachable for the sidecar right
    /// now. Unlike [`Sidecar::auto_select_backend`] this does NOT fall back to a
    /// Claude placeholder when nothing is logged in: it returns `true` only when
    /// real Codex/Claude credentials exist or a live agent provider is
    /// registered.
    ///
    /// Cached briefly so repeated memory activity checks do not re-read
    /// credentials or fork the active provider on every call. The short TTL keeps
    /// login/provider changes visible without requiring a restart.
    ///
    /// `memory_sidecar_fallback = "none"` only makes the sidecar unavailable
    /// when NO model or backend is marked anywhere: per the documented
    /// semantics the fallback applies to the unmarked case, so an explicit
    /// `memory_sidecar_backend`, a `memory_model` config value, or the persisted
    /// TUI marker (Alt+M) keeps the sidecar available. The decision reuses the
    /// exact resolution from [`Sidecar::with_session_memory_model`] so the
    /// availability gate can never disagree with the sidecar it gates.
    pub fn llm_backend_available() -> bool {
        if Self::cached_memory_sidecar_dormant_for() {
            return false;
        }
        Self::cached_llm_backend_credentials_available()
    }

    /// TTL-cached reachability of any real backend: Codex/Claude credentials
    /// or a live provider. Session-independent, so both availability gates
    /// share one answer.
    fn cached_llm_backend_credentials_available() -> bool {
        let now = Instant::now();
        if let Ok(cache) = LLM_BACKEND_AVAILABLE_CACHE.lock()
            && let Some(cache) = *cache
            && now.duration_since(cache.checked_at) < LLM_BACKEND_AVAILABLE_CACHE_TTL
        {
            return cache.available;
        }

        let available = auth::codex::load_credentials().is_ok()
            || auth::claude::load_credentials().is_ok()
            || crate::provider::active_provider_fork().is_some();

        if let Ok(mut cache) = LLM_BACKEND_AVAILABLE_CACHE.lock() {
            *cache = Some(LlmBackendAvailabilityCache {
                checked_at: now,
                available,
            });
        }

        available
    }

    /// Session-aware availability: same as [`Sidecar::llm_backend_available`]
    /// but a session-level memory choice (the `/agents memory` override or
    /// the session's Alt+M marker) can lift a would-be-dormant configuration.
    /// Callers that already hold the session must use this so the gate and
    /// the sidecar built from that same session agree. (Greptile 4307810523)
    pub fn llm_backend_available_for_session(session: Option<&crate::session::Session>) -> bool {
        if !crate::config::config().agents.memory_sidecar_enabled {
            return false;
        }
        if session
            .and_then(|session| {
                session
                    .memory_model
                    .as_deref()
                    .filter(|model| !model.trim().is_empty())
            })
            .is_some()
        {
            // A session with its own Alt+M marker never depends on the
            // session-independent facts the cache holds.
            return Self::cached_llm_backend_credentials_available();
        }
        if session.is_some() {
            // A session without its own marker may still carry a
            // `/agents memory` override, which the shared cached answer
            // cannot see: compute the session-dependent part directly.
            if Self::memory_sidecar_dormant_for(session) {
                return false;
            }
            return Self::cached_llm_backend_credentials_available();
        }
        if Self::cached_memory_sidecar_dormant_for() {
            return false;
        }
        Self::cached_llm_backend_credentials_available()
    }

    /// TTL-cached dormant decision for session-independent inputs only
    /// (`session` must be `None` here). The uncached check re-reads config plus
    /// the persisted memory-model marker (disk), which is exactly what the
    /// cache exists to avoid on every availability poll. A session that
    /// carries its own choice (the `/agents memory` override or the Alt+M
    /// marker) never uses this cache: its answer is session-dependent, and
    /// caching it would leak one session's answer into another.
    fn cached_memory_sidecar_dormant_for() -> bool {
        let now = Instant::now();
        if let Ok(cache) = MEMORY_SIDECAR_DORMANT_CACHE.lock()
            && let Some(cache) = *cache
            && now.duration_since(cache.checked_at) < MEMORY_SIDECAR_DORMANT_CACHE_TTL
        {
            return cache.dormant;
        }
        let dormant = Self::memory_sidecar_dormant_for(None);
        if let Ok(mut cache) = MEMORY_SIDECAR_DORMANT_CACHE.lock() {
            *cache = Some(MemorySidecarDormantCache {
                checked_at: now,
                dormant,
            });
        }
        dormant
    }

    /// Whether the current configuration resolves to a dormant sidecar:
    /// `memory_sidecar_fallback = "none"` with no model marked at any level
    /// (config `memory_model`, explicit `memory_sidecar_backend`, or the
    /// persisted TUI marker). Uses the same resolution as sidecar
    /// construction so gate and sidecar can never disagree.
    fn memory_sidecar_dormant_for(session: Option<&crate::session::Session>) -> bool {
        let fallback_is_none = crate::config::config()
            .agents
            .memory_sidecar_fallback
            .trim()
            .eq_ignore_ascii_case("none");
        if !fallback_is_none {
            return false;
        }
        let session_marked = session.and_then(|session| {
            let marker = session
                .memory_model
                .as_deref()
                .filter(|model| !model.trim().is_empty());
            let override_marked = marker.is_none().then(|| {
                session
                    .effective_agent_model(
                        "memory",
                        crate::config::Config::load().agents.memory_model,
                    )
                    .filter(|model| !model.trim().is_empty())
            });
            marker.map(str::to_string).or(override_marked.flatten())
        });
        let cfg = &crate::config::config().agents;
        let selection = Self::resolve_memory_sidecar_selection(
            cfg.memory_model.clone(),
            cfg.memory_sidecar_backend.clone(),
            session_marked.or_else(crate::memory::load_persisted_memory_model),
        );
        matches!(selection, MemorySidecarSelection::Dormant)
    }
}
