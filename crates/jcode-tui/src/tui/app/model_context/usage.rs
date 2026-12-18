use super::*;

impl App {
    pub(in crate::tui::app) fn handle_usage_report(
        &mut self,
        results: Vec<crate::usage::ProviderUsage>,
    ) {
        self.usage_report_refreshing = false;
        crate::tui::ui::prepare::invalidate_header_prep_cache();
        if self.update_reset_usage_card(&results) {
            return;
        }
        self.clear_usage_transient_ui();
        let shown = self.filter_usage_reports(&results);
        let cards = self.usage_cards(&shown, false, results.len(), results.len(), false);
        self.replace_usage_cards(cards);
        if results.is_empty() {
            self.set_status_notice("Usage → no connected providers");
        } else {
            self.set_status_notice("Usage → updated");
        }
    }

    pub(in crate::tui::app) fn handle_usage_report_progress(
        &mut self,
        progress: crate::usage::ProviderUsageProgress,
    ) {
        self.usage_report_refreshing = !progress.done;
        if self.update_reset_usage_card(&progress.results) {
            return;
        }
        self.clear_usage_transient_ui();
        let shown = self.filter_usage_reports(&progress.results);
        let cards = self.usage_cards(
            &shown,
            !progress.done,
            progress.completed,
            progress.total,
            progress.from_cache,
        );
        self.replace_usage_cards(cards);

        if progress.done {
            if progress.results.is_empty() {
                self.set_status_notice("Usage → no connected providers");
            } else {
                self.set_status_notice("Usage → updated");
            }
        } else if progress.from_cache && progress.total == 0 {
            self.set_status_notice("Usage → showing cached data, refreshing");
        } else if progress.total > 0 {
            self.set_status_notice(format!(
                "Usage → refreshing {}/{}",
                progress.completed.min(progress.total),
                progress.total
            ));
        } else {
            self.set_status_notice("Usage → refreshing");
        }
    }

    pub(in crate::tui::app) fn push_usage_loading_card(&mut self) {
        self.clear_usage_transient_ui();
        if self.usage_reset.display_source_key.is_some() {
            self.push_display_message(DisplayMessage::usage(
                "*busy\trefreshing\n- Checking this account's limits…",
            ));
            self.set_status_notice("Usage → refreshing");
            return;
        }
        for (title, content) in self.usage_cards(&[], true, 0, 0, false) {
            let mut message = DisplayMessage::usage(content);
            message.title = Some(title);
            self.push_display_message(message);
        }
    }

    /// A reset owns one card. Ignore other logins, including their progress
    /// and errors, even if a previous `/usage` request is still in flight.
    fn update_reset_usage_card(&mut self, reports: &[crate::usage::ProviderUsage]) -> bool {
        let Some(key) = &self.usage_reset.display_source_key else {
            return false;
        };
        let report = reports
            .iter()
            .find(|r| r.oauth_source_key.as_ref() == Some(key));
        let card = match report {
            Some(report) => (
                report.provider_name.clone(),
                Self::format_usage_provider_card(report),
            ),
            None if self.usage_report_refreshing => return true,
            None => (
                "Usage".into(),
                "*none\tunavailable\n- Usage is unavailable for this account.".into(),
            ),
        };
        self.replace_usage_cards(vec![card]);
        self.set_status_notice(if report.is_some_and(|r| r.error.is_none()) {
            "Usage → updated"
        } else {
            "Usage → unavailable"
        });
        true
    }

    fn clear_usage_transient_ui(&mut self) {
        self.inline_view_state = None;
        self.usage_overlay = None;
        if self
            .inline_interactive_state
            .as_ref()
            .map(|picker| picker.kind == crate::tui::PickerKind::Usage)
            .unwrap_or(false)
        {
            self.inline_interactive_state = None;
        }
    }

    /// Replace the most recent run of consecutive usage cards in place, so a
    /// refresh updates its own cards instead of stacking duplicates.
    fn replace_usage_cards(&mut self, cards: Vec<(String, String)>) {
        // Other cards share the "usage" role (e.g. `/cache` stats), so match
        // report cards by title or by the provider-card row protocol.
        let is_report = |message: &DisplayMessage| {
            message.role == "usage"
                && (message.content.starts_with('*')
                    || message
                        .title
                        .as_deref()
                        .is_some_and(|title| title == "Usage" || title.starts_with("Usage · ")))
        };
        let Some(end) = self.display_messages.iter().rposition(is_report) else {
            // A cleared transcript or a new session no longer owns this reset.
            if self.usage_reset.display_source_key.is_some() {
                return;
            }
            for (title, content) in cards {
                let mut message = DisplayMessage::usage(content);
                message.title = Some(title);
                self.push_display_message(message);
            }
            return;
        };
        let start = self.display_messages[..end]
            .iter()
            .rposition(|message| !is_report(message))
            .map_or(0, |idx| idx + 1);
        let unchanged = end + 1 - start == cards.len()
            && self.display_messages[start..=end].iter().zip(&cards).all(
                |(message, (title, content))| {
                    message.title.as_deref() == Some(title.as_str()) && &message.content == content
                },
            );
        if unchanged {
            return;
        }
        let replacement = cards.into_iter().map(|(title, content)| {
            let mut message = DisplayMessage::usage(content);
            message.title = Some(title);
            message
        });
        self.display_messages.splice(start..=end, replacement);
        self.bump_display_messages_version();
    }

    fn usage_status_title(&self) -> String {
        match &self.usage_provider_filter {
            Some(filter) => format!("Usage · {filter}"),
            None => "Usage".to_string(),
        }
    }

    fn filter_usage_reports(
        &self,
        reports: &[crate::usage::ProviderUsage],
    ) -> Vec<crate::usage::ProviderUsage> {
        reports
            .iter()
            .filter(|report| {
                self.usage_provider_filter
                    .as_deref()
                    .is_none_or(|filter| usage_provider_matches(&report.provider_name, filter))
            })
            .cloned()
            .collect()
    }

    /// One card per provider, plus a status card while refreshing or when
    /// nothing matches. Returns `(title, content)` pairs.
    fn usage_cards(
        &self,
        shown: &[crate::usage::ProviderUsage],
        refreshing: bool,
        completed: usize,
        total: usize,
        from_cache: bool,
    ) -> Vec<(String, String)> {
        let title = self.usage_status_title();
        let mut cards = Vec::new();
        if refreshing {
            let status = if total > 0 {
                format!("refreshing {}/{}", completed.min(total), total)
            } else {
                "refreshing".to_string()
            };
            let note = if from_cache {
                "Showing cached usage while live limits load…"
            } else {
                "Checking connected provider limits…"
            };
            cards.push((title, format!("*busy\t{status}\n- {note}")));
        } else if shown.is_empty() {
            let content = match &self.usage_provider_filter {
                Some(filter) => format!(
                    "*none\tno match\n- No connected provider matches \"{filter}\".\n- Run `/usage` to see every connected provider."
                ),
                None => "*none\tnot connected\n- No providers are connected yet.\n- Run `/login claude` or `/login openai`, then `/usage` again.".to_string(),
            };
            return vec![(title, content)];
        }
        cards.extend(shown.iter().map(|provider| {
            (
                provider.provider_name.clone(),
                Self::format_usage_provider_card(provider),
            )
        }));
        cards
    }

    /// Card body for one provider, in the row protocol that
    /// `ui_messages::usage::ProviderCard` renders: a `*level\tstatus` header
    /// (`*%\tpeak` for utilization), `= label\tpct\treset` gauges,
    /// `: key\tvalue` details (`+` highlights the value), `! alert`, `- note`,
    /// and blank spacer rows.
    fn format_usage_provider_card(provider: &crate::usage::ProviderUsage) -> String {
        let one_line = |text: &str| text.replace(['\t', '\n'], " ");
        let mut lines = vec![Self::format_usage_provider_summary(provider)];

        if let Some(error) = &provider.error {
            lines.push(format!("! {}", one_line(error)));
            return lines.join("\n");
        }
        if provider.hard_limit_reached {
            lines.push(
                if provider.openai_credits.is_some() {
                    "! Included limit reached"
                } else {
                    "! Hard limit reached"
                }
                .to_string(),
            );
        }

        for limit in &provider.limits {
            let reset = limit
                .resets_at
                .as_deref()
                .map(crate::usage::format_reset_time)
                .unwrap_or_default();
            lines.push(format!(
                "= {}\t{:.0}%\t{}",
                one_line(&limit.name),
                limit.usage_percent.clamp(0.0, 100.0),
                reset
            ));
        }

        let mut details = Vec::new();
        if let Some(credits) = &provider.openai_credits {
            details.push(format!(
                ": {}\t{}",
                credits.label(),
                credits.display_value()
            ));
        }
        if let Some(credits) = &provider.openai_reset_credits {
            let marker = if credits.available_count > 0 {
                '+'
            } else {
                ':'
            };
            details.push(format!(
                "{marker} Banked resets\t{} available",
                credits.available_count
            ));
        }
        if let Some(offer) = &provider.anthropic_limit_reset {
            let next = offer
                .next_available_at
                .as_deref()
                .filter(|_| !offer.available)
                .map(crate::usage::format_reset_time)
                .map(|time| format!(" · next in {}", time))
                .unwrap_or_default();
            let marker = if offer.available { '+' } else { ':' };
            details.push(format!(
                "{marker} Session resets\t{} available{}",
                u64::from(offer.available),
                next
            ));
        }
        for (key, value) in &provider.extra_info {
            let mut key = one_line(key);
            if let Some(first) = key.get(..1) {
                key = first.to_uppercase() + &key[1..];
            }
            details.push(format!(": {}\t{}", key, one_line(value)));
        }
        if !details.is_empty() {
            if !provider.limits.is_empty() {
                lines.push(String::new());
            }
            lines.extend(details);
        }
        if lines.len() == 1 {
            lines.push("- No usage data reported for this account.".to_string());
        }
        lines.join("\n")
    }

    fn format_usage_provider_summary(provider: &crate::usage::ProviderUsage) -> String {
        if provider.error.is_some() {
            return "*crit\terror".to_string();
        }
        if provider.hard_limit_reached {
            if provider.openai_credits.is_some() {
                return "*crit\tincluded limit".to_string();
            }
            return "*crit\thard limit".to_string();
        }
        if let Some(peak) = provider
            .limits
            .iter()
            .map(|limit| limit.usage_percent)
            .reduce(f32::max)
        {
            format!("*%\t{:.0}", peak.clamp(0.0, 100.0))
        } else if provider.extra_info.is_empty()
            && provider.openai_credits.is_none()
            && provider.openai_reset_credits.is_none()
            && provider.anthropic_limit_reset.is_none()
        {
            "*none\tno data".to_string()
        } else {
            "*ok\tconnected".to_string()
        }
    }
}
