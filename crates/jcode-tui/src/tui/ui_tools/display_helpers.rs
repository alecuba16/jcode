use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

pub(super) fn display_prefix_by_width(s: &str, max_width: usize) -> &str {
    if max_width == 0 {
        return "";
    }
    let mut used = 0usize;
    let mut end = 0usize;
    for (idx, ch) in s.char_indices() {
        let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + cw > max_width {
            break;
        }
        used += cw;
        end = idx + ch.len_utf8();
    }
    &s[..end]
}

pub(super) fn display_suffix_by_width(s: &str, max_width: usize) -> &str {
    if max_width == 0 {
        return "";
    }
    let mut used = 0usize;
    let mut start = s.len();
    for (idx, ch) in s.char_indices().rev() {
        let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + cw > max_width {
            break;
        }
        used += cw;
        start = idx;
    }
    &s[start..]
}

pub(super) fn truncate_end_display(s: &str, max_width: usize) -> String {
    if UnicodeWidthStr::width(s) <= max_width {
        return s.to_string();
    }
    if max_width == 0 {
        return String::new();
    }
    if max_width == 1 {
        return "…".to_string();
    }
    format!(
        "{}…",
        display_prefix_by_width(s, max_width.saturating_sub(1))
    )
}

pub(super) fn truncate_middle_display(s: &str, max_width: usize) -> String {
    if UnicodeWidthStr::width(s) <= max_width {
        return s.to_string();
    }
    if max_width == 0 {
        return String::new();
    }
    if max_width == 1 {
        return "…".to_string();
    }
    let remaining = max_width.saturating_sub(1);
    let head = remaining / 2 + remaining % 2;
    let tail = remaining / 2;
    format!(
        "{}…{}",
        display_prefix_by_width(s, head),
        display_suffix_by_width(s, tail)
    )
}

pub(super) fn truncate_swarm_text(value: &str, max_width: usize) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    truncate_query_display(trimmed, max_width)
}

fn is_search_token_char(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, '_' | '-')
}

fn best_search_token_range(s: &str) -> Option<(usize, usize)> {
    let mut best: Option<(usize, usize, usize)> = None;
    let mut current_start: Option<usize> = None;

    for (idx, ch) in s.char_indices() {
        if is_search_token_char(ch) {
            current_start.get_or_insert(idx);
        } else if let Some(start) = current_start.take() {
            let end = idx;
            let width = UnicodeWidthStr::width(&s[start..end]);
            if width >= 4 {
                match best {
                    Some((_, _, best_width)) if best_width >= width => {}
                    _ => best = Some((start, end, width)),
                }
            }
        }
    }

    if let Some(start) = current_start {
        let end = s.len();
        let width = UnicodeWidthStr::width(&s[start..end]);
        if width >= 4 {
            match best {
                Some((_, _, best_width)) if best_width >= width => {}
                _ => best = Some((start, end, width)),
            }
        }
    }

    best.map(|(start, end, _)| (start, end))
}

pub(super) fn truncate_focus_token_display(s: &str, max_width: usize) -> String {
    if UnicodeWidthStr::width(s) <= max_width {
        return s.to_string();
    }

    let Some((start, end)) = best_search_token_range(s) else {
        return truncate_middle_display(s, max_width);
    };

    let token = &s[start..end];
    let token_width = UnicodeWidthStr::width(token);
    if token_width >= max_width {
        return truncate_middle_display(token, max_width);
    }

    let left_full = &s[..start];
    let right_full = &s[end..];
    let remaining = max_width.saturating_sub(token_width);
    let mut left_budget = remaining / 2;
    let mut right_budget = remaining.saturating_sub(left_budget);

    let mut left = display_suffix_by_width(left_full, left_budget);
    let mut right = display_prefix_by_width(right_full, right_budget);
    let mut left_marker = if left.len() < left_full.len() {
        "…"
    } else {
        ""
    };
    let mut right_marker = if right.len() < right_full.len() {
        "…"
    } else {
        ""
    };

    let mut current_width = UnicodeWidthStr::width(left_marker)
        + UnicodeWidthStr::width(left)
        + token_width
        + UnicodeWidthStr::width(right)
        + UnicodeWidthStr::width(right_marker);

    while current_width > max_width {
        if !right.is_empty() {
            right_budget = right_budget.saturating_sub(1);
            right = display_prefix_by_width(right_full, right_budget);
        } else if !left.is_empty() {
            left_budget = left_budget.saturating_sub(1);
            left = display_suffix_by_width(left_full, left_budget);
        } else if !right_marker.is_empty() {
            right_marker = "";
        } else if !left_marker.is_empty() {
            left_marker = "";
        } else {
            break;
        }
        current_width = UnicodeWidthStr::width(left_marker)
            + UnicodeWidthStr::width(left)
            + token_width
            + UnicodeWidthStr::width(right)
            + UnicodeWidthStr::width(right_marker);
    }

    format!("{}{}{}{}{}", left_marker, left, token, right, right_marker)
}

pub(super) fn truncate_regex_display(pattern: &str, max_width: usize) -> String {
    truncate_focus_token_display(pattern, max_width)
}

pub(super) fn truncate_query_display(query: &str, max_width: usize) -> String {
    truncate_focus_token_display(query, max_width)
}

pub(super) fn truncate_command_display(command: &str, max_width: usize) -> String {
    if UnicodeWidthStr::width(command) <= max_width {
        return command.to_string();
    }
    if max_width <= 1 {
        return "…".to_string();
    }

    let tokens: Vec<&str> = command.split_whitespace().collect();
    if tokens.len() >= 3 {
        let candidates = [
            format!(
                "{} {} … {} {}",
                tokens[0],
                tokens[1],
                tokens[tokens.len() - 2],
                tokens[tokens.len() - 1]
            ),
            format!("{} {} … {}", tokens[0], tokens[1], tokens[tokens.len() - 1]),
            format!("{} … {}", tokens[0], tokens[tokens.len() - 1]),
        ];
        for candidate in candidates {
            if UnicodeWidthStr::width(candidate.as_str()) <= max_width {
                return candidate;
            }
        }
    }

    truncate_middle_display(command, max_width)
}

pub(super) fn truncate_url_display(url: &str, max_width: usize) -> String {
    if UnicodeWidthStr::width(url) <= max_width {
        return url.to_string();
    }

    if let Some((scheme, rest)) = url.split_once("://") {
        let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
        if path.is_empty() {
            return truncate_middle_display(url, max_width);
        }
        let tail = path.rsplit('/').find(|seg| !seg.is_empty()).unwrap_or(path);
        let candidate = format!("{}://{}/…/{}", scheme, host, tail);
        if UnicodeWidthStr::width(candidate.as_str()) <= max_width {
            return candidate;
        }
    }

    truncate_middle_display(url, max_width)
}

pub(super) fn truncate_identifier_display(value: &str, max_width: usize) -> String {
    truncate_middle_display(value, max_width)
}
