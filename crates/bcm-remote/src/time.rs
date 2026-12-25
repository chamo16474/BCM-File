// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! The three ways in which servers write a time. All are in UTC.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// Days since 1970, after the method of Howard Hinnant for the Gregorian calendar.
fn days(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year.rem_euclid(400);
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

fn date(days: i64) -> (i64, i64, i64) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let of_era = days.rem_euclid(146_097);
    let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let place = (5 * of_year + 2) / 153;
    let month = if place < 10 { place + 3 } else { place - 9 };
    let year = year + era * 400 + i64::from(month <= 2);
    (year, month, of_year - (153 * place + 2) / 5 + 1)
}

pub fn from_parts(parts: [i64; 6]) -> Option<SystemTime> {
    let [year, month, day, hour, minute, second] = parts;
    let good = (1970..10_000).contains(&year)
        && (1..=12).contains(&month)
        && (1..=31).contains(&day)
        && (0..24).contains(&hour)
        && (0..60).contains(&minute)
        && (0..=60).contains(&second);
    let seconds = days(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second;
    let seconds = u64::try_from(seconds).ok().filter(|_| good)?;
    Some(UNIX_EPOCH + Duration::from_secs(seconds))
}

/// `20260131235959`, with or without parts of a second and separators, as in
/// `2026-01-31T23:59:59.000Z`.
pub fn digits(text: &str) -> Option<SystemTime> {
    let text = text.split('.').next()?;
    let digits: Vec<i64> = text
        .bytes()
        .filter(u8::is_ascii_digit)
        .map(|digit| (digit - b'0').into())
        .collect();
    if digits.len() != 14 {
        return None;
    }
    let number = |from: usize, to: usize| digits[from..to].iter().fold(0, |sum, d| sum * 10 + d);
    from_parts([
        number(0, 4),
        number(4, 6),
        number(6, 8),
        number(8, 10),
        number(10, 12),
        number(12, 14),
    ])
}

/// From 1 to 12.
pub fn month(text: &str) -> Option<i64> {
    let found = MONTHS.iter().position(|m| m.eq_ignore_ascii_case(text));
    found.map(|index| index as i64 + 1)
}

/// `Sun, 06 Nov 1994 08:49:37 GMT`
pub fn http(text: &str) -> Option<SystemTime> {
    let parts: Vec<&str> = text.split_whitespace().collect();
    let [_, day, name, year, clock, ..] = parts[..] else {
        return None;
    };
    let mut clock = clock.split(':').map(|part| part.parse().ok());
    from_parts([
        year.parse().ok()?,
        month(name)?,
        day.parse().ok()?,
        clock.next()??,
        clock.next()??,
        clock.next()??,
    ])
}

/// `20260131T235959Z`
pub fn stamp(time: SystemTime) -> String {
    let seconds = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    let seconds = seconds.as_secs() as i64;
    let (year, month, day) = date(seconds / 86_400);
    let (hour, minute) = (seconds / 3600 % 24, seconds / 60 % 60);
    let second = seconds % 60;
    format!("{year:04}{month:02}{day:02}T{hour:02}{minute:02}{second:02}Z")
}

/// The year of today, for lists that leave it out.
pub fn this_year() -> i64 {
    stamp(SystemTime::now())[..4].parse().unwrap_or(1970)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_forms_are_the_same_time() {
        let time = UNIX_EPOCH + Duration::from_secs(784_111_777);
        assert_eq!(http("Sun, 06 Nov 1994 08:49:37 GMT"), Some(time));
        assert_eq!(digits("19941106084937.123"), Some(time));
        assert_eq!(digits("1994-11-06T08:49:37.000Z"), Some(time));
        assert_eq!(stamp(time), "19941106T084937Z");
        assert_eq!(
            digits("20240229000000").map(stamp).unwrap(),
            "20240229T000000Z"
        );
        for day in 0..60_000u64 {
            let time = UNIX_EPOCH + Duration::from_secs(day * 86_400 + 5);
            assert_eq!(digits(&stamp(time)), Some(time));
        }
        for bad in ["", "2026", "20261301000000", "20260101250000", "x"] {
            assert_eq!(digits(bad), None, "{bad}");
            assert_eq!(http(bad), None, "{bad}");
        }
    }
}
