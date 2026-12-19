fn with_clean_auto_retry_env<T>(f: impl FnOnce() -> T) -> T {
    let keys = [
        "JCODE_AUTO_RETRY_BASE_DELAY_SECS",
        "JCODE_AUTO_RETRY_ENABLED",
        "JCODE_AUTO_RETRY_MAX_ATTEMPTS",
    ];
    let _env = EnvRestoreGuard::capture(keys);
    for key in keys {
        crate::env::remove_var(key);
    }
    f()
}

#[test]
fn retry_config_env_overrides_values_and_clamps_delay() {
    with_temp_jcode_home(|| {
        with_clean_auto_retry_env(|| {
            write_test_config(
                "[provider]\nauto_retry_base_delay_secs = 8\nauto_retry_enabled = true\nauto_retry_max_attempts = 4\n",
            );
            crate::env::set_var("JCODE_AUTO_RETRY_BASE_DELAY_SECS", "0");
            crate::env::set_var("JCODE_AUTO_RETRY_ENABLED", "off");
            crate::env::set_var("JCODE_AUTO_RETRY_MAX_ATTEMPTS", "1");

            let config = crate::config::Config::load();
            assert_eq!(config.provider.auto_retry_base_delay_secs, 1);
            assert!(!config.provider.auto_retry_enabled);
            assert_eq!(config.provider.auto_retry_max_attempts, 1);
        });
    });
}

#[test]
fn retry_profile_overrides_global_and_remote_label_wins_stale_session_key() {
    with_temp_jcode_home(|| {
        with_clean_auto_retry_env(|| {
            write_test_config(
                "[provider]\nauto_retry_base_delay_secs = 7\nauto_retry_enabled = true\nauto_retry_max_attempts = 4\n\
                 [providers.shared-gateway]\nauto_retry_base_delay_secs = 42\nauto_retry_enabled = false\nauto_retry_max_attempts = 1\n",
            );
            crate::config::invalidate_config_cache();

            let mut app = create_test_app();
            app.is_remote = true;
            app.session.provider_key = Some("copilot".into());
            app.remote_provider_name = Some("shared-gateway".into());

            assert_eq!(
                app.auto_retry_provider_profile_key().as_deref(),
                Some("shared-gateway")
            );
            assert_eq!(app.effective_auto_retry_base_delay_secs(), 42);
            assert!(!app.effective_auto_retry_enabled());
            assert_eq!(app.effective_auto_retry_max_attempts(), 1);
        });
    });
}

#[test]
fn forced_network_wait_uses_configured_delay_but_probe_wait_keeps_short_cadence() {
    with_temp_jcode_home(|| {
        with_clean_auto_retry_env(|| {
            write_test_config("[provider]\nauto_retry_base_delay_secs = 60\n");
            crate::config::invalidate_config_cache();

            let mut forced = create_test_app();
            forced.rate_limit_pending_message = Some(PendingRemoteMessage {
                jarvis_voice: false,
                content: "continue".into(),
                images: vec![],
                is_system: true,
                system_reminder: None,
                auto_retry: false,
                retry_attempts: 0,
                retry_at: None,
            });
            assert!(forced.schedule_pending_remote_network_wait_with_force("dns", true));
            let retry_at = forced.rate_limit_pending_message.as_ref().unwrap().retry_at.unwrap();
            assert!(retry_at.duration_since(Instant::now()) >= Duration::from_secs(55));

            let mut probe = create_test_app();
            probe.rate_limit_pending_message = Some(PendingRemoteMessage {
                jarvis_voice: false,
                content: "continue".into(),
                images: vec![],
                is_system: true,
                system_reminder: None,
                auto_retry: true,
                retry_attempts: 2,
                retry_at: None,
            });
            assert!(probe.schedule_pending_remote_network_wait("probe still failing"));
            let retry_at = probe.rate_limit_pending_message.as_ref().unwrap().retry_at.unwrap();
            assert!(retry_at.duration_since(Instant::now()) <= Duration::from_secs(20));
        });
    });
}
