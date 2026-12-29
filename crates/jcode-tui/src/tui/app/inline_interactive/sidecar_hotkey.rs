use super::super::inline_interactive::{PickerAction, picker_is_runtime_model_picker};
use super::ModelPickerTarget;
use super::{App, DisplayMessage};
use crate::tui::app::inline_interactive::key_char_eq_ignore_ascii_case;
use anyhow::Result;
use crossterm::event::{KeyCode, KeyModifiers};

impl App {
    pub(crate) fn set_selected_model_as_sidecar(&mut self) {
        let Some(model_spec) = (|| {
            let picker = self.inline_interactive_state.as_ref()?;
            if !picker_is_runtime_model_picker(picker) || picker.filtered.is_empty() {
                return None;
            }
            let idx = picker.filtered[picker.selected];
            let entry = picker.entries.get(idx)?;
            if !matches!(entry.action, PickerAction::Model) {
                return None;
            }
            let route = entry.options.get(entry.selected_option)?;
            // The routed spec keeps the OpenAI-compatible profile prefix so
            // memory extraction runs through the selected gateway, not the
            // coordinator's provider or a native account.
            Some(super::super::inline_interactive::picker_route_model_spec(
                entry, route,
            ))
        })() else {
            return;
        };

        if crate::tui::is_ssh_remote() {
            // The sidecar model is a laptop-side memory-extraction setting;
            // writing it from the SSH picker would silently change the wrong
            // host's config while the remote session keeps its own setup.
            self.set_status_notice("Sidecar selection is laptop-only; not available in SSH mode");
            return;
        }
        match crate::config::Config::set_memory_model(&model_spec) {
            Ok(()) => {
                self.set_status_notice(format!("Sidecar → {}", model_spec));
                self.push_display_message(DisplayMessage::system(format!(
                    "Set memory sidecar model to {}. Memory extractions will use this model.",
                    model_spec
                )));
            }
            Err(e) => self.set_status_notice(format!("Failed to set sidecar: {}", e)),
        }
    }

    /// When a runtime model-picker preview is visible, route its favorite/default
    /// hotkeys to the focused picker handler. Returns true if the key was consumed.
    pub(in crate::tui::app) fn model_picker_preview_hotkey(
        &mut self,
        code: KeyCode,
        modifiers: KeyModifiers,
    ) -> Result<bool> {
        let active = self
            .inline_interactive_state
            .as_ref()
            .map(|picker| picker.preview && picker_is_runtime_model_picker(picker))
            .unwrap_or(false);
        if !active {
            return Ok(false);
        }
        // Use Ctrl+O (set default), Ctrl+N (toggle favorite), and Ctrl+T (cycle
        // the assignment target) so the picker preview no longer steals Ctrl+B /
        // Ctrl+F / Alt+F, which are the tmux prefix and readline word-navigation
        // keys users rely on while editing the `/model` command line. Cycling
        // favorites stays on Shift+Tab. Outside the picker Ctrl+T toggles queue
        // mode; the preview shadows it only while it is visible. Memory-model
        // marking uses Alt+M: in legacy terminal encoding (without the kitty
        // keyboard protocol) Ctrl+M sends the same byte as Enter (\r), so it can
        // never be distinguished from a plain confirm press. Alt+S saves the
        // highlighted route as the memory sidecar; Ctrl+S stays free for the
        // swarm model sub-picker.
        let is_default =
            modifiers.contains(KeyModifiers::CONTROL) && key_char_eq_ignore_ascii_case(code, 'o');
        let is_favorite =
            modifiers.contains(KeyModifiers::CONTROL) && key_char_eq_ignore_ascii_case(code, 'n');
        // macOS terminals with the default Option behavior insert Option+M as
        // `µ` (no ALT modifier); map it back so the advertised Alt+M works the
        // same way the global side-panel toggle does.
        let is_memory = (modifiers.contains(KeyModifiers::ALT)
            && key_char_eq_ignore_ascii_case(code, 'm'))
            || crate::tui::keybind::shortcut_char_for_macos_option_key(code, modifiers)
                == Some('m');
        let is_cycle_target =
            modifiers.contains(KeyModifiers::CONTROL) && key_char_eq_ignore_ascii_case(code, 't');
        let is_sidecar =
            modifiers.contains(KeyModifiers::ALT) && key_char_eq_ignore_ascii_case(code, 's');
        // Ctrl+G cycles the save scope, but only for scope-sensitive targets
        // (swarm/memory). Outside those, Ctrl+G keeps its global meaning.
        let is_cycle_scope = modifiers.contains(KeyModifiers::CONTROL)
            && key_char_eq_ignore_ascii_case(code, 'g')
            && matches!(
                self.model_picker_target,
                ModelPickerTarget::Swarm | ModelPickerTarget::Memory
            );
        if is_default || is_favorite || is_memory || is_cycle_target || is_sidecar || is_cycle_scope
        {
            self.handle_inline_interactive_key(code, modifiers)?;
            return Ok(true);
        }
        Ok(false)
    }
}
