//! Pure helpers for the settings Profiles page: local day keys, the activity
//! grid, watch-time labels, and the hovering tooltip text.

use spectate_store::WatchStats;

/// Weeks the activity grid shows. Sixteen columns of seven days is about four
/// months, which fits the settings sheet width without scrolling sideways.
pub const WEEKS: usize = 16;

/// One painted day in the activity grid. `empty` marks a slot outside the
/// range (a day after today in the last column), so it paints as a blank box
/// and never gets a tooltip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    pub key: String,
    pub seconds: u64,
    pub level: u8,
    pub empty: bool,
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// Howard Hinnant's civil-from-days: days since 1970-01-01 to year, month, day.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn key_from_days(days: i64) -> String {
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}")
}

fn local_days(unix_seconds: u64, utc_offset_seconds: i64) -> i64 {
    let seconds = (unix_seconds.min(i64::MAX as u64) as i64).saturating_add(utc_offset_seconds);
    seconds.div_euclid(86_400)
}

/// The local calendar day for a unix timestamp, as `YYYY-MM-DD`.
pub fn day_key(unix_seconds: u64, utc_offset_seconds: i64) -> String {
    key_from_days(local_days(unix_seconds, utc_offset_seconds))
}

/// A watch-time total in the shortest readable form.
pub fn format_watch_time(seconds: u64) -> String {
    if seconds == 0 {
        return "0 min".to_string();
    }
    if seconds < 60 {
        return format!("{seconds} s");
    }
    if seconds < 3_600 {
        return format!("{} min", seconds / 60);
    }
    let hours = seconds / 3_600;
    let minutes = (seconds % 3_600) / 60;
    if minutes == 0 {
        format!("{hours} h")
    } else {
        format!("{hours} h {minutes:02} min")
    }
}

/// Five square intensities used by the activity chart: none, under 15 min,
/// under an hour, under three hours, and three hours or more.
pub fn activity_level(seconds: u64) -> u8 {
    match seconds {
        0 => 0,
        1..=899 => 1,
        900..=3_599 => 2,
        3_600..=10_799 => 3,
        _ => 4,
    }
}

/// "2026-12-15" becomes "Dec 15, 2026". A malformed key stays as it is.
pub fn day_label(key: &str) -> String {
    let bytes = key.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return key.to_string();
    }
    let (Ok(year), Ok(month), Ok(day)) = (
        key[0..4].parse::<u32>(),
        key[5..7].parse::<usize>(),
        key[8..10].parse::<u32>(),
    ) else {
        return key.to_string();
    };
    let Some(name) = month.checked_sub(1).and_then(|index| MONTHS.get(index)) else {
        return key.to_string();
    };
    if day == 0 {
        return key.to_string();
    }
    format!("{name} {day}, {year}")
}

/// The chart columns, oldest first. Rows run Sunday (0) through Saturday (6),
/// and the last column holds today. Days after today stay empty.
pub fn activity_grid(
    stats: &WatchStats,
    today_unix: u64,
    utc_offset_seconds: i64,
    weeks: usize,
) -> Vec<[Cell; 7]> {
    if weeks == 0 {
        return Vec::new();
    }
    let today = local_days(today_unix, utc_offset_seconds);
    // 1970-01-01 was a Thursday, so Sunday-based weekdays start at 4.
    let today_weekday = (today + 4).rem_euclid(7);
    let start = today - today_weekday - (weeks as i64 - 1) * 7;
    let empty = || Cell {
        key: String::new(),
        seconds: 0,
        level: 0,
        empty: true,
    };
    let mut columns = Vec::with_capacity(weeks);
    for column in 0..weeks {
        let days = start + column as i64 * 7;
        let mut cells: [Cell; 7] = std::array::from_fn(|_| empty());
        for (row, cell) in cells.iter_mut().enumerate() {
            let day = days + row as i64;
            if day > today {
                continue;
            }
            let key = key_from_days(day);
            let seconds = stats.days.get(&key).copied().unwrap_or(0);
            *cell = Cell {
                key,
                seconds,
                level: activity_level(seconds),
                empty: false,
            };
        }
        columns.push(cells);
    }
    columns
}

/// Today and the last seven local dates, including days with no playback.
pub fn recent_time(columns: &[[Cell; 7]]) -> (u64, u64) {
    let mut days = columns.iter().flatten().rev().filter(|cell| !cell.empty);
    let today = days.next().map_or(0, |cell| cell.seconds);
    let week = days
        .take(6)
        .fold(today, |total, cell| total.saturating_add(cell.seconds));
    (today, week)
}

/// Label the first Sunday in each month.
pub fn month_label(column: &[Cell; 7]) -> &'static str {
    let sunday = &column[0].key;
    if let Some((_, date)) = sunday.split_once('-')
        && let Some((month, day)) = date.split_once('-')
        && matches!(day, "01" | "02" | "03" | "04" | "05" | "06" | "07")
        && let Ok(month) = month.parse::<usize>()
        && let Some(name) = month.checked_sub(1).and_then(|index| MONTHS.get(index))
    {
        return name;
    }
    ""
}

/// The hover text for a day cell. An empty slot has nothing to say.
pub fn tooltip_text(cell: &Cell) -> String {
    if cell.empty {
        return String::new();
    }
    let label = day_label(&cell.key);
    if cell.seconds == 0 {
        format!("{label}: no watch time")
    } else {
        format!("{label}: {} watched", format_watch_time(cell.seconds))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stats(days: &[(&str, u64)], channels: &[(&str, u64)]) -> WatchStats {
        WatchStats {
            days: days
                .iter()
                .map(|(day, seconds)| (day.to_string(), *seconds))
                .collect(),
            channels: channels
                .iter()
                .map(|(channel, seconds)| (channel.to_string(), *seconds))
                .collect(),
        }
    }

    #[test]
    fn day_keys_use_the_local_calendar_day() {
        assert_eq!(day_key(0, 0), "1970-01-01");
        assert_eq!(day_key(0, -3_600), "1969-12-31");
        // 2026-12-15T23:30:00Z, two hours ahead: already the 16th locally.
        assert_eq!(day_key(1_797_377_400, 7_200), "2026-12-16");
        // 2024-02-29T12:00:00Z is a leap day.
        assert_eq!(day_key(1_709_208_000, 0), "2024-02-29");
    }

    #[test]
    fn watch_time_reads_in_the_shortest_form() {
        assert_eq!(format_watch_time(0), "0 min");
        assert_eq!(format_watch_time(1), "1 s");
        assert_eq!(format_watch_time(59), "59 s");
        assert_eq!(format_watch_time(60), "1 min");
        assert_eq!(format_watch_time(3_599), "59 min");
        assert_eq!(format_watch_time(3_600), "1 h");
        assert_eq!(format_watch_time(3_901), "1 h 05 min");
        assert_eq!(format_watch_time(7_200), "2 h");
        assert_eq!(format_watch_time(7_260), "2 h 01 min");
    }

    #[test]
    fn activity_levels_change_at_their_boundaries() {
        assert_eq!(activity_level(0), 0);
        assert_eq!(activity_level(1), 1);
        assert_eq!(activity_level(899), 1);
        assert_eq!(activity_level(900), 2);
        assert_eq!(activity_level(3_599), 2);
        assert_eq!(activity_level(3_600), 3);
        assert_eq!(activity_level(10_799), 3);
        assert_eq!(activity_level(10_800), 4);
    }

    #[test]
    fn a_day_key_gains_a_readable_label() {
        assert_eq!(day_label("2026-12-15"), "Dec 15, 2026");
        assert_eq!(day_label("2024-02-29"), "Feb 29, 2024");
        assert_eq!(day_label("garbage"), "garbage");
        assert_eq!(day_label("2026-13-01"), "2026-13-01");
    }

    #[test]
    fn the_grid_ends_on_today_and_leaves_future_days_empty() {
        // 2026-12-15T12:00:00Z is a Tuesday.
        let today = 1_797_336_000;
        let recorded = stats(&[("2026-12-14", 3_700), ("2026-12-15", 0)], &[]);
        let grid = activity_grid(&recorded, today, 0, WEEKS);

        assert_eq!(grid.len(), WEEKS);
        let last = &grid[WEEKS - 1];
        // Tuesday is row 2 in a Sunday-first column.
        assert_eq!(last[2].key, "2026-12-15");
        assert!(!last[2].empty);
        assert_eq!(last[2].seconds, 0);
        assert_eq!(last[2].level, 0);
        // Monday holds the recorded 3,700 seconds.
        assert_eq!(last[1].key, "2026-12-14");
        assert_eq!(last[1].seconds, 3_700);
        assert_eq!(last[1].level, 3);
        // Wednesday onward sits after today and is empty.
        for cell in &last[3..] {
            assert!(cell.empty, "{} should be empty", cell.key);
            assert!(cell.key.is_empty());
        }
        // Every earlier column is fully inside the range.
        for column in &grid[..WEEKS - 1] {
            assert!(column.iter().all(|cell| !cell.empty));
        }
    }

    #[test]
    fn recent_time_crosses_the_year_and_counts_unwatched_days() {
        let recorded = stats(
            &[("1969-12-25", 500), ("1969-12-26", 30), ("1970-01-01", 60)],
            &[],
        );
        let grid = activity_grid(&recorded, 0, 0, WEEKS);
        assert_eq!(recent_time(&grid), (60, 90));
        assert_eq!(
            recent_time(&activity_grid(&recorded, 0, -3600, WEEKS)),
            (0, 530)
        );
        let sunday = activity_grid(&recorded, 3 * 86400, 0, 2);
        assert_eq!(month_label(&sunday[0]), "");
        assert_eq!(month_label(&sunday[1]), "Jan");
    }

    #[test]
    fn the_grid_needs_no_weeks_to_be_empty() {
        let recorded = stats(&[], &[]);
        assert!(activity_grid(&recorded, 1_797_336_000, 0, 0).is_empty());
    }

    #[test]
    fn a_tooltip_names_the_day_and_its_watch_time() {
        let watched = Cell {
            key: "2026-12-15".to_string(),
            seconds: 3_901,
            level: 3,
            empty: false,
        };
        assert_eq!(tooltip_text(&watched), "Dec 15, 2026: 1 h 05 min watched");

        let none = Cell {
            key: "2026-12-14".to_string(),
            seconds: 0,
            level: 0,
            empty: false,
        };
        assert_eq!(tooltip_text(&none), "Dec 14, 2026: no watch time");

        let blank = Cell {
            key: String::new(),
            seconds: 0,
            level: 0,
            empty: true,
        };
        assert!(tooltip_text(&blank).is_empty());
    }
}
