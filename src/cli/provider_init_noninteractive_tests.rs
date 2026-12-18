use super::*;

#[tokio::test]
#[expect(
    clippy::await_holding_lock,
    reason = "test env locks intentionally stay held across provider init to isolate process-global auth env"
)]
async fn auto_provider_noninteractive_skips_untrusted_external_auth_instead_of_blocking() {
    let _guard = lock_env();
    let _env_guard = crate::storage::lock_test_env();
    let dir = TempDir::new().expect("temp dir");
    let saved: Vec<(String, Option<String>)> = [
        "JCODE_HOME",
        "JCODE_NON_INTERACTIVE",
        "JCODE_DEFERRED_AUTH_BOOTSTRAP",
        "ANTHROPIC_API_KEY",
        "OPENAI_API_KEY",
        "OPENROUTER_API_KEY",
        "GITHUB_TOKEN",
        "GEMINI_API_KEY",
        "CURSOR_API_KEY",
        "CEREBRAS_API_KEY",
        "NVIDIA_API_KEY",
        "TOGETHER_AI_CODING_API_KEY",
        "FIREWORKS_CODING_API_KEY",
        "FIREWORKS_NON_CODING_API_KEY",
        "JCODE_RUNTIME_PROVIDER",
        "JCODE_ANTIGRAVITY_CLI",
        "JCODE_ACTIVE_PROVIDER",
        "JCODE_INITIAL_PROVIDER_EXPLICIT",
        "JCODE_OPENROUTER_ENV_FILE",
        "JCODE_OPENROUTER_API_BASE",
        "JCODE_OPENROUTER_API_KEY_NAME",
        "JCODE_OPENROUTER_ALLOW_NO_AUTH",
        "JCODE_OPENROUTER_DEFAULT_MODEL",
        "JCODE_OPENROUTER_STATIC_MODELS",
        "JCODE_OPENROUTER_MODEL",
        "JCODE_OPENROUTER_MODEL_CATALOG",
        "JCODE_OPENROUTER_CACHE_NAMESPACE",
        "JCODE_OPENROUTER_PROVIDER_FEATURES",
        "JCODE_OPENROUTER_TRANSPORT_STATE",
        "JCODE_PROVIDER_PROFILE",
        "JCODE_PROVIDER_PROFILE_NAME",
        "JCODE_PROVIDER_PROFILE_ACTIVE",
        "JCODE_NAMED_PROVIDER_PROFILE",
    ]
    .iter()
    .map(|k| (k.to_string(), jcode_env::var(k).ok()))
    .collect();
    let compat_key_envs: Vec<String> = provider_catalog::openai_compatible_profiles()
        .iter()
        .map(|profile| profile.api_key_env.to_string())
        .collect();
    let saved_compat_keys: Vec<(String, Option<String>)> = compat_key_envs
        .iter()
        .map(|key| (key.clone(), jcode_env::var(key).ok()))
        .collect();

    crate::env::set_var("JCODE_HOME", dir.path());
    crate::env::set_var("JCODE_NON_INTERACTIVE", "1");
    let missing_agy = dir.path().join("agy-not-installed");
    crate::env::set_var("JCODE_ANTIGRAVITY_CLI", &missing_agy);
    for key in [
        "JCODE_DEFERRED_AUTH_BOOTSTRAP",
        "ANTHROPIC_API_KEY",
        "OPENAI_API_KEY",
        "OPENROUTER_API_KEY",
        "GITHUB_TOKEN",
        "GEMINI_API_KEY",
        "CURSOR_API_KEY",
        "CEREBRAS_API_KEY",
        "NVIDIA_API_KEY",
        "TOGETHER_AI_CODING_API_KEY",
        "FIREWORKS_CODING_API_KEY",
        "FIREWORKS_NON_CODING_API_KEY",
        "JCODE_RUNTIME_PROVIDER",
        "JCODE_ACTIVE_PROVIDER",
        "JCODE_INITIAL_PROVIDER_EXPLICIT",
        "JCODE_OPENROUTER_ENV_FILE",
        "JCODE_OPENROUTER_API_BASE",
        "JCODE_OPENROUTER_API_KEY_NAME",
        "JCODE_OPENROUTER_ALLOW_NO_AUTH",
        "JCODE_OPENROUTER_DEFAULT_MODEL",
        "JCODE_OPENROUTER_STATIC_MODELS",
        "JCODE_OPENROUTER_MODEL",
        "JCODE_OPENROUTER_MODEL_CATALOG",
        "JCODE_OPENROUTER_CACHE_NAMESPACE",
        "JCODE_OPENROUTER_PROVIDER_FEATURES",
        "JCODE_OPENROUTER_TRANSPORT_STATE",
        "JCODE_PROVIDER_PROFILE",
        "JCODE_PROVIDER_PROFILE_NAME",
        "JCODE_PROVIDER_PROFILE_ACTIVE",
        "JCODE_NAMED_PROVIDER_PROFILE",
    ] {
        crate::env::remove_var(key);
    }
    for key in &compat_key_envs {
        crate::env::remove_var(key);
    }

    crate::config::invalidate_config_cache();
    crate::auth::AuthStatus::invalidate_cache();

    let opencode_path = crate::auth::claude::ExternalClaudeAuthSource::OpenCode
        .path()
        .expect("opencode path");
    std::fs::create_dir_all(opencode_path.parent().expect("opencode parent"))
        .expect("create opencode dir");
    std::fs::write(
        &opencode_path,
        serde_json::json!({
            "anthropic": {
                "access": "oc_acc",
                "refresh": "oc_ref",
                "expires": chrono::Utc::now().timestamp_millis() + 60_000
            }
        })
        .to_string(),
    )
    .expect("write opencode auth");

    let result = init_provider_for_validation(&ProviderChoice::Auto, None).await;
    let err = match result {
        Ok(provider) => panic!(
            "auto init should still fail without trusted/direct credentials, got provider {}",
            provider.name()
        ),
        Err(err) => err,
    };
    let message = err.to_string();
    assert!(
        message.contains("No credentials configured") && message.contains("jcode login"),
        "unexpected error: {message}"
    );
    assert!(
        !message.contains("will not read them without confirmation"),
        "auto mode should skip untrusted external auth, not fail with the consent prompt error: {message}"
    );

    // Production `serve` must bind before Desktop can sign in, without a
    // launcher-specific deferred-auth environment variable.
    let daemon_provider = init_provider_for_serve(&ProviderChoice::Auto, None)
        .await
        .expect("credential-free daemon should support onboarding");
    let request_error = match daemon_provider.complete(&[], &[], "test", None).await {
        Ok(_) => panic!("model work must not succeed without credentials"),
        Err(err) => err.to_string(),
    };
    assert!(
        request_error.contains("No model provider configured"),
        "{request_error}"
    );
    assert!(
        request_error.contains("/login") && request_error.contains("/model"),
        "{request_error}"
    );

    // Serve opts in locally, rather than leaking a process-wide exemption.
    assert!(jcode_env::var_os("JCODE_DEFERRED_AUTH_BOOTSTRAP").is_none());
    assert!(init_provider(&ProviderChoice::Auto, None).await.is_err());

    // A serverless `run` worker doesn't open an interactive login prompt.
    // Without the daemon's deferred-auth flag it must still explain how to start.
    crate::env::remove_var("JCODE_NON_INTERACTIVE");
    let Err(error) =
        init_provider_with_model_policy(&ProviderChoice::Auto, None, false, false, false, true)
            .await
    else {
        panic!("headless worker must not import an untrusted login");
    };
    let message = error.to_string();
    assert!(
        message.contains("jcode login") && message.contains("/login"),
        "{message}"
    );
    assert!(!message.contains("validation"));

    for (key, value) in saved {
        if let Some(value) = value {
            crate::env::set_var(&key, value);
        } else {
            crate::env::remove_var(&key);
        }
    }
    for (key, value) in saved_compat_keys {
        if let Some(value) = value {
            crate::env::set_var(&key, value);
        } else {
            crate::env::remove_var(&key);
        }
    }
    crate::config::invalidate_config_cache();
    crate::auth::AuthStatus::invalidate_cache();
}
