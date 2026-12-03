use chrono::{DateTime, Datelike, Local, NaiveDate, Timelike};

/// Parses an RFC 3339 timestamp string into the local timezone.
pub fn parse_local_datetime(raw: &str) -> Option<DateTime<Local>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    DateTime::parse_from_rfc3339(trimmed)
        .ok()
        .map(|dt| dt.with_timezone(&Local))
}

/// Formats a timestamp as `HH:MM` in the local timezone.
///
/// Falls back safely to extracting an ASCII `HH:MM` slice if `raw` is not valid RFC 3339,
/// and never panics on UTF-8 boundaries.
pub fn format_timestamp(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    if let Some(dt) = parse_local_datetime(trimmed) {
        return format!("{:02}:{:02}", dt.hour(), dt.minute());
    }

    // Safe fallback for non-RFC3339 ISO-like strings such as "2026-12-01 09:05:00".
    if let Some(t_idx) = trimmed.find(['T', ' ']) {
        if let Some(time_part) = trimmed.get(t_idx + 1..) {
            if time_part.is_char_boundary(5) {
                if let Some(hhmm) = time_part.get(..5) {
                    let b = hhmm.as_bytes();
                    if b[0].is_ascii_digit()
                        && b[1].is_ascii_digit()
                        && b[2] == b':'
                        && b[3].is_ascii_digit()
                        && b[4].is_ascii_digit()
                    {
                        return hhmm.to_string();
                    }
                }
            }
        }
    }

    trimmed.chars().take(16).collect()
}

/// Formats a timestamp relative to `today` in the local timezone:
/// `"Hoje às HH:MM"`, `"Ontem às HH:MM"`, or `"DD/MM/YYYY HH:MM"`.
pub fn format_relative_timestamp_for_date(dt: DateTime<Local>, today: NaiveDate) -> String {
    let date = dt.date_naive();
    let hhmm = format!("{:02}:{:02}", dt.hour(), dt.minute());

    if date == today {
        format!("Hoje às {hhmm}")
    } else if Some(date) == today.pred_opt() {
        format!("Ontem às {hhmm}")
    } else {
        format!(
            "{:02}/{:02}/{:04} {hhmm}",
            dt.day(),
            dt.month(),
            dt.year()
        )
    }
}

/// Formats a raw RFC 3339 timestamp relative to the current local date:
/// `"Hoje às HH:MM"`, `"Ontem às HH:MM"`, or `"DD/MM/YYYY HH:MM"`.
pub fn format_relative_timestamp(raw: &str) -> String {
    if let Some(dt) = parse_local_datetime(raw) {
        let today = Local::now().date_naive();
        return format_relative_timestamp_for_date(dt, today);
    }
    format_timestamp(raw)
}

/// Returns `true` when both timestamps are valid RFC 3339 strings and
/// `0 <= (curr - prev).num_seconds() < max_secs`.
pub fn is_within_grouping_window(prev_raw: &str, curr_raw: &str, max_secs: i64) -> bool {
    let (Some(prev), Some(curr)) = (
        parse_local_datetime(prev_raw),
        parse_local_datetime(curr_raw),
    ) else {
        return false;
    };
    let diff = (curr - prev).num_seconds();
    diff >= 0 && diff < max_secs
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn parse_local_datetime_handles_valid_and_invalid_inputs() {
        assert!(parse_local_datetime("2026-12-01T14:27:22Z").is_some());
        assert!(parse_local_datetime("  2026-12-01T14:27:22-03:00  ").is_some());
        assert!(parse_local_datetime("").is_none());
        assert!(parse_local_datetime("not-a-timestamp").is_none());
    }

    #[test]
    fn format_timestamp_handles_fallback_and_utf8_safely() {
        assert_eq!(format_timestamp("2026-12-01 09:05:00"), "09:05");
        assert_eq!(format_timestamp(""), "");
        assert_eq!(format_timestamp("foo á:bá"), "foo á:bá");
        assert_eq!(format_timestamp("T á:é"), "T á:é");
        assert_eq!(format_timestamp("2026-12-01T12:3é"), "2026-12-01T12:3é");

        let raw = "2026-12-01T14:27:22Z";
        let dt = parse_local_datetime(raw).unwrap();
        assert_eq!(
            format_timestamp(raw),
            format!("{:02}:{:02}", dt.hour(), dt.minute())
        );
    }

    #[test]
    fn format_relative_timestamp_for_date_formats_today_yesterday_and_older() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();

        let dt_today = Local.with_ymd_and_hms(2026, 12, 1, 14, 27, 0).unwrap();
        assert_eq!(
            format_relative_timestamp_for_date(dt_today, today),
            "Hoje às 14:27"
        );

        let dt_yesterday = Local.with_ymd_and_hms(2026, 11, 30, 8, 5, 0).unwrap();
        assert_eq!(
            format_relative_timestamp_for_date(dt_yesterday, today),
            "Ontem às 08:05"
        );

        let dt_older = Local.with_ymd_and_hms(2026, 11, 25, 23, 59, 0).unwrap();
        assert_eq!(
            format_relative_timestamp_for_date(dt_older, today),
            "25/11/2026 23:59"
        );
    }

    #[test]
    fn is_within_grouping_window_checks_bounds_and_validity() {
        let base = "2026-12-01T14:00:00Z";
        assert!(is_within_grouping_window(base, "2026-12-01T14:00:00Z", 300));
        assert!(is_within_grouping_window(base, "2026-12-01T14:04:59Z", 300));
        assert!(!is_within_grouping_window(base, "2026-12-01T14:05:00Z", 300));
        assert!(!is_within_grouping_window(base, "2026-12-01T13:59:59Z", 300));
        assert!(!is_within_grouping_window("invalid", base, 300));
        assert!(!is_within_grouping_window(base, "invalid", 300));
    }
}
