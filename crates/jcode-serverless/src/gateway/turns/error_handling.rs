// Turn error classification and safe client-facing summaries.

use super::HOSTED_NO_REPLAY;

/// Local route preconditions are distinct from upstream provider errors. These
/// messages also cross the agent's string-only error boundary and older relays
/// expect the exact missing-account message on a preflight conflict.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VaultRouteError {
    Missing,
    RenewalUnavailable,
    Exhausted,
    CoolingDown,
    PoolUnavailable,
    RevisionChanged,
}

impl VaultRouteError {
    pub(super) fn message(self) -> &'static str {
        match self {
            Self::Missing => "selected serverless account is not in the uploaded vault",
            Self::RenewalUnavailable => {
                "Jcode could not refresh the selected serverless login. Check /login or choose another account with /model."
            }
            Self::Exhausted => "selected serverless account has exhausted its usage quota",
            Self::CoolingDown => "selected serverless account is cooling down",
            Self::PoolUnavailable => "no BYOK pool account currently available",
            Self::RevisionChanged => "AuthProxy routing revision changed during account selection",
        }
    }

    fn from_error(error: &anyhow::Error) -> Option<Self> {
        // Never promote an embedded reason in a provider, consent or stop envelope.
        let detail = error.to_string();
        [
            Self::Missing,
            Self::RenewalUnavailable,
            Self::Exhausted,
            Self::CoolingDown,
            Self::PoolUnavailable,
            Self::RevisionChanged,
        ]
        .into_iter()
        .find(|kind| detail == kind.message())
    }
}

impl std::fmt::Display for VaultRouteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for VaultRouteError {}

/// v1.10.0 reports a missing active slot as exhaustion. Match only that
/// worker's complete single-note preflight, not mixed quota/auth errors,
/// wrapped provider prose, or a turn that has already produced a receipt.
pub(super) fn missing_worker_login(error: &anyhow::Error) -> bool {
    let detail = format!("{error:#}");
    if detail == jcode_provider_core::failover::MISSING_PROVIDER {
        return true;
    }
    let Some(label) = detail
        .strip_prefix("No tokens/providers left: no usable provider right now. Anthropic/OpenAI usage may be exhausted and GitHub Copilot is not authenticated or currently unavailable. Details: ")
        .and_then(|note| note.strip_suffix(": not configured Use `/usage` to check limits and `/login <provider>` to re-authenticate."))
    else {
        return false;
    };
    matches!(
        label,
        "Anthropic"
            | "OpenAI"
            | "GitHub Copilot"
            | "Antigravity"
            | "Gemini"
            | "Cursor"
            | "AWS Bedrock"
            | "OpenRouter"
    )
}

pub(super) fn execution_failure(
    error: anyhow::Error,
    committed: bool,
) -> (&'static str, anyhow::Error) {
    // A dispatched tool may already have changed the workspace. Losing its
    // receipt (now or in an earlier background task) is a session conflict,
    // not a transient upstream failure. Never infer this from provider prose.
    if error.is::<jcode_tool_types::UnknownToolOutcome>() {
        return (
            "409 Conflict",
            error.context(HOSTED_NO_REPLAY.trim_end_matches(':')),
        );
    }
    if committed {
        // A 429 here could trigger a whole-turn retry on an older client. Keep
        // the stop marker AND distinguish a local conflict from a broken gateway.
        // A provider can also report a definitive plan reset between two
        // rounds, before the vault has recorded the depleted account. A
        // generic 429, transport error or uncertain outcome is not proof.
        let status = if VaultRouteError::from_error(&error).is_some()
            || jcode_provider_core::is_definitive_usage_exhaustion(&format!("{error:#}"))
        {
            "409 Conflict"
        } else {
            "502 Bad Gateway"
        };
        return (
            status,
            error.context(HOSTED_NO_REPLAY.trim_end_matches(':')),
        );
    }
    if error.is::<super::super::usage::Exhausted>()
        && jcode_provider_core::recovery::turn_stop(&format!("{error:#}")).is_none()
    {
        return ("402 Payment Required", error);
    }
    (upstream_failure_status(&error), error)
}

/// HTTP status for a failed turn execution. Upstream rate-limit and quota
/// failures surface as 429 so clients classify them as rate limits and fail
/// over, instead of a generic 502 that only restores the prompt.
pub(super) fn upstream_failure_status(error: &anyhow::Error) -> &'static str {
    let detail = format!("{error:#}").to_ascii_lowercase();
    if jcode_provider_core::recovery::turn_stop(&detail).is_some() {
        return "502 Bad Gateway";
    }
    if error.to_string() == jcode_provider_core::models::ChatGptModelUnavailable.to_string() {
        return "400 Bad Request";
    }
    if jcode_provider_core::parse_failover_prompt_message(&error.to_string()).is_some() {
        return "409 Conflict";
    }
    if let Some(route) = VaultRouteError::from_error(error) {
        return match route {
            VaultRouteError::Exhausted => "429 Too Many Requests",
            _ => "409 Conflict",
        };
    }
    if login_conflict(&detail).is_some()
        || detail.ends_with("selected serverless account is not in the uploaded vault")
        || detail.ends_with("selected serverless account is cooling down")
    {
        return "409 Conflict";
    }
    let has_code = |code: &str| {
        detail.match_indices(code).any(|(start, _)| {
            let bytes = detail.as_bytes();
            let end = start + code.len();
            (start == 0 || !bytes[start - 1].is_ascii_digit())
                && (end == bytes.len() || !bytes[end].is_ascii_digit())
        })
    };
    let rate_or_quota = [
        "too many requests",
        "rate limit",
        "rate_limit",
        "usage limit",
        "usage_limit",
        "quota",
        "credit balance",
    ]
    .iter()
    .any(|needle| detail.contains(needle))
        || has_code("429")
        || has_code("402");
    if rate_or_quota {
        "429 Too Many Requests"
    } else {
        "502 Bad Gateway"
    }
}

/// Older workers forward raw OAuth errors. A terminal rejection is a login
/// conflict, not a retryable gateway outage or an expired Jcode account.
fn login_conflict(lower: &str) -> Option<&'static str> {
    let committed = lower.starts_with(HOSTED_NO_REPLAY);
    let lower = lower
        .strip_prefix(HOSTED_NO_REPLAY)
        .unwrap_or(lower)
        .trim_start();
    // Older workers return the complete upstream envelope. Match the code,
    // not a prose quotation, and never change provider on the user's behalf.
    if let Some(raw) = lower.strip_prefix("copilot api error (http 400 bad request): ")
        && let Ok(envelope) = serde_json::from_str::<serde_json::Value>(raw)
        && envelope["error"]["code"] == "model_deprecated"
    {
        return Some(
            "GitHub Copilot retired this model. Run /refresh-model-list and choose an available Copilot model with /model. Update Jcode if it keeps selecting the retired default.",
        );
    }
    if lower
        .starts_with("this client is no longer supported for gemini code assist for individuals")
    {
        return Some(
            "Gemini Code Assist no longer accepts this individual login. Use /login to connect Antigravity or /model to choose another provider.",
        );
    }
    if !committed && lower == "selected serverless account is cooling down" {
        return Some(
            "The selected serverless account is cooling down. Check /account for limits and reset times, or choose another login with /model.",
        );
    }
    if lower.starts_with("auth proxy routing unavailable (403") {
        return Some(
            "Jcode could not access this session's logins. Reconnect to refresh the session, or use /login to sign in to Jcode again.",
        );
    }
    if lower.contains("openai refresh token was previously rejected")
        || (lower.contains("openai token refresh failed")
            && (jcode_provider_core::transport::has_rejected_oauth_grant(lower)
                || lower.contains("your session has ended")))
    {
        return Some(
            "OpenAI refresh token was previously rejected. Sign in again with /login openai, or choose another login with /model.",
        );
    }
    None
}

/// Build a client-facing error body that carries the upstream cause, with
/// credential-looking tokens redacted and length bounded.
pub(super) fn client_error_body(detail: &str) -> String {
    // A nested stop can be past the length limit or inside a consent offer.
    // Promote it before redaction so older clients also see the wire marker.
    if let Some(stop) = jcode_provider_core::recovery::turn_stop(detail) {
        let marker = stop.marker();
        let summary = if detail.contains("[jcode-provider-failover]") {
            // A suppressed consent envelope is not safe to display as prose.
            marker.to_owned()
        } else if detail.starts_with(marker) {
            sanitized_error_detail(detail)
        } else {
            sanitized_error_detail(&format!("{marker} {detail}"))
        };
        return format!("turn execution or persistence failed: {summary}");
    }
    // This is a typed control message, not upstream error prose. Preserve its
    // JSON first line for the local consent UI rather than whitespace-folding
    // or truncating it. The reason still contains untrusted upstream error
    // prose, so redact and bound that field before serializing the envelope.
    if let Some(mut prompt) = jcode_provider_core::parse_failover_prompt_message(detail) {
        prompt.reason = sanitized_error_detail(&prompt.reason);
        return prompt.to_error_message();
    }

    // Keep the exact missing-account marker for the relay's one-time vault
    // repair. These other failures require user action, not another retry.
    let detail = if detail == VaultRouteError::PoolUnavailable.message() {
        "None of the accounts enabled for automatic switching are available. Check /account for usage and reset times, or select an account with /model."
    } else if detail.starts_with("Anthropic API error (403")
        && detail.contains("OAuth authentication is currently not allowed")
    {
        "This organization blocks Claude OAuth sign-in. Ask your administrator to allow it, or choose another login with /model."
    } else if detail.starts_with("auth proxy did not replace rejected credential")
        || detail.starts_with("auth proxy OAuth renewal unavailable")
    {
        if detail.contains("API keys are not supported") {
            "A platform API key cannot sign in to ChatGPT. Update Jcode and use /login to select ChatGPT or explicitly choose the separately billed OpenAI API key option."
        } else {
            "The provider rejected this login and Jcode could not refresh it. Sign in again with /login, or choose another account with /model."
        }
    } else {
        detail
    };
    format!(
        "turn execution or persistence failed: {}",
        sanitized_error_detail(detail)
    )
}

fn sanitized_error_detail(detail: &str) -> String {
    if let Some(reason) = login_conflict(&detail.to_ascii_lowercase()) {
        return match jcode_provider_core::recovery::turn_stop(detail) {
            Some(stop) => format!("{} {reason}", stop.marker()),
            None => reason.to_owned(),
        };
    }
    const MAX: usize = 600;
    let detail = jcode_provider_metadata::redact_key_tokens(detail);
    let redacted: Vec<String> = detail
        .split_whitespace()
        .map(|word| {
            let lower = word.to_ascii_lowercase();
            let looks_secret = lower.starts_with("sk-")
                || lower.starts_with("bearer")
                || lower.contains("api_key=")
                || lower.contains("token=")
                || (word.len() >= 32
                    && word
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)));
            if looks_secret {
                "[redacted]".to_string()
            } else {
                word.to_string()
            }
        })
        .collect();
    let mut detail = redacted.join(" ");
    if detail.len() > MAX {
        let mut cut = MAX;
        while !detail.is_char_boundary(cut) {
            cut -= 1;
        }
        detail.truncate(cut);
        detail.push_str("...");
    }
    detail
}
