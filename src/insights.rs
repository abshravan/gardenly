//! Looking back: the weekly review and time-of-day patterns. Everything here
//! is computed from the habit log, so it is pure and unit tested. `render`
//! turns it into lines of tagged text that the CLI prints plainly and the
//! TUI styles.

use chrono::{Datelike, Duration, NaiveDate, Timelike, Weekday};

use crate::growth::{self, Health, Stage};
use crate::model::{Garden, Habit};
use crate::schedule::{Schedule, week_start};

/// How many recent weeks "best day of the week" looks at.
pub const BEST_DAY_WEEKS: i64 = 12;
/// Heatmap cells from faint to strong; the shade reads even without colour.
const HEAT: [&str; 4] = ["░░", "▒▒", "▓▓", "██"];
/// Timed completions needed before guessing a usual time.
pub const USUAL_MIN_SAMPLES: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DayMark {
    Done,
    Partial,
    Missed,
    /// Not scheduled, or an N-per-week habit's day off.
    Rest,
    /// On a break.
    Paused,
    /// Later than today, or before the habit existed.
    Blank,
}

#[derive(Debug, Clone)]
pub struct HabitWeek {
    pub index: usize,
    /// Monday to Sunday.
    pub days: [DayMark; 7],
    pub kept: usize,
    pub expected: usize,
    /// Total amount logged this week (for quantity habits).
    pub amount: u32,
    pub notes: usize,
    pub stage_from: Stage,
    pub stage_to: Stage,
    pub health: Health,
}

impl HabitWeek {
    pub fn grew(&self) -> bool {
        self.stage_to > self.stage_from
    }

    pub fn wilted(&self) -> bool {
        matches!(self.health, Health::Wilting | Health::Withered)
    }
}

#[derive(Debug, Clone)]
pub struct Review {
    pub monday: NaiveDate,
    pub sunday: NaiveDate,
    /// The week is still going.
    pub in_progress: bool,
    pub habits: Vec<HabitWeek>,
}

impl Review {
    /// Share of expected days kept, across the garden.
    pub fn kept_ratio(&self) -> Option<f64> {
        let expected: usize = self.habits.iter().map(|h| h.expected).sum();
        let kept: usize = self.habits.iter().map(|h| h.kept.min(h.expected)).sum();
        (expected > 0).then(|| kept as f64 / expected as f64)
    }
}

/// The week to review: on Sunday, the week ending today (the Sunday recap);
/// on other days, last week. `ago` overrides: 0 is this week, 1 last week.
pub fn review_monday(today: NaiveDate, ago: Option<u32>) -> NaiveDate {
    let this = week_start(today);
    let ago = ago.unwrap_or(if today.weekday() == Weekday::Sun {
        0
    } else {
        1
    });
    this - Duration::weeks(ago as i64)
}

pub fn review(garden: &Garden, monday: NaiveDate, today: NaiveDate) -> Review {
    let sunday = monday + Duration::days(6);
    let end = sunday.min(today);
    let habits = garden
        .habits
        .iter()
        .enumerate()
        .filter(|(_, h)| h.created <= sunday)
        .map(|(index, h)| habit_week(index, h, monday, end, today))
        .collect();
    Review {
        monday,
        sunday,
        in_progress: today < sunday,
        habits,
    }
}

fn habit_week(
    index: usize,
    h: &Habit,
    monday: NaiveDate,
    end: NaiveDate,
    today: NaiveDate,
) -> HabitWeek {
    let per_week = matches!(h.schedule, Schedule::PerWeek { .. });
    let mut days = [DayMark::Blank; 7];
    let mut expected = 0;
    for (i, mark) in days.iter_mut().enumerate() {
        let d = monday + Duration::days(i as i64);
        if d < h.created || d > end {
            continue;
        }
        let scheduled = h.expects(d);
        // Today is only expected once it's done: the day isn't over.
        if scheduled && !per_week && (d < today || h.done_on(d)) {
            expected += 1;
        }
        *mark = if h.done_on(d) {
            DayMark::Done
        } else if h.paused_on(d) {
            DayMark::Paused
        } else if h.amount_on(d) > 0 {
            DayMark::Partial
        } else if scheduled && !per_week && d != today {
            DayMark::Missed
        } else {
            DayMark::Rest
        };
    }
    if let Schedule::PerWeek { times } = h.schedule {
        expected = growth::weekly_target(h, times, monday);
    }
    let week = h.log.range(monday..=end);
    let (amount, notes) = week.fold((0, 0), |(a, n), (_, e)| (a + e.amount, n + e.notes.len()));
    HabitWeek {
        index,
        days,
        kept: days.iter().filter(|m| **m == DayMark::Done).count(),
        expected,
        amount,
        notes,
        stage_from: growth::stage_on(h, monday - Duration::days(1)),
        stage_to: growth::stage_on(h, end),
        health: growth::status(h, end).health,
    }
}

/// Completion rate per weekday (Monday first) over the last `weeks` weeks,
/// counting only days the habit was expected: (done, expected).
fn weekday_rates(h: &Habit, today: NaiveDate, weeks: i64) -> [(u32, u32); 7] {
    let mut rates = [(0, 0); 7];
    let from = (today - Duration::weeks(weeks)).max(h.created);
    let mut d = from;
    while d <= today {
        // Today only counts once it is done: the day isn't over.
        if h.expects(d) && (d < today || h.done_on(d)) {
            let r = &mut rates[d.weekday().num_days_from_monday() as usize];
            r.1 += 1;
            if h.done_on(d) {
                r.0 += 1;
            }
        }
        d += Duration::days(1);
    }
    rates
}

fn best_of(rates: [(u32, u32); 7]) -> Option<Weekday> {
    let mut best: Option<(usize, f64)> = None;
    for (i, (done, total)) in rates.iter().enumerate() {
        if *total < 2 || *done == 0 {
            continue;
        }
        let r = *done as f64 / *total as f64;
        if best.is_none_or(|(_, b)| r > b + 1e-9) {
            best = Some((i, r));
        }
    }
    best.map(|(i, _)| Weekday::try_from(i as u8).unwrap())
}

/// The weekday this habit is most reliably done on lately.
pub fn best_weekday(h: &Habit, today: NaiveDate) -> Option<Weekday> {
    best_of(weekday_rates(h, today, BEST_DAY_WEEKS))
}

/// The garden's best weekday lately, across all habits.
pub fn best_weekday_overall(garden: &Garden, today: NaiveDate) -> Option<Weekday> {
    let mut sum = [(0, 0); 7];
    for h in &garden.habits {
        for (s, r) in sum.iter_mut().zip(weekday_rates(h, today, BEST_DAY_WEEKS)) {
            s.0 += r.0;
            s.1 += r.1;
        }
    }
    best_of(sum)
}

/// How many timed completions fell in each hour of the day.
pub fn hour_counts(h: &Habit) -> [u32; 24] {
    let mut counts = [0; 24];
    for t in h.log.values().filter_map(|e| e.done_at) {
        counts[t.hour() as usize] += 1;
    }
    counts
}

/// The hour this habit is usually done, once there are enough timed
/// completions. Each hour is scored with its neighbours (wrapping past
/// midnight), so 21:50 and 22:10 count as the same habit time.
pub fn usual_hour(counts: &[u32; 24]) -> Option<u32> {
    if counts.iter().sum::<u32>() < USUAL_MIN_SAMPLES {
        return None;
    }
    let score = |h: usize| counts[(h + 23) % 24] + 2 * counts[h] + counts[(h + 1) % 24];
    (0..24)
        .max_by_key(|&h| (score(h), std::cmp::Reverse(h)))
        .map(|h| h as u32)
}

pub fn hour_label(h: u32) -> String {
    match h {
        0 => "midnight".into(),
        12 => "noon".into(),
        1..=11 => format!("{h}am"),
        _ => format!("{}pm", h - 12),
    }
}

fn weekday_name(d: Weekday) -> &'static str {
    match d {
        Weekday::Mon => "Monday",
        Weekday::Tue => "Tuesday",
        Weekday::Wed => "Wednesday",
        Weekday::Thu => "Thursday",
        Weekday::Fri => "Friday",
        Weekday::Sat => "Saturday",
        Weekday::Sun => "Sunday",
    }
}

// ---------- rendering

/// How a piece of text should look; the CLI ignores it, the TUI styles it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Plain,
    Heading,
    Dim,
    Good,
    Warn,
    Bad,
    /// A heatmap cell, 1 (faint) to 4 (strong).
    Heat(u8),
}

pub type Seg = (String, Tone);
pub type RLine = Vec<Seg>;

fn seg(s: impl Into<String>, t: Tone) -> Seg {
    (s.into(), t)
}

/// The weekly review followed by the time-of-day heatmap.
pub fn render(garden: &Garden, today: NaiveDate, ago: Option<u32>) -> Vec<RLine> {
    let monday = review_monday(today, ago);
    let r = review(garden, monday, today);
    let mut out: Vec<RLine> = Vec::new();

    let title = format!(
        "Week of {} – {}{}",
        r.monday.format("%a %-d %b"),
        r.sunday.format("%a %-d %b"),
        if r.in_progress { " (so far)" } else { "" }
    );
    let mut head = vec![seg(title, Tone::Heading)];
    if r.in_progress {
        // Weekly targets are still open mid-week, so a percentage would mislead.
        let done: usize = r.habits.iter().map(|h| h.kept).sum();
        head.push(seg(format!("  ·  {done} done so far"), Tone::Plain));
    } else if let Some(k) = r.kept_ratio() {
        head.push(seg(format!("  ·  {:.0}% kept", k * 100.0), Tone::Plain));
    }
    out.push(head);
    if r.habits.is_empty() {
        out.push(vec![seg("Nothing was planted yet that week.", Tone::Dim)]);
        return out;
    }
    out.push(vec![]);

    let w = r
        .habits
        .iter()
        .map(|hw| garden.habits[hw.index].name.chars().count())
        .max()
        .unwrap_or(5)
        .max(5);
    out.push(vec![seg(
        format!(
            "  {:<w$}  M T W T F S S   kept   growth             best day",
            "habit"
        ),
        Tone::Dim,
    )]);
    for hw in &r.habits {
        let h = &garden.habits[hw.index];
        let mut line = vec![seg(format!("  {:<w$}  ", h.name), Tone::Plain)];
        for m in hw.days {
            line.push(match m {
                DayMark::Done => seg("●", Tone::Good),
                DayMark::Partial => seg("◐", Tone::Warn),
                DayMark::Missed => seg("·", Tone::Bad),
                DayMark::Rest => seg("·", Tone::Dim),
                DayMark::Paused => seg("‖", Tone::Dim),
                DayMark::Blank => seg(" ", Tone::Plain),
            });
            line.push(seg(" ", Tone::Plain));
        }
        let kept = if hw.expected == 0 && hw.kept == 0 {
            "–".to_string()
        } else {
            format!("{}/{}", hw.kept, hw.expected)
        };
        let tone = if hw.expected > 0 && hw.kept >= hw.expected {
            Tone::Good
        } else {
            Tone::Plain
        };
        line.push(seg(format!("  {kept:<5}  "), tone));
        let growth = if hw.grew() {
            seg(
                format!(
                    "{:<19}",
                    format!("↑ {} → {}", hw.stage_from.label(), hw.stage_to.label())
                ),
                Tone::Good,
            )
        } else if hw.wilted() {
            seg(
                format!("{:<19}", format!("↓ {}", hw.health.label())),
                Tone::Bad,
            )
        } else {
            seg(format!("{:<19}", hw.stage_to.label()), Tone::Dim)
        };
        line.push(growth);
        let best = best_weekday(h, r.sunday.min(today));
        line.push(seg(
            best.map_or("–", |d| &weekday_name(d)[..3]).to_string(),
            Tone::Plain,
        ));
        let mut extra = Vec::new();
        if h.is_quantity() && hw.amount > 0 {
            extra.push(match &h.unit {
                Some(u) => format!("{} {u}", hw.amount),
                None => format!("{} total", hw.amount),
            });
        }
        if hw.notes > 0 {
            extra.push(format!(
                "{} note{}",
                hw.notes,
                if hw.notes == 1 { "" } else { "s" }
            ));
        }
        if !extra.is_empty() {
            line.push(seg(format!("   {}", extra.join(", ")), Tone::Dim));
        }
        out.push(line);
    }

    let names = |pred: &dyn Fn(&HabitWeek) -> bool| -> Vec<&str> {
        r.habits
            .iter()
            .filter(|hw| pred(hw))
            .map(|hw| garden.habits[hw.index].name.as_str())
            .collect()
    };
    let grew = names(&|hw| hw.grew());
    let wilted = names(&|hw| hw.wilted());
    let full = names(&|hw| hw.expected > 0 && hw.kept >= hw.expected);
    out.push(vec![]);
    if !grew.is_empty() {
        out.push(vec![
            seg("Grew: ", Tone::Good),
            seg(grew.join(", "), Tone::Plain),
        ]);
    }
    if !full.is_empty() {
        out.push(vec![
            seg("Kept every day: ", Tone::Good),
            seg(full.join(", "), Tone::Plain),
        ]);
    }
    if !wilted.is_empty() {
        out.push(vec![
            seg("Wilting: ", Tone::Bad),
            seg(wilted.join(", "), Tone::Plain),
            seg("  (a little water brings them back)", Tone::Dim),
        ]);
    }
    if let Some(d) = best_weekday_overall(garden, r.sunday.min(today)) {
        out.push(vec![
            seg("Your best day lately: ", Tone::Plain),
            seg(weekday_name(d), Tone::Heading),
        ]);
    }

    out.push(vec![]);
    out.extend(render_hours(garden));
    out
}

/// One row per habit with timed completions: a 24-hour heatmap, shaded
/// relative to that habit's busiest hour, plus its usual time.
pub fn render_hours(garden: &Garden) -> Vec<RLine> {
    let rows: Vec<(&Habit, [u32; 24])> = garden
        .habits
        .iter()
        .map(|h| (h, hour_counts(h)))
        .filter(|(_, c)| c.iter().any(|n| *n > 0))
        .collect();
    let mut out = vec![vec![seg("When you water", Tone::Heading)]];
    if rows.is_empty() {
        out.push(vec![seg(
            "No times yet. Completions logged live record their time; check back in a few days.",
            Tone::Dim,
        )]);
        return out;
    }
    let w = rows
        .iter()
        .map(|(h, _)| h.name.chars().count())
        .max()
        .unwrap_or(5)
        .max(5);
    let mut axis = String::new();
    for h in (0..24).step_by(3) {
        axis.push_str(&format!("{h:<6}"));
    }
    out.push(vec![seg(format!("  {:<w$}  {axis}", ""), Tone::Dim)]);
    for (h, counts) in rows {
        let max = *counts.iter().max().unwrap_or(&1);
        let mut line = vec![seg(format!("  {:<w$}  ", h.name), Tone::Plain)];
        for &c in &counts {
            line.push(if c == 0 {
                seg("· ", Tone::Dim)
            } else {
                // Scale onto 1..=4 relative to this habit's busiest hour.
                let level = (4 * c).div_ceil(max).clamp(1, 4) as u8;
                seg(HEAT[level as usize - 1], Tone::Heat(level))
            });
        }
        match usual_hour(&counts) {
            Some(u) => line.push(seg(
                format!("  usually around {}", hour_label(u)),
                Tone::Plain,
            )),
            None => line.push(seg("  not enough times yet", Tone::Dim)),
        }
        out.push(line);
    }
    out
}

/// Plain text, for the CLI.
pub fn to_text(lines: &[RLine]) -> String {
    lines
        .iter()
        .map(|l| {
            l.iter()
                .map(|(s, _)| s.as_str())
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Species;
    use chrono::NaiveTime;

    fn d(m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, m, day).unwrap()
    }

    fn at(h: u32, m: u32) -> Option<NaiveTime> {
        NaiveTime::from_hms_opt(h, m, 0)
    }

    // 2026-11-30 is a Monday; 2026-12-06 a Sunday; 2026-12-07 a Monday.

    #[test]
    fn reviews_last_week_except_on_sunday() {
        assert_eq!(review_monday(d(12, 7), None), d(11, 30));
        assert_eq!(review_monday(d(12, 9), None), d(11, 30));
        assert_eq!(review_monday(d(12, 6), None), d(11, 30)); // Sunday: this week
        assert_eq!(review_monday(d(12, 9), Some(0)), d(12, 7));
        assert_eq!(review_monday(d(12, 9), Some(2)), d(11, 23));
    }

    #[test]
    fn week_marks_and_counts() {
        let mut h = Habit::new("Code", Species::Tree, "weekdays".parse().unwrap(), d(11, 1));
        for day in [30, 1, 2, 4] {
            let date = if day == 30 { d(11, 30) } else { d(12, day) };
            h.toggle(date, None);
        }
        h.add_note(d(12, 2), "shipped it");
        let g = Garden::of(vec![h]);
        let r = review(&g, d(11, 30), d(12, 7));
        let hw = &r.habits[0];
        use DayMark::*;
        assert_eq!(hw.days, [Done, Done, Done, Missed, Done, Rest, Rest]);
        assert_eq!((hw.kept, hw.expected, hw.notes), (4, 5, 1));
        assert!(!r.in_progress);
        assert_eq!(r.kept_ratio(), Some(0.8));
    }

    #[test]
    fn current_week_is_in_progress_and_today_is_not_a_miss() {
        let mut h = Habit::new("Read", Species::Flower, Schedule::Daily, d(11, 1));
        h.toggle(d(12, 7), None);
        let g = Garden::of(vec![h]);
        let r = review(&g, d(12, 7), d(12, 8));
        use DayMark::*;
        assert_eq!(
            r.habits[0].days,
            [Done, Rest, Blank, Blank, Blank, Blank, Blank]
        );
        // Today (Tuesday) isn't expected yet, so Monday alone is 1 of 1.
        assert_eq!((r.habits[0].kept, r.habits[0].expected), (1, 1));
        assert!(r.in_progress);
    }

    #[test]
    fn per_week_habit_expects_its_target() {
        let mut h = Habit::new("Gym", Species::Tree, "3/week".parse().unwrap(), d(11, 1));
        h.toggle(d(11, 30), None);
        h.toggle(d(12, 3), None);
        let g = Garden::of(vec![h]);
        let hw = &review(&g, d(11, 30), d(12, 7)).habits[0];
        assert_eq!((hw.kept, hw.expected), (2, 3));
        assert!(!hw.days.contains(&DayMark::Missed));
    }

    #[test]
    fn growth_and_wilting_over_the_week() {
        let mut grew = Habit::new("A", Species::Fern, Schedule::Daily, d(11, 1));
        for i in 0..7 {
            grew.toggle(d(11, 30) + Duration::days(i), None);
        }
        let mut wilted = Habit::new("B", Species::Fern, Schedule::Daily, d(11, 1));
        wilted.toggle(d(11, 30), None);
        let g = Garden::of(vec![grew, wilted]);
        let r = review(&g, d(11, 30), d(12, 7));
        assert!(r.habits[0].grew());
        assert_eq!(
            (r.habits[0].stage_from, r.habits[0].stage_to),
            (Stage::Seed, Stage::Young)
        );
        assert!(!r.habits[0].wilted());
        assert!(r.habits[1].wilted());
        let text = to_text(&render(&g, d(12, 7), None));
        assert!(text.contains("Grew: A"), "{text}");
        assert!(text.contains("Wilting: B"), "{text}");
        assert!(text.contains("Kept every day: A"), "{text}");
    }

    #[test]
    fn paused_days_are_marked_and_not_expected() {
        let mut h = Habit::new("Read", Species::Flower, Schedule::Daily, d(11, 1));
        h.toggle(d(11, 30), None);
        h.pause(d(12, 2), Some(d(12, 6)));
        let g = Garden::of(vec![h]);
        let hw = &review(&g, d(11, 30), d(12, 7)).habits[0];
        use DayMark::*;
        assert_eq!(
            hw.days,
            [Done, Missed, Paused, Paused, Paused, Paused, Paused]
        );
        assert_eq!((hw.kept, hw.expected), (1, 2));
    }

    #[test]
    fn habits_planted_after_the_week_are_left_out() {
        let g = Garden::of(vec![Habit::new(
            "New",
            Species::Fern,
            Schedule::Daily,
            d(12, 7),
        )]);
        assert!(review(&g, d(11, 30), d(12, 7)).habits.is_empty());
    }

    #[test]
    fn best_weekday_prefers_the_most_reliable_day() {
        let mut h = Habit::new("Run", Species::Tree, Schedule::Daily, d(9, 1));
        // Every Tuesday, and every other Thursday.
        let mut day = d(9, 1);
        let mut thursday = false;
        while day <= d(12, 6) {
            match day.weekday() {
                Weekday::Tue => {
                    h.toggle(day, None);
                }
                Weekday::Thu => {
                    if thursday {
                        h.toggle(day, None);
                    }
                    thursday = !thursday;
                }
                _ => {}
            }
            day += Duration::days(1);
        }
        assert_eq!(best_weekday(&h, d(12, 7)), Some(Weekday::Tue));
        let empty = Habit::new("x", Species::Tree, Schedule::Daily, d(12, 1));
        assert_eq!(best_weekday(&empty, d(12, 7)), None);
    }

    #[test]
    fn usual_hour_needs_samples_and_wraps_midnight() {
        let mut h = Habit::new("Read", Species::Flower, Schedule::Daily, d(11, 1));
        h.toggle(d(12, 1), at(22, 10));
        h.toggle(d(12, 2), at(21, 50));
        assert_eq!(usual_hour(&hour_counts(&h)), None);
        h.toggle(d(12, 3), at(22, 30));
        h.toggle(d(12, 4), at(7, 0));
        let counts = hour_counts(&h);
        assert_eq!((counts[21], counts[22], counts[7]), (1, 2, 1));
        assert_eq!(usual_hour(&counts), Some(22));

        let mut late = [0; 24];
        late[23] = 2;
        late[0] = 2;
        late[1] = 1;
        assert_eq!(usual_hour(&late), Some(0));
        assert_eq!(hour_label(0), "midnight");
        assert_eq!(hour_label(12), "noon");
        assert_eq!(hour_label(22), "10pm");
        assert_eq!(hour_label(7), "7am");
    }

    #[test]
    fn heatmap_lists_only_habits_with_times() {
        let mut timed = Habit::new("Read", Species::Flower, Schedule::Daily, d(11, 1));
        for (i, h) in [22, 22, 21].into_iter().enumerate() {
            timed.toggle(d(12, 1) + Duration::days(i as i64), at(h, 0));
        }
        let mut untimed = Habit::new("Floss", Species::Fern, Schedule::Daily, d(11, 1));
        untimed.toggle(d(12, 1), None);
        let text = to_text(&render_hours(&Garden::of(vec![timed, untimed])));
        assert!(
            text.contains("Read") && text.contains("usually around 10pm"),
            "{text}"
        );
        assert!(!text.contains("Floss"), "{text}");
    }
}
