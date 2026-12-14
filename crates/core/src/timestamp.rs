// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! UTC timestamps: `yyyyMMddTHHmmssZ` in backup file names,
//! `yyyy-MM-ddTHH:mm:ss.fffZ` in the log and `yyyyMMdd` in log file names.
//!
//! Date conversion after Howard Hinnant, "chrono-Compatible Low-Level Date
//! Algorithms" (`days_from_civil`, `civil_from_days`).

use std::time::{Duration, SystemTime, UNIX_EPOCH};

const SECONDS_PER_DAY: u64 = 86_400;

/// Formats a point in time as `yyyyMMddTHHmmssZ` in UTC, to the second.
/// Times before 1970 are written as 1970-01-01.
pub(crate) fn format(time: SystemTime) -> String {
    let seconds = time
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_secs();
    let days = i64::try_from(seconds / SECONDS_PER_DAY).unwrap_or(i64::MAX);
    let rest = seconds % SECONDS_PER_DAY;
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}{month:02}{day:02}T{:02}{:02}{:02}Z",
        rest / 3600,
        rest / 60 % 60,
        rest % 60
    )
}

/// Parses `yyyyMMddTHHmmssZ`. Anything else, an invalid date included,
/// gives `None`.
pub(crate) fn parse(text: &str) -> Option<SystemTime> {
    let bytes = text.as_bytes();
    if bytes.len() != 16 || bytes[8] != b'T' || bytes[15] != b'Z' {
        return None;
    }
    let number = |range: std::ops::Range<usize>| -> Option<u32> {
        let part = &text[range];
        part.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| part.parse().ok())
            .flatten()
    };
    let year = number(0..4)?;
    let month = number(4..6)?;
    let day = number(6..8)?;
    let hour = number(9..11)?;
    let minute = number(11..13)?;
    let second = number(13..15)?;
    if year < 1970
        || !(1..=12).contains(&month)
        || day < 1
        || day > days_in_month(year, month)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return None;
    }
    let days = u64::try_from(days_from_civil(i64::from(year), month, day)).ok()?;
    let seconds = days * SECONDS_PER_DAY
        + u64::from(hour) * 3600
        + u64::from(minute) * 60
        + u64::from(second);
    Some(UNIX_EPOCH + Duration::from_secs(seconds))
}

/// Formats a point in time as `yyyy-MM-ddTHH:mm:ss.fffZ` in UTC, to the
/// millisecond. Times before 1970 are written as 1970-01-01.
pub(crate) fn format_millis(time: SystemTime) -> String {
    let since = time.duration_since(UNIX_EPOCH).unwrap_or(Duration::ZERO);
    let seconds = since.as_secs();
    let days = i64::try_from(seconds / SECONDS_PER_DAY).unwrap_or(i64::MAX);
    let rest = seconds % SECONDS_PER_DAY;
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        rest / 3600,
        rest / 60 % 60,
        rest % 60,
        since.subsec_millis()
    )
}

/// Parses `yyyy-MM-ddTHH:mm:ssZ` or `yyyy-MM-ddTHH:mm:ss.fffZ` with one to
/// nine digits of fractions. Anything else gives `None`.
pub(crate) fn parse_millis(text: &str) -> Option<SystemTime> {
    let (main, fraction) = match text.split_once('.') {
        Some((main, rest)) => (main, Some(rest.strip_suffix('Z')?)),
        None => (text.strip_suffix('Z')?, None),
    };
    let bytes = main.as_bytes();
    if bytes.len() != 19
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes[10] != b'T'
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return None;
    }
    let compact = format!(
        "{}{}{}T{}{}{}Z",
        &main[0..4],
        &main[5..7],
        &main[8..10],
        &main[11..13],
        &main[14..16],
        &main[17..19]
    );
    let mut time = parse(&compact)?;
    if let Some(fraction) = fraction {
        if fraction.is_empty()
            || fraction.len() > 9
            || !fraction.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        let nanos: u32 = format!("{fraction:0<9}").parse().ok()?;
        time += Duration::from_nanos(u64::from(nanos));
    }
    Some(time)
}

/// Formats the UTC date of a point in time as `yyyyMMdd`.
pub(crate) fn format_date(time: SystemTime) -> String {
    format(time)[..8].to_owned()
}

fn is_leap_year(year: u32) -> bool {
    year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400))
}

fn days_in_month(year: u32, month: u32) -> u32 {
    match month {
        2 if is_leap_year(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Days since 1970-01-01 for a date in the proleptic Gregorian calendar.
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let (month, day) = (i64::from(month), i64::from(day));
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let day_of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// Date for a number of days since 1970-01-01.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    // Both values are small and positive by construction.
    (year, month as u32, day as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(seconds: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(seconds)
    }

    #[test]
    fn known_points_in_time() {
        // Values checked with Python: datetime.fromtimestamp(s, timezone.utc).
        for (seconds, text) in [
            (0, "19700101T000000Z"),
            (951_782_400, "20000229T000000Z"),
            (1_798_761_599, "20261231T235959Z"),
            (1_796_470_620, "20261205T113700Z"),
            (4_107_542_400, "21000301T000000Z"),
        ] {
            assert_eq!(format(at(seconds)), text);
            assert_eq!(parse(text), Some(at(seconds)), "{text}");
        }
    }

    #[test]
    fn fractions_of_a_second_are_cut() {
        assert_eq!(
            format(at(1_796_470_620) + Duration::from_millis(999)),
            "20261205T113700Z"
        );
    }

    #[test]
    fn every_day_round_trips() {
        for day in 0..(200 * 366) {
            let time = at(day * SECONDS_PER_DAY + 3_723);
            assert_eq!(parse(&format(time)), Some(time));
        }
    }

    #[test]
    fn log_timestamps_round_trip() {
        let time = at(1_796_470_620) + Duration::from_millis(42);
        assert_eq!(format_millis(time), "2026-12-05T11:37:00.042Z");
        assert_eq!(parse_millis("2026-12-05T11:37:00.042Z"), Some(time));
        assert_eq!(
            parse_millis("2026-12-05T11:37:00Z"),
            Some(at(1_796_470_620))
        );
        assert_eq!(
            parse_millis("2026-12-05T11:37:00.000000042Z"),
            Some(at(1_796_470_620) + Duration::from_nanos(42))
        );
        assert_eq!(format_date(time), "20261205");
    }

    #[test]
    fn invalid_log_timestamps_are_rejected() {
        for text in [
            "",
            "2026-12-05T11:37:00",
            "2026-12-05 11:37:00Z",
            "2026-12-05T11:37:00.Z",
            "2026-12-05T11:37:00.1234567890Z",
            "2026-12-05T11:37:00.12aZ",
            "2026-13-05T11:37:00Z",
            "20261205T113700Z",
        ] {
            assert_eq!(parse_millis(text), None, "{text}");
        }
    }

    #[test]
    fn invalid_text_is_rejected() {
        for text in [
            "",
            "20261205T113700",
            "20261205 113700Z",
            "20261205T113700Z-schema1",
            "2026120xT113700Z",
            "+0261205T113700Z",
            "20261305T113700Z",
            "20260230T113700Z",
            "20250229T113700Z",
            "20261205T243700Z",
            "20261205T116000Z",
            "19691231T235959Z",
        ] {
            assert_eq!(parse(text), None, "{text}");
        }
    }
}
