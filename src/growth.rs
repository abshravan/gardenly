//! Growth and health are pure functions of a habit's log and today's
//! date, which keeps them easy to test.

use chrono::{Duration, NaiveDate};

use crate::model::{Garden, Habit};
use crate::schedule::{Schedule, week_start};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stage {
    Seed,
    Sprout,
    Young,
    Mature,
    Blooming,
}

impl Stage {
    pub fn label(self) -> &'static str {
        match self {
            Stage::Seed => "seed",
            Stage::Sprout => "sprout",
            Stage::Young => "young",
            Stage::Mature => "mature",
            Stage::Blooming => "blooming",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Health {
    Thriving,
    Healthy,
    Thirsty,
    Wilting,
    Withered,
}

impl Health {
    pub fn label(self) -> &'static str {
        match self {
            Health::Thriving => "thriving",
            Health::Healthy => "healthy",
            Health::Thirsty => "thirsty",
            Health::Wilting => "wilting",
            Health::Withered => "withered",
        }
    }
}

/// Growth points: one per day the target was met, and half a point per day
/// with partial progress, so hitting the full target grows a plant more.
pub fn growth_points(habit: &Habit) -> usize {
    habit.done_days().count() + habit.partial_days() / 2
}

/// Growth points from entries up to and including `date`.
fn growth_points_until(habit: &Habit, date: NaiveDate) -> usize {
    let (mut done, mut partial) = (0, 0);
    for e in habit.log.range(..=date).map(|(_, e)| e) {
        if e.amount >= habit.target {
            done += 1;
        } else if e.amount > 0 {
            partial += 1;
        }
    }
    done + partial / 2
}

fn stage_for(points: usize) -> Stage {
    match points {
        0 => Stage::Seed,
        1..=2 => Stage::Sprout,
        3..=9 => Stage::Young,
        10..=29 => Stage::Mature,
        _ => Stage::Blooming,
    }
}

/// The plant's size as it was at the end of `date`.
pub fn stage_on(habit: &Habit, date: NaiveDate) -> Stage {
    stage_for(growth_points_until(habit, date))
}

/// Lifetime growth determines size: a plant never shrinks, it wilts.
pub fn stage(habit: &Habit) -> Stage {
    stage_for(growth_points(habit))
}

/// Number of completions needed in the week starting `monday`. The week the
/// habit was created in only asks for as many days as were left in it.
pub fn weekly_target(habit: &Habit, times: u8, monday: NaiveDate) -> usize {
    (times as usize).min(open_days(habit, monday, monday + Duration::days(6)))
}

/// Days in `from..=to` on which the habit existed and wasn't paused.
fn open_days(habit: &Habit, from: NaiveDate, to: NaiveDate) -> usize {
    let mut d = from.max(habit.created);
    let mut n = 0;
    while d <= to {
        if !habit.paused_on(d) {
            n += 1;
        }
        d += Duration::days(1);
    }
    n
}

fn completions_in_week(habit: &Habit, monday: NaiveDate) -> usize {
    habit
        .log
        .range(monday..=monday + Duration::days(6))
        .filter(|(_, e)| e.amount >= habit.target)
        .count()
}

/// Whether the habit still needs doing today.
pub fn due_today(habit: &Habit, today: NaiveDate) -> bool {
    if habit.done_on(today) || habit.paused_on(today) {
        return false;
    }
    match habit.schedule {
        Schedule::PerWeek { times } => {
            let monday = week_start(today);
            completions_in_week(habit, monday) < weekly_target(habit, times, monday)
        }
        _ => habit.expects(today),
    }
}

/// Status summary for one habit. `streak` is in days for daily/day-list
/// schedules and in weeks for N-per-week schedules (`streak_unit` says which).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub streak: u32,
    pub streak_unit: &'static str,
    /// Consecutive recent misses (scheduled days, or failed weeks), not
    /// counting today, which is still in progress.
    pub missed: u32,
    pub health: Health,
    pub stage: Stage,
}

pub fn status(habit: &Habit, today: NaiveDate) -> Status {
    let (streak, missed, unit, behind) = match habit.schedule {
        Schedule::PerWeek { times } => {
            let (s, m, behind) = weekly_streak(habit, times, today);
            (s, m, "wk", behind)
        }
        _ => {
            let (s, m) = daily_streak(habit, today);
            (s, m, "d", false)
        }
    };
    let health = match (&habit.schedule, missed) {
        (Schedule::PerWeek { .. }, 0) if behind => Health::Thirsty,
        (Schedule::PerWeek { .. }, 0) => healthy_or_thriving(streak >= 4),
        (Schedule::PerWeek { .. }, 1) => Health::Wilting,
        (Schedule::PerWeek { .. }, _) => Health::Withered,
        (_, 0) => healthy_or_thriving(streak >= 7),
        (_, 1) => Health::Thirsty,
        (_, 2..=3) => Health::Wilting,
        _ => Health::Withered,
    };
    Status {
        streak,
        streak_unit: unit,
        missed,
        health,
        stage: stage(habit),
    }
}

fn healthy_or_thriving(thriving: bool) -> Health {
    if thriving {
        Health::Thriving
    } else {
        Health::Healthy
    }
}

/// Walk periods newest-first. Leading kept periods form the streak; leading
/// missed periods are the misses. Stops at the first change.
fn streak_and_misses(kept: impl Iterator<Item = bool>) -> (u32, u32) {
    let (mut streak, mut missed) = (0, 0);
    for k in kept {
        match (k, streak, missed) {
            (true, _, 0) => streak += 1,
            (false, 0, _) => missed += 1,
            _ => break,
        }
    }
    (streak, missed)
}

/// Scheduled days from today back to creation. Today counts if done but
/// never counts as a miss (the day isn't over). Rest days are skipped, and so
/// are paused days unless the habit was done anyway.
fn daily_streak(habit: &Habit, today: NaiveDate) -> (u32, u32) {
    let days = std::iter::successors(Some(today), |d| d.pred_opt())
        .take_while(|d| *d >= habit.created)
        .filter(|d| {
            habit.expects(*d)
                || (habit.schedule.is_scheduled(*d) && habit.paused_on(*d) && habit.done_on(*d))
        })
        .filter(|d| *d != today || habit.done_on(today))
        .map(|d| habit.done_on(d));
    streak_and_misses(days)
}

/// Weeks are judged once they end. The current week adds to the streak when
/// its target is already met and never counts as a miss. Returns (streak,
/// missed weeks, whether the current week can no longer reach its target).
fn weekly_streak(habit: &Habit, times: u8, today: NaiveDate) -> (u32, u32, bool) {
    let this_monday = week_start(today);
    let target = weekly_target(habit, times, this_monday);
    let done = completions_in_week(habit, this_monday);
    // Unpaused days left this week, including today.
    let days_left = open_days(habit, today, this_monday + Duration::days(6));
    let behind = done < target && target - done > days_left;
    let current_met = done >= target && target > 0;

    let weeks = std::iter::successors(Some(this_monday), |m| Some(*m - Duration::days(7)))
        .take_while(|m| *m + Duration::days(6) >= habit.created)
        .filter(|m| *m != this_monday || current_met)
        // A week paused throughout neither keeps nor breaks the streak.
        .filter(|m| weekly_target(habit, times, *m) > 0)
        .map(|m| completions_in_week(habit, m) >= weekly_target(habit, times, m));
    let (streak, missed) = streak_and_misses(weeks);
    (streak, missed, behind)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Weather {
    Sunny,
    PartlyCloudy,
    Cloudy,
    Rainy,
}

/// Overall consistency across the garden over the last 7 days (today
/// included only where it is already done), from 0.0 to 1.0.
pub fn weekly_consistency(garden: &Garden, today: NaiveDate) -> Option<f64> {
    let mut expected = 0.0;
    let mut kept = 0.0;
    for h in &garden.habits {
        let mut done_days: f64 = 0.0;
        let mut window_days: f64 = 0.0;
        let mut sched_days: f64 = 0.0;
        for back in 0..7 {
            let day = today - Duration::days(back);
            if day < h.created {
                break;
            }
            let done = h.done_on(day);
            if (day == today && !done) || h.paused_on(day) {
                continue;
            }
            window_days += 1.0;
            if h.expects(day) {
                sched_days += 1.0;
            }
            if done {
                done_days += 1.0;
            }
        }
        match h.schedule {
            Schedule::PerWeek { times } => {
                let want = f64::from(times) * window_days / 7.0;
                expected += want;
                kept += done_days.min(want);
            }
            _ => {
                expected += sched_days;
                kept += done_days.min(sched_days);
            }
        }
    }
    (expected > 0.0).then(|| kept / expected)
}

pub fn weather(garden: &Garden, today: NaiveDate) -> Weather {
    match weekly_consistency(garden, today) {
        None => Weather::Sunny,
        Some(r) if r >= 0.8 => Weather::Sunny,
        Some(r) if r >= 0.55 => Weather::PartlyCloudy,
        Some(r) if r >= 0.3 => Weather::Cloudy,
        Some(_) => Weather::Rainy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Species;

    fn d(m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, m, day).unwrap()
    }

    fn habit(sched: &str, created: NaiveDate, done: &[NaiveDate]) -> Habit {
        let mut h = Habit::new("h", Species::Fern, sched.parse().unwrap(), created);
        for &day in done {
            h.complete(day);
        }
        h
    }

    // 2026-12-07 is a Monday.
    #[test]
    fn new_habit_is_healthy_seed() {
        let h = habit("daily", d(12, 7), &[]);
        let s = status(&h, d(12, 7));
        assert_eq!(
            (s.streak, s.missed, s.health, s.stage),
            (0, 0, Health::Healthy, Stage::Seed)
        );
    }

    #[test]
    fn today_not_done_does_not_break_streak() {
        let h = habit("daily", d(12, 1), &[d(12, 4), d(12, 5), d(12, 6)]);
        let s = status(&h, d(12, 7));
        assert_eq!((s.streak, s.missed, s.health), (3, 0, Health::Healthy));
        let mut h2 = h.clone();
        h2.toggle(d(12, 7), None);
        assert_eq!(status(&h2, d(12, 7)).streak, 4);
    }

    #[test]
    fn misses_wilt_progressively() {
        let h = habit("daily", d(11, 1), &[d(12, 1)]);
        let health = |today| status(&h, today).health;
        assert_eq!(health(d(12, 2)), Health::Healthy);
        assert_eq!(health(d(12, 3)), Health::Thirsty);
        assert_eq!(health(d(12, 4)), Health::Wilting);
        assert_eq!(health(d(12, 5)), Health::Wilting);
        assert_eq!(health(d(12, 6)), Health::Withered);
        assert_eq!(status(&h, d(12, 6)).streak, 0);
    }

    #[test]
    fn streak_stops_at_a_gap() {
        let h = habit("daily", d(11, 1), &[d(12, 1), d(12, 2), d(12, 4), d(12, 5)]);
        assert_eq!(status(&h, d(12, 6)).streak, 2);
    }

    #[test]
    fn thriving_after_a_week() {
        let done: Vec<_> = (1..=7).map(|i| d(12, i)).collect();
        let h = habit("daily", d(11, 1), &done);
        assert_eq!(status(&h, d(12, 7)).health, Health::Thriving);
    }

    #[test]
    fn rest_days_do_not_wilt_weekday_habits() {
        // Done Mon–Fri last week, nothing on the weekend, Monday not yet done.
        let done = [d(11, 30), d(12, 1), d(12, 2), d(12, 3), d(12, 4)];
        let h = habit("weekdays", d(11, 1), &done);
        let s = status(&h, d(12, 7));
        assert_eq!((s.streak, s.missed, s.health), (5, 0, Health::Healthy));
        // The same history wilts a daily habit.
        let daily = habit("daily", d(11, 1), &done);
        assert_eq!(status(&daily, d(12, 7)).health, Health::Wilting);
    }

    #[test]
    fn weekday_habit_due_only_on_weekdays() {
        let h = habit("weekdays", d(11, 1), &[]);
        assert!(!due_today(&h, d(12, 6))); // Sunday
        assert!(due_today(&h, d(12, 7)));
    }

    #[test]
    fn per_week_streak_counts_weeks() {
        // 3/week: met in the weeks of Nov 23 and Nov 30.
        let done = [
            d(11, 23),
            d(11, 25),
            d(11, 27),
            d(11, 30),
            d(12, 2),
            d(12, 4),
        ];
        let h = habit("3/week", d(11, 23), &done);
        let s = status(&h, d(12, 7));
        assert_eq!(
            (s.streak, s.streak_unit, s.missed, s.health),
            (2, "wk", 0, Health::Healthy)
        );
        assert!(due_today(&h, d(12, 7)));
    }

    #[test]
    fn per_week_current_week_met_counts_and_stops_being_due() {
        let done = [d(12, 7), d(12, 8), d(12, 9)];
        let h = habit("3/week", d(12, 7), &done);
        let s = status(&h, d(12, 10));
        assert_eq!(s.streak, 1);
        assert!(!due_today(&h, d(12, 10)));
    }

    #[test]
    fn per_week_missed_week_wilts_and_falling_behind_is_thirsty() {
        let done = [d(11, 23), d(11, 25), d(11, 27), d(11, 30)];
        let h = habit("3/week", d(11, 23), &done);
        let s = status(&h, d(12, 7));
        assert_eq!((s.streak, s.missed, s.health), (0, 1, Health::Wilting));

        // Fresh week, nothing done by Saturday: 3 needed, 2 days left.
        let h = habit("3/week", d(11, 30), &[d(11, 30), d(12, 1), d(12, 2)]);
        assert_eq!(status(&h, d(12, 12)).health, Health::Thirsty);
        assert_eq!(status(&h, d(12, 10)).health, Health::Healthy);
    }

    #[test]
    fn per_week_first_partial_week_is_lenient() {
        // Created on Saturday: only 2 days were left, so 2 completions met it.
        let h = habit("3/week", d(12, 5), &[d(12, 5), d(12, 6)]);
        let s = status(&h, d(12, 7));
        assert_eq!((s.streak, s.missed), (1, 0));
    }

    #[test]
    fn paused_days_neither_count_nor_break_streaks() {
        // Done Nov 30-Dec 2, away Dec 3-5, done Dec 6; checked on Dec 7.
        let mut h = habit(
            "daily",
            d(11, 1),
            &[d(11, 30), d(12, 1), d(12, 2), d(12, 6)],
        );
        assert_eq!(status(&h, d(12, 7)).streak, 1);
        h.pause(d(12, 3), Some(d(12, 5)));
        let s = status(&h, d(12, 7));
        assert_eq!((s.streak, s.missed, s.health), (4, 0, Health::Healthy));
        assert!(due_today(&h, d(12, 7)));
        // Done on a paused day anyway: it still adds to the streak.
        let mut busy = h.clone();
        busy.complete(d(12, 4));
        assert_eq!(status(&busy, d(12, 7)).streak, 5);

        // An open-ended pause: not due, and no wilting however long it lasts.
        h.pause(d(12, 7), None);
        assert!(!due_today(&h, d(12, 7)));
        assert_eq!(status(&h, d(12, 20)).health, Health::Healthy);
        assert_eq!(status(&h, d(12, 20)).streak, 4);
        // Resuming on Dec 20 makes Dec 20 a normal day again.
        assert!(h.end_pauses(d(12, 20)));
        assert!(due_today(&h, d(12, 20)));
        assert_eq!(h.pauses.last().unwrap().until, Some(d(12, 19)));
    }

    #[test]
    fn paused_days_shrink_weekly_targets() {
        // 3/week, paused Thu-Sun: only Mon-Wed are open, so 3 is still the
        // target; pause Wed too and two days do.
        let mut h = habit("3/week", d(11, 1), &[d(11, 30), d(12, 1)]);
        h.pause(d(12, 3), Some(d(12, 6)));
        assert_eq!(weekly_target(&h, 3, d(11, 30)), 3);
        h.pause(d(12, 2), Some(d(12, 6)));
        assert_eq!(weekly_target(&h, 3, d(11, 30)), 2);
        assert_eq!(status(&h, d(12, 7)).missed, 0);
        // A week paused throughout is skipped by the weekly streak.
        let mut h = habit("1/week", d(11, 1), &[d(11, 23), d(12, 7)]);
        h.pause(d(11, 30), Some(d(12, 6)));
        assert_eq!(status(&h, d(12, 7)).streak, 2);
    }

    #[test]
    fn stage_grows_with_completions() {
        let mut h = habit("daily", d(1, 1), &[]);
        let mut stages = vec![stage(&h)];
        for i in 0..30 {
            h.complete(d(1, 1) + Duration::days(i));
            stages.push(stage(&h));
        }
        assert_eq!(stages[1], Stage::Sprout);
        assert_eq!(stages[3], Stage::Young);
        assert_eq!(stages[10], Stage::Mature);
        assert_eq!(stages[30], Stage::Blooming);
        assert!(stages.windows(2).all(|w| w[0] <= w[1]));
    }

    #[test]
    fn partial_days_grow_half_as_much() {
        let mut h = habit("daily", d(1, 1), &[]).with_target(8, None);
        for i in 0..6 {
            h.add_amount(d(1, 1) + Duration::days(i), 4, None);
        }
        assert_eq!(growth_points(&h), 3);
        assert_eq!(stage(&h), Stage::Young);
        // Partial days don't count as done, so they don't make a streak.
        assert_eq!(status(&h, d(1, 7)).streak, 0);
        h.add_amount(d(1, 7), 8, None);
        assert_eq!(growth_points(&h), 4);
        assert_eq!(status(&h, d(1, 7)).streak, 1);
    }

    #[test]
    fn weather_follows_consistency() {
        let today = d(12, 7);
        let all: Vec<_> = (0..7).map(|i| today - Duration::days(i)).collect();
        let g = Garden::of(vec![habit("daily", d(11, 1), &all)]);
        assert_eq!(weather(&g, today), Weather::Sunny);
        let g = Garden::of(vec![habit("daily", d(11, 1), &all[..3])]);
        assert_eq!(weather(&g, today), Weather::Cloudy);
        let g = Garden::of(vec![habit("daily", d(11, 1), &[])]);
        assert_eq!(weather(&g, today), Weather::Rainy);
        assert_eq!(weather(&Garden::default(), today), Weather::Sunny);
    }
}
