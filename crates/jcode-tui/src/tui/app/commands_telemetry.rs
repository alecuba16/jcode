use super::{App, DisplayMessage};

fn telemetry_status_label(checked: [bool; 6]) -> String {
    match checked.iter().filter(|&&on| on).count() {
        0 => "Telemetry: off".to_string(),
        on if on == checked.len() => "Telemetry: sharing everything, thank you".to_string(),
        on => format!("Telemetry: {on} of {} categories on", checked.len()),
    }
}

/// `/telemetry [all|none|<category> on|off]` shows or changes telemetry preferences.
pub(super) fn handle_telemetry_command(app: &mut App, trimmed: &str) -> bool {
    let Some(rest) = trimmed.strip_prefix("/telemetry") else {
        return false;
    };
    if !rest.is_empty()
        && !rest
            .chars()
            .next()
            .map(|c| c.is_whitespace())
            .unwrap_or(false)
    {
        return false;
    }

    use crate::telemetry::TelemetryCategory;
    let args: Vec<String> = rest
        .split_whitespace()
        .map(|a| a.to_ascii_lowercase())
        .collect();
    let mut checked = crate::telemetry::category_settings();
    let parse_on = |v: &str| match v {
        "on" | "yes" | "true" | "1" => Some(true),
        "off" | "no" | "false" | "0" => Some(false),
        _ => None,
    };
    let usage = "Usage: /telemetry [all|none] or /telemetry <category> on|off. Categories: content, usage, crashes, features, cost, accounts.";
    match args.as_slice() {
        [] => {
            let mut text = String::from("Telemetry settings:\n");
            for (i, category) in TelemetryCategory::ALL.into_iter().enumerate() {
                text.push_str(&format!(
                    "  [{}] {} ({}): {}\n",
                    if checked[i] { "x" } else { " " },
                    category.label(),
                    category.key(),
                    category.caption()
                ));
            }
            if crate::telemetry::opt_out_forced_by_env() {
                text.push_str("Your environment disables all telemetry (JCODE_NO_TELEMETRY / DO_NOT_TRACK).\n");
            }
            text.push_str(usage);
            app.push_display_message(DisplayMessage::system(text));
            app.set_status_notice(telemetry_status_label(checked));
            return true;
        }
        [all] if matches!(all.as_str(), "all" | "everything" | "on") => checked = [true; 6],
        [none] if matches!(none.as_str(), "none" | "nothing" | "off") => checked = [false; 6],
        [all, value] if all == "all" && parse_on(value).is_some() => {
            checked = [parse_on(value).unwrap_or(false); 6]
        }
        [key, value] => match (TelemetryCategory::from_key(key), parse_on(value)) {
            (Some(category), Some(on)) => {
                if let Some(i) = TelemetryCategory::ALL.iter().position(|c| *c == category) {
                    checked[i] = on;
                }
            }
            _ => {
                app.push_display_message(DisplayMessage::error(usage.to_string()));
                return true;
            }
        },
        _ => {
            app.push_display_message(DisplayMessage::error(usage.to_string()));
            return true;
        }
    }
    crate::telemetry::set_category_settings(checked);
    let label = telemetry_status_label(checked);
    app.push_display_message(DisplayMessage::system(label.clone()));
    app.set_status_notice(label);
    true
}
