//! Due-based day streaks from per-day completion counts.
//!
//! Port of `backend/internal/domain/activity/streak`:
//! * daily activities are due every day;
//! * weekly activities are due on their scheduled weekdays;
//! * monthly activities are due until the earliest completion of the month
//!   (days from that completion onward are covered).
//!
//! Days where nothing is due are skipped. Walking backwards from today, the
//! first incomplete due day ends the current run; the scan continues to find
//! the longest historical run.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Datelike, Duration, NaiveDate, Utc, Weekday};
use chrono_tz::Tz;

use super::dto::StreakInfo;
use super::model::{FREQUENCY_DAILY, FREQUENCY_MONTHLY, FREQUENCY_WEEKLY};
use super::time_util::{
    add_months, format_date, format_date_month, local_midnight, now_in, weekday_from_name,
};

pub const DEFAULT_WINDOW_DAYS: i32 = 365;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Input {
    pub activity_id: i64,
    pub frequency: String,
    /// Lowercase weekday names (weekly only).
    pub day_frequency: Vec<String>,
    pub completion_amount: i32,
}

/// Go `ParseDayFrequency`: empty/invalid JSON yields no days.
pub fn parse_day_frequency(raw: &str) -> Vec<String> {
    if raw.is_empty() {
        return Vec::new();
    }
    serde_json::from_str::<Vec<String>>(raw).unwrap_or_default()
}

/// Go `Window`: `from` is `windowDays + 1` days before today's local
/// midnight, `to` is tomorrow's local midnight. Both returned in UTC.
pub fn window(tz: Tz, window_days: i32) -> (DateTime<Utc>, DateTime<Utc>) {
    let now = now_in(tz);
    let today = now.date_naive();
    let from = local_midnight(today - Duration::days(i64::from(window_days) + 1), tz);
    let to = local_midnight(today + Duration::days(1), tz);
    (from.with_timezone(&Utc), to.with_timezone(&Utc))
}

/// Go `Compute`: uses the current local date.
pub fn compute(
    daily: &HashMap<i64, HashMap<String, i32>>,
    inputs: &[Input],
    tz: Tz,
    window_days: i32,
) -> StreakInfo {
    compute_at(daily, inputs, tz, window_days, now_in(tz).date_naive())
}

/// Go `computeAt`, with an explicit reference date for tests.
pub fn compute_at(
    daily: &HashMap<i64, HashMap<String, i32>>,
    inputs: &[Input],
    _tz: Tz,
    window_days: i32,
    today: NaiveDate,
) -> StreakInfo {
    if inputs.is_empty() {
        return StreakInfo {
            current: 0,
            longest: 0,
        };
    }

    let (earliest_per_month, weekly_days) = build_schedules(daily, inputs);

    let mut current = 0;
    let mut longest = 0;
    let mut run = 0;
    let mut broke = false;

    for i in 0..window_days {
        let day = today - Duration::days(i64::from(i));
        let (any_due, all_done) = day_status(daily, inputs, &weekly_days, &earliest_per_month, day);
        if !any_due {
            continue;
        }

        if all_done {
            run += 1;
            if run > longest {
                longest = run;
            }
        } else if !broke {
            current = run;
            broke = true;
            run = 0;
        } else {
            run = 0;
        }
    }

    if !broke {
        current = run;
    }

    StreakInfo { current, longest }
}

type EarliestPerMonth = HashMap<i64, HashMap<String, i32>>;
type WeeklyDays = HashMap<i64, HashSet<Weekday>>;

fn build_schedules(
    daily: &HashMap<i64, HashMap<String, i32>>,
    inputs: &[Input],
) -> (EarliestPerMonth, WeeklyDays) {
    let mut earliest_per_month: EarliestPerMonth = HashMap::with_capacity(inputs.len());
    let mut weekly_days: WeeklyDays = HashMap::with_capacity(inputs.len());

    for input in inputs {
        if let Some(counts) = daily.get(&input.activity_id) {
            for (day_key, &count) in counts {
                if count < input.completion_amount {
                    continue;
                }
                if day_key.len() < 7 {
                    continue;
                }
                let Ok(date) = NaiveDate::parse_from_str(day_key, "%Y-%m-%d") else {
                    continue;
                };
                let month_key = day_key[..7].to_string();
                let day_of_month = date.day() as i32;
                let entry = earliest_per_month.entry(input.activity_id).or_default();
                entry
                    .entry(month_key)
                    .and_modify(|current| {
                        if day_of_month < *current {
                            *current = day_of_month;
                        }
                    })
                    .or_insert(day_of_month);
            }
        }

        if input.frequency == FREQUENCY_WEEKLY {
            let set: HashSet<Weekday> = input
                .day_frequency
                .iter()
                .filter_map(|name| weekday_from_name(name))
                .collect();
            weekly_days.insert(input.activity_id, set);
        }
    }

    (earliest_per_month, weekly_days)
}

fn due_on(
    input: &Input,
    weekly_days: &WeeklyDays,
    earliest_per_month: &EarliestPerMonth,
    day: NaiveDate,
) -> bool {
    match input.frequency.as_str() {
        FREQUENCY_DAILY => true,
        FREQUENCY_WEEKLY => weekly_days
            .get(&input.activity_id)
            .is_some_and(|days| days.contains(&day.weekday())),
        FREQUENCY_MONTHLY => {
            let month_key = format_date_month(day);
            match earliest_per_month
                .get(&input.activity_id)
                .and_then(|months| months.get(&month_key))
            {
                Some(&earliest) => (day.day() as i32) < earliest,
                None => true,
            }
        }
        _ => false,
    }
}

fn day_status(
    daily: &HashMap<i64, HashMap<String, i32>>,
    inputs: &[Input],
    weekly_days: &WeeklyDays,
    earliest_per_month: &EarliestPerMonth,
    day: NaiveDate,
) -> (bool, bool) {
    let day_key = format_date(day);
    let mut any_due = false;
    let mut all_done = true;

    for input in inputs {
        if !due_on(input, weekly_days, earliest_per_month, day) {
            continue;
        }
        any_due = true;
        let count = daily
            .get(&input.activity_id)
            .and_then(|days| days.get(&day_key))
            .copied()
            .unwrap_or(0);
        if count < input.completion_amount {
            all_done = false;
        }
    }

    (any_due, all_done)
}

/// Go `add_months` helper re-exported for callers rebuilding month sequences.
pub fn add_months_from(date: NaiveDate, months: i32) -> NaiveDate {
    add_months(date, months)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn daily(pairs: &[(i64, &[(&str, i32)])]) -> HashMap<i64, HashMap<String, i32>> {
        let mut map: HashMap<i64, HashMap<String, i32>> = HashMap::new();
        for (id, days) in pairs {
            let entry = map.entry(*id).or_default();
            for (day, count) in *days {
                entry.insert((*day).to_string(), *count);
            }
        }
        map
    }

    fn daily_input(id: i64, amount: i32) -> Input {
        Input {
            activity_id: id,
            frequency: FREQUENCY_DAILY.into(),
            day_frequency: vec![],
            completion_amount: amount,
        }
    }

    fn weekly_input(id: i64, days: &[&str], amount: i32) -> Input {
        Input {
            activity_id: id,
            frequency: FREQUENCY_WEEKLY.into(),
            day_frequency: days.iter().map(|d| (*d).to_string()).collect(),
            completion_amount: amount,
        }
    }

    fn monthly_input(id: i64, amount: i32) -> Input {
        Input {
            activity_id: id,
            frequency: FREQUENCY_MONTHLY.into(),
            day_frequency: vec![],
            completion_amount: amount,
        }
    }

    #[test]
    fn daily_streak_counts_consecutive_days() {
        let daily = daily(&[(
            1,
            &[
                ("2026-08-13", 1),
                ("2026-08-12", 2),
                ("2026-08-11", 1),
                ("2026-08-08", 1),
                ("2026-08-07", 1),
            ],
        )]);
        let got = compute_at(
            &daily,
            &[daily_input(1, 1)],
            Tz::UTC,
            DEFAULT_WINDOW_DAYS,
            date(2026, 8, 13),
        );
        assert_eq!((got.current, got.longest), (3, 3));
    }

    #[test]
    fn today_incomplete_breaks_current_but_keeps_longest() {
        let daily = daily(&[(1, &[("2026-08-12", 1), ("2026-08-11", 1)])]);
        let got = compute_at(
            &daily,
            &[daily_input(1, 1)],
            Tz::UTC,
            DEFAULT_WINDOW_DAYS,
            date(2026, 8, 13),
        );
        assert_eq!((got.current, got.longest), (0, 2));
    }

    #[test]
    fn longest_keeps_historical_run() {
        let daily = daily(&[(
            1,
            &[
                ("2026-08-13", 1),
                ("2026-07-10", 1),
                ("2026-07-09", 1),
                ("2026-07-08", 1),
            ],
        )]);
        let got = compute_at(
            &daily,
            &[daily_input(1, 1)],
            Tz::UTC,
            DEFAULT_WINDOW_DAYS,
            date(2026, 8, 13),
        );
        assert_eq!((got.current, got.longest), (1, 3));
    }

    #[test]
    fn weekly_skips_non_due_days() {
        let daily = daily(&[(
            1,
            &[
                ("2026-08-10", 1),
                ("2026-08-12", 1),
                ("2026-08-03", 1),
                ("2026-08-05", 1),
            ],
        )]);
        let got = compute_at(
            &daily,
            &[weekly_input(1, &["monday", "wednesday"], 1)],
            Tz::UTC,
            DEFAULT_WINDOW_DAYS,
            date(2026, 8, 13),
        );
        assert_eq!((got.current, got.longest), (4, 4));
    }

    #[test]
    fn weekly_missed_scheduled_day_breaks() {
        let daily = daily(&[(
            1,
            &[("2026-08-10", 1), ("2026-08-03", 1), ("2026-08-05", 1)],
        )]);
        let got = compute_at(
            &daily,
            &[weekly_input(1, &["monday", "wednesday"], 1)],
            Tz::UTC,
            DEFAULT_WINDOW_DAYS,
            date(2026, 8, 13),
        );
        assert_eq!((got.current, got.longest), (0, 3));
    }

    #[test]
    fn monthly_completion_covers_rest_of_month() {
        let daily = daily(&[(1, &[("2026-08-10", 1)])]);
        let got = compute_at(
            &daily,
            &[monthly_input(1, 1)],
            Tz::UTC,
            DEFAULT_WINDOW_DAYS,
            date(2026, 8, 20),
        );
        assert_eq!((got.current, got.longest), (0, 0));
    }

    #[test]
    fn monthly_only_produces_no_day_streak() {
        let daily = daily(&[(1, &[("2026-08-01", 1), ("2026-07-01", 1)])]);
        let got = compute_at(
            &daily,
            &[monthly_input(1, 1)],
            Tz::UTC,
            DEFAULT_WINDOW_DAYS,
            date(2026, 8, 20),
        );
        assert_eq!((got.current, got.longest), (0, 0));
    }

    #[test]
    fn mixed_daily_and_monthly() {
        let mut days = Vec::new();
        for day in 1..=20 {
            days.push((format!("2026-08-{day:02}"), 1));
        }
        let day_refs: Vec<(&str, i32)> = days.iter().map(|(d, c)| (d.as_str(), *c)).collect();
        let daily = daily(&[(1, &day_refs), (2, &[("2026-08-10", 1)])]);
        let got = compute_at(
            &daily,
            &[daily_input(1, 1), monthly_input(2, 1)],
            Tz::UTC,
            DEFAULT_WINDOW_DAYS,
            date(2026, 8, 20),
        );
        assert_eq!((got.current, got.longest), (11, 11));
    }

    #[test]
    fn no_due_days_and_empty_inputs() {
        let daily = daily(&[]);
        let never_due = weekly_input(1, &["funday"], 1);
        let got = compute_at(
            &daily,
            &[never_due],
            Tz::UTC,
            DEFAULT_WINDOW_DAYS,
            date(2026, 8, 13),
        );
        assert_eq!((got.current, got.longest), (0, 0));

        let empty = compute_at(&daily, &[], Tz::UTC, DEFAULT_WINDOW_DAYS, date(2026, 8, 13));
        assert_eq!((empty.current, empty.longest), (0, 0));
    }

    #[test]
    fn completion_amount_is_respected() {
        let daily = daily(&[(1, &[("2026-08-13", 2), ("2026-08-12", 1)])]);
        let got = compute_at(
            &daily,
            &[daily_input(1, 2)],
            Tz::UTC,
            DEFAULT_WINDOW_DAYS,
            date(2026, 8, 13),
        );
        assert_eq!(got.current, 1);
    }

    #[test]
    fn parse_day_frequency_matches_go() {
        assert_eq!(
            parse_day_frequency(r#"["monday","wednesday"]"#),
            vec!["monday", "wednesday"]
        );
        assert!(parse_day_frequency("").is_empty());
        assert!(parse_day_frequency("not-json").is_empty());
    }
}
