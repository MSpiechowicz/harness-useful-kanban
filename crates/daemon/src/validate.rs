//! The input rules the REST API and the MCP tools share. Each returns the one-line message a caller is shown.

use std::collections::BTreeMap;

use harness_useful_kanban_protocol::Station;

use crate::model::{COLUMN_COLORS, COLUMN_ICONS, ColumnStyle};

/// The longest ticket title, in characters.
pub const MAX_TITLE_CHARS: usize = 200;

/// The longest ticket description, in characters.
pub const MAX_DESCRIPTION_CHARS: usize = 20_000;

/// Largest page of the activity log.
pub const MAX_PAGE: usize = 200;

/// Page size when the call names none.
pub const DEFAULT_PAGE: usize = 50;

/// Largest page of a job's events.
pub const MAX_EVENT_PAGE: usize = 500;

/// Page size of a job's events when the call names none.
pub const DEFAULT_EVENT_PAGE: usize = 200;

/// The title without its surrounding whitespace, which must be 1 to [`MAX_TITLE_CHARS`] characters.
pub fn ticket_title(title: &str) -> Result<&str, String> {
    let title = title.trim();

    if title.is_empty() || title.chars().count() > MAX_TITLE_CHARS {
        return Err(format!("the title must be 1 to {MAX_TITLE_CHARS} characters"));
    }

    Ok(title)
}

/// A description may be empty, and at most [`MAX_DESCRIPTION_CHARS`] characters.
pub fn ticket_description(description: &str) -> Result<(), String> {
    ticket_text("description", description)
}

/// A spec or acceptance text may be empty, and at most [`MAX_DESCRIPTION_CHARS`] characters.
pub fn ticket_text(field: &str, text: &str) -> Result<(), String> {
    if text.chars().count() > MAX_DESCRIPTION_CHARS {
        return Err(format!(
            "the {field} must be at most {MAX_DESCRIPTION_CHARS} characters"
        ));
    }

    Ok(())
}

/// A comment's text without its surrounding whitespace, which must be 1 to [`MAX_DESCRIPTION_CHARS`] characters.
pub fn comment_body(body: &str) -> Result<&str, String> {
    let body = body.trim();

    if body.is_empty() || body.chars().count() > MAX_DESCRIPTION_CHARS {
        return Err(format!("the comment must be 1 to {MAX_DESCRIPTION_CHARS} characters"));
    }

    Ok(body)
}

/// The column styles of a preferences update: every key a station id, every icon and colour on its allowlist.
pub fn column_styles(columns: &BTreeMap<String, ColumnStyle>) -> Result<(), String> {
    for (station, style) in columns {
        if station.parse::<Station>().is_err() {
            return Err(format!("`{station}` is not a station"));
        }

        if !COLUMN_ICONS.contains(&style.icon.as_str()) {
            return Err(format!(
                "`{}` is not a column icon; the icons are {}",
                style.icon,
                COLUMN_ICONS.join(", ")
            ));
        }

        if !COLUMN_COLORS.contains(&style.color.as_str()) {
            return Err(format!(
                "`{}` is not a column colour; the colours are {}",
                style.color,
                COLUMN_COLORS.join(", ")
            ));
        }
    }

    Ok(())
}

/// A secret reference name: 1 to [`crate::project::MAX_REF_CHARS`] characters, no whitespace or control characters,
/// not starting with `-`. A name only, never a value.
pub fn secret_name(name: &str) -> Result<(), String> {
    let bad = name.is_empty()
        || name.chars().count() > crate::project::MAX_REF_CHARS
        || name.starts_with('-')
        || name.chars().any(|c| c.is_whitespace() || c.is_control());

    if bad {
        return Err(format!(
            "the secret name must be 1 to {} characters without whitespace, not starting with `-`",
            crate::project::MAX_REF_CHARS
        ));
    }

    Ok(())
}

/// The page size asked for: [`DEFAULT_PAGE`] by default, at most [`MAX_PAGE`], at least 1.
pub fn page_size(limit: Option<i64>) -> Result<usize, String> {
    match limit {
        None => Ok(DEFAULT_PAGE),
        Some(limit) if limit < 1 => Err("the limit must be at least 1".to_owned()),
        Some(limit) => Ok((limit as usize).min(MAX_PAGE)),
    }
}

/// The page size of a job's events: [`DEFAULT_EVENT_PAGE`] by default, at most [`MAX_EVENT_PAGE`], at least 1.
pub fn event_page_size(limit: Option<i64>) -> Result<usize, String> {
    match limit {
        None => Ok(DEFAULT_EVENT_PAGE),
        Some(limit) if limit < 1 => Err("the limit must be at least 1".to_owned()),
        Some(limit) => Ok((limit as usize).min(MAX_EVENT_PAGE)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_size_defaults_caps_and_refuses_zero() {
        assert_eq!(page_size(None), Ok(DEFAULT_PAGE));
        assert_eq!(page_size(Some(1)), Ok(1));
        assert_eq!(page_size(Some(MAX_PAGE as i64)), Ok(MAX_PAGE));
        assert_eq!(page_size(Some(MAX_PAGE as i64 + 1)), Ok(MAX_PAGE));
        assert_eq!(page_size(Some(i64::MAX)), Ok(MAX_PAGE));
        assert!(page_size(Some(0)).is_err());
        assert!(page_size(Some(-5)).is_err());
    }
}
