use super::Config;

struct EnvGuard {
    key: &'static str,
    previous: Option<std::ffi::OsString>,
}

impl EnvGuard {
    fn set(key: &'static str, value: impl AsRef<std::ffi::OsStr>) -> Self {
        let previous = jcode_env::var_os(key);
        crate::env::set_var(key, value);
        Self { key, previous }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        match self.previous.take() {
            Some(value) => crate::env::set_var(self.key, value),
            None => crate::env::remove_var(self.key),
        }
        Config::invalidate_cache();
    }
}

#[test]
fn update_channel_save_is_persistent_and_preserves_unrelated_preferences() {
    let _lock = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _home = EnvGuard::set("JCODE_HOME", home.path());
    let _channel = EnvGuard::set("JCODE_UPDATE_CHANNEL", "main");
    let path = home.path().join("config.toml");
    std::fs::write(
        &path,
        "[features]\nmemory = false\n[display]\ncentered = true\n",
    )
    .unwrap();
    Config::set_update_channel(super::UpdateChannel::Preview).unwrap();
    let saved: Config = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(saved.features.update_channel, super::UpdateChannel::Preview);
    assert!(!saved.features.memory);
    assert!(saved.display.centered);
    Config::set_update_channel(super::UpdateChannel::Stable).unwrap();
    let saved: Config = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(saved.features.update_channel, super::UpdateChannel::Stable);
    std::fs::write(&path, "[broken").unwrap();
    assert!(Config::set_update_channel(super::UpdateChannel::Preview).is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "[broken");
}

#[test]
#[cfg(unix)]
fn save_creates_temp_file_beside_resolved_target_not_beside_symlink() {
    let _lock = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _home = EnvGuard::set("JCODE_HOME", home.path());
    let real_dir = tempfile::tempdir().unwrap();
    let real_path = real_dir.path().join("config.toml");
    std::fs::write(&real_path, "[features]\nmemory = false\n").unwrap();
    let link_path = home.path().join("config.toml");
    std::os::unix::fs::symlink(&real_path, &link_path).unwrap();
    Config::set_update_channel(super::UpdateChannel::Preview).unwrap();
    // A temp file created beside the symlink (in JCODE_HOME) instead of
    // beside the resolved target would leak into the home dir; the save
    // must only leave the real file (plus the lock sidecar) behind.
    let leftovers: Vec<_> = std::fs::read_dir(home.path())
        .unwrap()
        .filter_map(|entry| entry.ok().map(|entry| entry.file_name()))
        .filter(|name| name != "config.toml" && name != ".config.toml.lock")
        .collect();
    assert!(
        leftovers.is_empty(),
        "stray files in JCODE_HOME: {leftovers:?}"
    );
    let saved: Config = toml::from_str(&std::fs::read_to_string(&real_path).unwrap()).unwrap();
    assert_eq!(saved.features.update_channel, super::UpdateChannel::Preview);
}

#[test]
#[cfg(unix)]
fn save_follows_config_symlink_instead_of_replacing_it() {
    let _lock = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _home = EnvGuard::set("JCODE_HOME", home.path());
    let real_dir = tempfile::tempdir().unwrap();
    let real_path = real_dir.path().join("config.toml");
    std::fs::write(&real_path, "[features]\nmemory = false\n").unwrap();
    let link_path = home.path().join("config.toml");
    std::os::unix::fs::symlink(&real_path, &link_path).unwrap();
    Config::set_update_channel(super::UpdateChannel::Preview).unwrap();
    // The symlink must survive the save and now expose the new content.
    assert!(
        link_path
            .symlink_metadata()
            .expect("config symlink stat")
            .file_type()
            .is_symlink()
    );
    let saved: Config = toml::from_str(&std::fs::read_to_string(&real_path).unwrap()).unwrap();
    assert_eq!(saved.features.update_channel, super::UpdateChannel::Preview);
    assert!(!saved.features.memory);
}

#[test]
fn effort_update_preserves_profile_with_capitalized_bearer_auth() {
    let _lock = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _home = EnvGuard::set("JCODE_HOME", home.path());
    let path = home.path().join("config.toml");
    std::fs::write(
        &path,
        r#"
[provider]
openai_reasoning_effort = "low"

[providers.mistral]
type = "openai-compatible"
base_url = "https://api.mistral.ai/v1"
auth = "Bearer"
api_key_env = "MISTRAL_API_KEY"
disable_reasoning_heuristics = true

[[providers.mistral.models]]
id = "mistral-medium-latest"
reasoning = true
reasoning_effort = "max"
"#,
    )
    .unwrap();

    Config::set_openai_reasoning_effort(Some("high")).unwrap();

    let saved = std::fs::read_to_string(path).unwrap();
    assert!(saved.contains("[providers.mistral]"));
    assert!(saved.contains("mistral-medium-latest"));
    let parsed = Config::load_strict().unwrap();
    assert_eq!(
        parsed.provider.openai_reasoning_effort.as_deref(),
        Some("high")
    );
    assert_eq!(parsed.providers["mistral"].models.len(), 1);
}

#[test]
fn effort_update_refuses_to_overwrite_malformed_config() {
    let _lock = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _home = EnvGuard::set("JCODE_HOME", home.path());
    let path = home.path().join("config.toml");
    let original = "[providers.broken]\nauth = \"invalid-auth-mode\"\n";
    std::fs::write(&path, original).unwrap();

    let error = Config::set_openai_reasoning_effort(Some("high"))
        .expect_err("a malformed config must block mutation");

    assert!(error.to_string().contains("Failed to parse config file"));
    assert_eq!(std::fs::read_to_string(path).unwrap(), original);
}
#[test]
fn provider_extra_body_effort_parses_from_user_toml() {
    let _lock = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _home = EnvGuard::set("JCODE_HOME", home.path());
    let path = home.path().join("config.toml");
    std::fs::write(
        &path,
        r#"
[providers.llmg-coding]
type = "openai-compatible"
base_url = "https://llmg.example.com/v1"
auth = "Bearer"
api_key_env = "LLMG_API_KEY"
supports_reasoning_effort = false

[providers.llmg-coding.extra_body]
reasoning_effort = "high"

[[providers.llmg-coding.models]]
id = "together_ai/revolut-ltd/glm-5-2-nvfp4"
"#,
    )
    .unwrap();

    let parsed = Config::load_strict().unwrap();
    let profile = &parsed.providers["llmg-coding"];
    assert_eq!(profile.supports_reasoning_effort, Some(false));
    let extra = profile.extra_body.as_ref().expect("extra_body parsed");
    assert_eq!(extra["reasoning_effort"], "high");
}

#[test]
fn provider_extra_body_nim_style_parses_from_user_toml() {
    let _lock = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _home = EnvGuard::set("JCODE_HOME", home.path());
    let path = home.path().join("config.toml");
    std::fs::write(
        &path,
        r#"
[providers.nim-gw]
type = "openai-compatible"
base_url = "https://integrate.api.nvidia.com/v1"
auth = "Bearer"
api_key_env = "NIM_API_KEY"

[providers.nim-gw.extra_body]
[providers.nim-gw.extra_body.chat_template_kwargs]
thinking = true
reasoning_effort = "high"
"#,
    )
    .unwrap();

    let parsed = Config::load_strict().unwrap();
    let extra = parsed.providers["nim-gw"]
        .extra_body
        .as_ref()
        .expect("extra_body parsed");
    let kwargs = &extra["chat_template_kwargs"];
    assert_eq!(kwargs["thinking"], true);
    assert_eq!(kwargs["reasoning_effort"], "high");
}

#[test]
fn concurrent_saves_never_leave_a_corrupt_config() {
    let _lock = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _home = EnvGuard::set("JCODE_HOME", home.path());
    let path = home.path().join("config.toml");
    std::fs::write(&path, "[provider]\ndefault_model = \"m0\"\n").unwrap();

    // Many threads doing load-patch-save on the same config.toml. Without
    // serialization and atomic replace, interleaved writes used to leave
    // truncated TOML that later loads failed to parse.
    let writers: Vec<_> = (1..=12)
        .map(|seed| {
            std::thread::spawn(move || {
                for i in 0..20 {
                    let model = format!("model-{seed}-{i}");
                    Config::set_default_model_only(Some(&model)).unwrap();
                }
            })
        })
        .collect();
    for writer in writers {
        writer.join().unwrap();
    }

    let content = std::fs::read_to_string(&path).unwrap();
    toml::from_str::<Config>(&content)
        .unwrap_or_else(|error| panic!("config corrupted: {error}\n{content}"));
}
