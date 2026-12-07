//! Flexible habit schedules: daily, specific weekdays, or N times per week.

use std::fmt;
use std::str::FromStr;

use chrono::{Datelike, NaiveDate, Weekday};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Schedule {
    /// Every day.
    Daily,
    /// Only on the listed weekdays (e.g. Mon–Fri). Other days are rest days.
    Days { days: Vec<Weekday> },
    /// Any N days within each Monday–Sunday week.
    PerWeek { times: u8 },
}

impl Schedule {
    /// Whether `date` is a day on which this habit is expected.
    /// For `PerWeek` every day is eligible: the target is weekly.
    pub fn is_scheduled(&self, date: NaiveDate) -> bool {
        match self {
            Schedule::Daily | Schedule::PerWeek { .. } => true,
            Schedule::Days { days } => days.contains(&date.weekday()),
        }
    }
}

/// Monday of the ISO week containing `date`.
pub fn week_start(date: NaiveDate) -> NaiveDate {
    date - chrono::Duration::days(date.weekday().num_days_from_monday() as i64)
}

const WEEKDAYS: [Weekday; 5] = [
    Weekday::Mon,
    Weekday::Tue,
    Weekday::Wed,
    Weekday::Thu,
    Weekday::Fri,
];

fn day_abbrev(d: Weekday) -> &'static str {
    match d {
        Weekday::Mon => "mon",
        Weekday::Tue => "tue",
        Weekday::Wed => "wed",
        Weekday::Thu => "thu",
        Weekday::Fri => "fri",
        Weekday::Sat => "sat",
        Weekday::Sun => "sun",
    }
}

impl fmt::Display for Schedule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Schedule::Daily => write!(f, "daily"),
            Schedule::Days { days } if days.as_slice() == WEEKDAYS => write!(f, "weekdays"),
            Schedule::Days { days } if days.as_slice() == [Weekday::Sat, Weekday::Sun] => {
                write!(f, "weekends")
            }
            Schedule::Days { days } => {
                let names: Vec<_> = days.iter().map(|d| day_abbrev(*d)).collect();
                write!(f, "{}", names.join(","))
            }
            Schedule::PerWeek { times } => write!(f, "{times}/week"),
        }
    }
}

impl FromStr for Schedule {
    type Err = String;

    /// Accepts `daily`, `weekdays`, `weekends`, `mon,wed,fri`, `3/week` or `3x`.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let s = s.trim().to_lowercase();
        match s.as_str() {
            "daily" | "everyday" | "every day" => return Ok(Schedule::Daily),
            "weekdays" => {
                return Ok(Schedule::Days {
                    days: WEEKDAYS.to_vec(),
                });
            }
            "weekends" => {
                return Ok(Schedule::Days {
                    days: vec![Weekday::Sat, Weekday::Sun],
                });
            }
            _ => {}
        }
        let times = s
            .strip_suffix("/week")
            .or_else(|| s.strip_suffix("x/week"))
            .or_else(|| s.strip_suffix('x'));
        if let Some(n) = times {
            let n: u8 = n
                .trim()
                .trim_end_matches('x')
                .parse()
                .map_err(|_| format!("bad count in schedule '{s}'"))?;
            return match n {
                1..=6 => Ok(Schedule::PerWeek { times: n }),
                7 => Ok(Schedule::Daily),
                _ => Err("times per week must be between 1 and 7".into()),
            };
        }
        let mut days = Vec::new();
        for part in s.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            let d: Weekday = part
                .parse()
                .map_err(|_| format!("unknown schedule or weekday '{part}'"))?;
            if !days.contains(&d) {
                days.push(d);
            }
        }
        if days.is_empty() {
            return Err("empty schedule".into());
        }
        days.sort_by_key(|d| d.num_days_from_monday());
        if days.len() == 7 {
            return Ok(Schedule::Daily);
        }
        Ok(Schedule::Days { days })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_common_forms() {
        assert_eq!("daily".parse::<Schedule>().unwrap(), Schedule::Daily);
        assert_eq!(
            "3/week".parse::<Schedule>().unwrap(),
            Schedule::PerWeek { times: 3 }
        );
        assert_eq!(
            "3x".parse::<Schedule>().unwrap(),
            Schedule::PerWeek { times: 3 }
        );
        assert_eq!(
            "fri, mon,wed".parse::<Schedule>().unwrap(),
            Schedule::Days {
                days: vec![Weekday::Mon, Weekday::Wed, Weekday::Fri]
            }
        );
        assert_eq!(
            "weekdays".parse::<Schedule>().unwrap().to_string(),
            "weekdays"
        );
        assert!("0/week".parse::<Schedule>().is_err());
        assert!("blursday".parse::<Schedule>().is_err());
    }

    #[test]
    fn display_round_trips() {
        for s in ["daily", "weekdays", "weekends", "mon,thu", "2/week"] {
            assert_eq!(s.parse::<Schedule>().unwrap().to_string(), s);
        }
    }

    #[test]
    fn rest_days_are_not_scheduled() {
        let sched: Schedule = "weekdays".parse().unwrap();
        let sat = NaiveDate::from_ymd_opt(2026, 12, 5).unwrap();
        let mon = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        assert!(!sched.is_scheduled(sat));
        assert!(sched.is_scheduled(mon));
        assert_eq!(
            week_start(sat),
            NaiveDate::from_ymd_opt(2026, 11, 30).unwrap()
        );
    }
}
