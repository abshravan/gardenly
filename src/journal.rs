//! The garden journal: notes attached to habit entries, newest first.

use chrono::{Duration, NaiveDate};

use crate::model::{Entry, Garden, Habit};

/// Journal lines for the last `days` days, newest first, grouped by date.
pub fn lines(garden: &Garden, only: Option<usize>, today: NaiveDate, days: u32) -> Vec<String> {
    let from = today - Duration::days(days.saturating_sub(1) as i64);
    let mut rows: Vec<(NaiveDate, &Habit, &Entry)> = garden
        .habits
        .iter()
        .enumerate()
        .filter(|(i, _)| only.is_none_or(|o| o == *i))
        .flat_map(|(_, h)| {
            h.log
                .range(from..=today)
                .filter(|(_, e)| !e.notes.is_empty())
                .map(move |(d, e)| (*d, h, e))
        })
        .collect();
    rows.sort_by_key(|r| std::cmp::Reverse(r.0));
    let w = rows
        .iter()
        .map(|r| r.1.name.chars().count())
        .max()
        .unwrap_or(0);
    let mut out = Vec::new();
    let mut last = None;
    for (date, h, e) in rows {
        if last != Some(date) {
            if last.is_some() {
                out.push(String::new());
            }
            out.push(date.format("%a %-d %b %Y").to_string());
            last = Some(date);
        }
        let mark = if e.amount >= h.target { "✓" } else { "·" };
        let time = e
            .done_at
            .map(|t| t.format(" %H:%M").to_string())
            .unwrap_or_default();
        let qty = if h.is_quantity() {
            format!(" {}", h.progress(date))
        } else {
            String::new()
        };
        let head = format!("  {mark} {:<w$}{qty}{time}  ", h.name);
        let indent = " ".repeat(head.chars().count());
        for (k, note) in e.notes.iter().enumerate() {
            let lead = if k == 0 { &head } else { &indent };
            out.push(format!("{lead}{note}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Species;
    use crate::schedule::Schedule;

    #[test]
    fn journal_groups_notes_by_day_newest_first() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        let yesterday = today - Duration::days(1);
        let mut g = Garden::default();
        g.habits
            .push(Habit::new("Run", Species::Tree, Schedule::Daily, today));
        g.habits.push(
            Habit::new("Water", Species::Fern, Schedule::Daily, today)
                .with_target(8, Some("glasses".into())),
        );
        g.habits[0].toggle(yesterday, chrono::NaiveTime::from_hms_opt(7, 5, 0));
        g.habits[0].add_note(yesterday, "ran 5k, felt great");
        g.habits[0].add_note(yesterday, "new shoes");
        g.habits[1].add_amount(today, 3, None);
        g.habits[1].add_note(today, "hot day");
        g.habits[1].add_note(today - Duration::days(40), "too old to show");
        assert_eq!(
            lines(&g, None, today, 30),
            vec![
                "Mon 7 Dec 2026",
                "  · Water 3/8 glasses  hot day",
                "",
                "Sun 6 Dec 2026",
                "  ✓ Run   07:05  ran 5k, felt great",
                "                 new shoes",
            ]
        );
        assert_eq!(lines(&g, Some(0), today, 30).len(), 3);
    }
}
