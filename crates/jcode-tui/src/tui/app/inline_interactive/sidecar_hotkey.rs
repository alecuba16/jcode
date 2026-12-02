use super::super::inline_interactive::{PickerAction, picker_is_runtime_model_picker};
use super::helpers::model_entry_base_name;
use super::{App, DisplayMessage};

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
            let bare_name = model_entry_base_name(entry);
            let route = entry.options.get(entry.selected_option)?;
            let selection = crate::provider::MultiProvider::default_model_selection_from_route(
                &bare_name,
                &route.api_method,
                &route.provider,
            );
            Some(selection.model_spec)
        })() else {
            return;
        };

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
}
