//! Data model: a garden of habits, each with a species, a schedule and the
//! dates it was completed.

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;

use chrono::{NaiveDate, NaiveTime};
use serde::{Deserialize, Serialize};

use crate::schedule::Schedule;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Species {
    Fern,
    Flower,
    Cactus,
    Sunflower,
    Tree,
}

impl Species {
    pub const ALL: [Species; 5] = [
        Species::Fern,
        Species::Flower,
        Species::Cactus,
        Species::Sunflower,
        Species::Tree,
    ];

    /// A deterministic species for a habit name, used when none is given.
    pub fn for_name(name: &str) -> Species {
        let h = name
            .bytes()
            .fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32));
        Species::ALL[(h as usize) % Species::ALL.len()]
    }
}

impl fmt::Display for Species {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Species::Fern => "fern",
            Species::Flower => "flower",
            Species::Cactus => "cactus",
            Species::Sunflower => "sunflower",
            Species::Tree => "tree",
        };
        f.write_str(s)
    }
}

impl FromStr for Species {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Species::ALL
            .into_iter()
            .find(|sp| sp.to_string() == s.trim().to_lowercase())
            .ok_or_else(|| {
                let names: Vec<_> = Species::ALL.iter().map(|s| s.to_string()).collect();
                format!("unknown species '{s}' (try: {})", names.join(", "))
            })
    }
}

/// One day's record for a habit.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// How much was done: 1 for a plain habit, glasses, pages, etc. for a
    /// quantity habit. The day counts as done once it reaches the target.
    #[serde(default)]
    pub amount: u32,
    /// Journal notes, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    /// Local time the target was reached, when logged live (not backfilled).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done_at: Option<NaiveTime>,
}

fn one() -> u32 {
    1
}

fn is_one(n: &u32) -> bool {
    *n == 1
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(from = "HabitRepr")]
pub struct Habit {
    pub name: String,
    pub species: Species,
    pub schedule: Schedule,
    pub created: NaiveDate,
    /// Amount per day that counts as done; 1 for a plain yes/no habit.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub target: u32,
    /// What the amount counts, e.g. "glasses".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    #[serde(default)]
    pub log: BTreeMap<NaiveDate, Entry>,
    /// Where the habit waters itself from, if anywhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto: Option<Auto>,
    /// Breaks (vacation, illness): paused days count as rest days.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pauses: Vec<Pause>,
}

/// A break from a habit, from `from` through `until` (open-ended if none).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pause {
    pub from: NaiveDate,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<NaiveDate>,
}

impl Pause {
    pub fn covers(&self, d: NaiveDate) -> bool {
        d >= self.from && self.until.is_none_or(|u| d <= u)
    }
}

/// An automatic source of completions for a habit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Auto {
    pub source: Source,
    /// The last day a sync covered; the next sync starts the day before, to
    /// catch late commits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_sync: Option<NaiveDate>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Source {
    /// Watered on days with git commits by you.
    GitCommits {
        /// Repositories to read.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        repos: Vec<PathBuf>,
        /// Folders whose immediate subfolders are scanned for repositories at
        /// every sync, so new projects are picked up.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        roots: Vec<PathBuf>,
        /// Only count commits by this author (matched against "Name
        /// <email>"); by default each repository's configured user.email.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        author: Option<String>,
    },
}

/// On-disk form, which also accepts the original format: a plain list of
/// completed dates in `completions`.
#[derive(Deserialize)]
struct HabitRepr {
    name: String,
    species: Species,
    schedule: Schedule,
    created: NaiveDate,
    #[serde(default = "one")]
    target: u32,
    #[serde(default)]
    unit: Option<String>,
    #[serde(default)]
    log: BTreeMap<NaiveDate, Entry>,
    #[serde(default)]
    auto: Option<Auto>,
    #[serde(default)]
    pauses: Vec<Pause>,
    #[serde(default)]
    completions: Vec<NaiveDate>,
}

impl From<HabitRepr> for Habit {
    fn from(r: HabitRepr) -> Self {
        let target = r.target.max(1);
        let mut log = r.log;
        for date in r.completions {
            log.entry(date).or_default().amount = target;
        }
        Habit {
            name: r.name,
            species: r.species,
            schedule: r.schedule,
            created: r.created,
            target,
            unit: r.unit,
            log,
            auto: r.auto,
            pauses: r.pauses,
        }
    }
}

/// What a change to a day's amount did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Change {
    pub before: u32,
    pub after: u32,
}

impl Habit {
    pub fn new(name: &str, species: Species, schedule: Schedule, created: NaiveDate) -> Self {
        Habit {
            name: name.trim().to_string(),
            species,
            schedule,
            created,
            target: 1,
            unit: None,
            log: BTreeMap::new(),
            auto: None,
            pauses: Vec::new(),
        }
    }

    pub fn with_target(mut self, target: u32, unit: Option<String>) -> Self {
        self.target = target.max(1);
        self.unit = unit.filter(|u| !u.trim().is_empty());
        self
    }

    /// A habit measured in amounts rather than yes/no.
    pub fn is_quantity(&self) -> bool {
        self.target > 1 || self.unit.is_some()
    }

    /// Whether the habit is on a break that day.
    pub fn paused_on(&self, date: NaiveDate) -> bool {
        self.pauses.iter().any(|p| p.covers(date))
    }

    /// The break covering `date`, if any.
    pub fn pause_on(&self, date: NaiveDate) -> Option<&Pause> {
        self.pauses.iter().find(|p| p.covers(date))
    }

    /// Whether the habit is expected on `date`: scheduled and not paused.
    /// (For N-per-week habits every unpaused day is eligible.)
    pub fn expects(&self, date: NaiveDate) -> bool {
        self.schedule.is_scheduled(date) && !self.paused_on(date)
    }

    /// Start a break on `from` (through `until`, or until resumed). Replaces
    /// any break still going on or after `from`.
    pub fn pause(&mut self, from: NaiveDate, until: Option<NaiveDate>) {
        self.end_pauses(from);
        self.pauses.push(Pause { from, until });
        self.pauses.sort_by_key(|p| p.from);
    }

    /// End breaks from `day` on: ones that started earlier now end the day
    /// before, later ones are dropped. Returns whether anything changed.
    pub fn end_pauses(&mut self, day: NaiveDate) -> bool {
        let before = self.pauses.clone();
        self.pauses.retain(|p| p.from < day);
        for p in &mut self.pauses {
            if p.until.is_none_or(|u| u >= day) {
                p.until = day.pred_opt();
            }
        }
        self.pauses != before
    }

    /// Change the daily target (and unit). Each past day keeps whether it was
    /// done: a yes/no habit's done days become full days of a new quantity
    /// habit, and a quantity habit turned yes/no keeps its full days as done
    /// (partial progress can't be shown as yes/no). Between two quantity
    /// targets, amounts are real measurements and are kept as they are.
    pub fn retarget(&mut self, target: u32, unit: Option<String>) {
        let old = self.target;
        let was_quantity = self.is_quantity();
        self.target = target.max(1);
        self.unit = unit.filter(|u| !u.trim().is_empty());
        let now_quantity = self.is_quantity();
        let new = self.target;
        for e in self.log.values_mut() {
            match (was_quantity, now_quantity) {
                (false, true) if e.amount >= old => e.amount = new,
                (true, false) => e.amount = u32::from(e.amount >= old),
                _ => {}
            }
            if e.amount < new {
                e.done_at = None;
            }
        }
        self.log.retain(|_, e| e.amount > 0 || !e.notes.is_empty());
    }

    pub fn amount_on(&self, date: NaiveDate) -> u32 {
        self.log.get(&date).map_or(0, |e| e.amount)
    }

    pub fn done_on(&self, date: NaiveDate) -> bool {
        self.amount_on(date) >= self.target
    }

    /// Days on which the target was met.
    pub fn done_days(&self) -> impl Iterator<Item = NaiveDate> + '_ {
        self.log
            .iter()
            .filter(|(_, e)| e.amount >= self.target)
            .map(|(d, _)| *d)
    }

    /// Days with some progress that fell short of the target.
    pub fn partial_days(&self) -> usize {
        self.log
            .values()
            .filter(|e| e.amount > 0 && e.amount < self.target)
            .count()
    }

    /// Set the day's amount. Records `at` when this reaches the target and
    /// forgets it if the day drops below. Empty entries are removed.
    pub fn set_amount(&mut self, date: NaiveDate, amount: u32, at: Option<NaiveTime>) -> Change {
        let target = self.target;
        let entry = self.log.entry(date).or_default();
        let before = entry.amount;
        entry.amount = amount;
        if amount >= target && before < target {
            entry.done_at = at;
        } else if amount < target {
            entry.done_at = None;
        }
        if entry.amount == 0 && entry.notes.is_empty() {
            self.log.remove(&date);
        }
        Change {
            before,
            after: amount,
        }
    }

    /// Add (or with a negative `delta`, remove) some amount.
    pub fn add_amount(&mut self, date: NaiveDate, delta: i64, at: Option<NaiveTime>) -> Change {
        let now = self.amount_on(date) as i64;
        let after = (now + delta).clamp(0, u32::MAX as i64) as u32;
        self.set_amount(date, after, at)
    }

    /// Flip a day between done and not done; returns the new state.
    pub fn toggle(&mut self, date: NaiveDate, at: Option<NaiveTime>) -> bool {
        let done = !self.done_on(date);
        self.set_amount(date, if done { self.target } else { 0 }, at);
        done
    }

    pub fn add_note(&mut self, date: NaiveDate, note: &str) {
        let note = note.trim();
        if !note.is_empty() {
            self.log
                .entry(date)
                .or_default()
                .notes
                .push(note.to_string());
        }
    }

    /// "8 glasses a day" or "8 a day" for a quantity habit.
    pub fn goal(&self) -> Option<String> {
        match (&self.unit, self.is_quantity()) {
            (Some(u), _) => Some(format!("{} {u} a day", self.target)),
            (None, true) => Some(format!("{} a day", self.target)),
            _ => None,
        }
    }

    /// "3/8 glasses", "3/8" or "done"/"not done" for a plain habit.
    pub fn progress(&self, date: NaiveDate) -> String {
        let amount = self.amount_on(date);
        match (&self.unit, self.is_quantity()) {
            (Some(u), _) => format!("{amount}/{} {u}", self.target),
            (None, true) => format!("{amount}/{}", self.target),
            (None, false) if amount >= 1 => "done".into(),
            (None, false) => "not done".into(),
        }
    }
}

#[cfg(test)]
impl Habit {
    /// Mark a day done (test helper).
    pub fn complete(&mut self, date: NaiveDate) {
        self.set_amount(date, self.target, None);
    }
}

/// Parse a target like "8", "8 glasses" or "20 pages" into an amount and unit.
pub fn parse_target(s: &str) -> Result<(u32, Option<String>), String> {
    let s = s.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("none") {
        return Ok((1, None));
    }
    let digits = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    let n: u32 = s[..digits]
        .parse()
        .map_err(|_| format!("a target starts with a number, like '8 glasses' (got '{s}')"))?;
    if n == 0 {
        return Err("the target must be at least 1".into());
    }
    let unit = s[digits..].trim();
    Ok((n, (!unit.is_empty()).then(|| unit.to_string())))
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Garden {
    #[serde(default)]
    pub habits: Vec<Habit>,
    /// Habits put away: kept with their history, out of the garden.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub archived: Vec<Habit>,
}

impl Garden {
    /// Find a habit by exact (case-insensitive) name, then by unique prefix,
    /// then by unique substring, so `garden water read` finds "Reading".
    pub fn find(&self, query: &str) -> Result<usize, String> {
        find_in(&self.habits, query)
    }

    /// The same, among archived habits.
    pub fn find_archived(&self, query: &str) -> Result<usize, String> {
        find_in(&self.archived, query).map_err(|e| e.replace("no habit", "no archived habit"))
    }

    /// Whether a habit (active or archived) already has this name.
    pub fn name_taken(&self, name: &str) -> bool {
        let name = name.trim();
        self.habits
            .iter()
            .chain(&self.archived)
            .any(|h| h.name.eq_ignore_ascii_case(name))
    }
}

#[cfg(test)]
impl Garden {
    /// A garden of these habits (test helper).
    pub fn of(habits: Vec<Habit>) -> Garden {
        Garden {
            habits,
            ..Garden::default()
        }
    }
}

fn find_in(habits: &[Habit], query: &str) -> Result<usize, String> {
    {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return Err("empty habit name".into());
        }
        let names: Vec<String> = habits.iter().map(|h| h.name.to_lowercase()).collect();
        if let Some(i) = names.iter().position(|n| *n == q) {
            return Ok(i);
        }
        let matchers: [&dyn Fn(&str) -> bool; 2] = [&|n| n.starts_with(&q), &|n| n.contains(&q)];
        for m in matchers {
            let hits: Vec<usize> = (0..names.len()).filter(|&i| m(&names[i])).collect();
            match hits.len() {
                0 => continue,
                1 => return Ok(hits[0]),
                _ => {
                    let list: Vec<_> = hits.iter().map(|&i| habits[i].name.as_str()).collect();
                    return Err(format!(
                        "'{query}' matches several habits: {}",
                        list.join(", ")
                    ));
                }
            }
        }
        Err(format!("no habit matches '{query}'"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn garden() -> Garden {
        let d = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        Garden::of(
            ["Reading", "Run", "Meditate"]
                .iter()
                .map(|n| Habit::new(n, Species::Flower, Schedule::Daily, d))
                .collect(),
        )
    }

    #[test]
    fn find_by_exact_prefix_and_substring() {
        let g = garden();
        assert_eq!(g.find("run"), Ok(1));
        assert_eq!(g.find("rea"), Ok(0));
        assert_eq!(g.find("dit"), Ok(2));
        assert!(g.find("r").is_err()); // ambiguous prefix
        assert!(g.find("swim").is_err());
    }

    fn day(m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, m, d).unwrap()
    }

    fn time(h: u32, m: u32) -> Option<NaiveTime> {
        NaiveTime::from_hms_opt(h, m, 0)
    }

    #[test]
    fn toggle_flips_and_records_time() {
        let mut h = garden().habits.remove(0);
        let d = day(2, 1);
        assert!(h.toggle(d, time(7, 30)));
        assert!(h.done_on(d));
        assert_eq!(h.log[&d].done_at, time(7, 30));
        assert!(!h.toggle(d, None));
        assert!(!h.done_on(d));
        assert!(h.log.is_empty());
    }

    #[test]
    fn quantity_counts_toward_target() {
        let d = day(3, 1);
        let mut h = Habit::new("Water", Species::Fern, Schedule::Daily, d)
            .with_target(8, Some("glasses".into()));
        assert!(h.is_quantity());
        assert_eq!(
            h.add_amount(d, 3, time(9, 0)),
            Change {
                before: 0,
                after: 3
            }
        );
        assert!(!h.done_on(d));
        assert_eq!(h.log[&d].done_at, None);
        assert_eq!(h.progress(d), "3/8 glasses");
        assert_eq!(h.partial_days(), 1);
        h.add_amount(d, 5, time(21, 15));
        assert!(h.done_on(d));
        assert_eq!(h.log[&d].done_at, time(21, 15));
        // Going over keeps the original finish time; dropping below clears it.
        h.add_amount(d, 1, time(22, 0));
        assert_eq!(h.log[&d].done_at, time(21, 15));
        h.add_amount(d, -2, None);
        assert_eq!(
            (h.amount_on(d), h.done_on(d), h.log[&d].done_at),
            (7, false, None)
        );
        h.add_amount(d, -100, None);
        assert_eq!(h.amount_on(d), 0);
        assert!(h.log.is_empty());
        // Toggle on a quantity habit fills it to the target.
        assert!(h.toggle(d, None));
        assert_eq!(h.amount_on(d), 8);
    }

    #[test]
    fn notes_survive_unmarking() {
        let d = day(4, 1);
        let mut h = garden().habits.remove(0);
        h.toggle(d, None);
        h.add_note(d, "  ran 5k, felt great ");
        h.add_note(d, "   ");
        h.toggle(d, None);
        assert!(!h.done_on(d));
        assert_eq!(h.log[&d].notes, vec!["ran 5k, felt great"]);
        assert_eq!(h.done_days().count(), 0);
    }

    #[test]
    fn retarget_keeps_each_day_done_or_not() {
        let (a, b, c) = (day(5, 1), day(5, 2), day(5, 3));
        // Yes/no -> 8 glasses: done days become full days.
        let mut h = Habit::new("Water", Species::Fern, Schedule::Daily, a);
        h.toggle(a, time(9, 0));
        h.add_note(b, "forgot");
        h.retarget(8, Some("glasses".into()));
        assert_eq!((h.amount_on(a), h.done_on(a)), (8, true));
        assert_eq!(h.log[&a].done_at, time(9, 0));
        assert_eq!(h.amount_on(b), 0);
        assert!(h.log.contains_key(&b)); // the note stays

        // 8 -> 10 glasses: amounts are measurements; 8 is now partial.
        h.add_amount(c, 10, time(20, 0));
        h.retarget(10, Some("glasses".into()));
        assert_eq!(
            (h.amount_on(a), h.done_on(a), h.log[&a].done_at),
            (8, false, None)
        );
        assert!(h.done_on(c));

        // Quantity -> yes/no: full days stay done, partial ones are dropped.
        h.retarget(1, None);
        assert!(!h.is_quantity());
        assert!(h.done_on(c) && !h.done_on(a));
        assert!(!h.log.contains_key(&a));
    }

    #[test]
    fn archive_lookups_and_names() {
        let mut g = garden();
        let read = g.habits.remove(0);
        g.archived.push(read);
        assert!(g.find("read").is_err());
        assert_eq!(g.find_archived("read"), Ok(0));
        assert!(
            g.find_archived("run")
                .unwrap_err()
                .contains("no archived habit")
        );
        assert!(g.name_taken("READING") && g.name_taken("run"));
        assert!(!g.name_taken("swim"));
    }

    #[test]
    fn pause_and_resume() {
        let mut h = garden().habits.remove(0);
        h.pause(day(6, 10), None);
        assert!(h.paused_on(day(6, 10)) && h.paused_on(day(9, 1)));
        assert!(!h.expects(day(6, 12)) && h.expects(day(6, 9)));
        // Pausing again replaces the open break instead of stacking.
        h.pause(day(6, 12), Some(day(6, 20)));
        assert_eq!(h.pauses.len(), 2);
        assert_eq!(h.pauses[0].until, Some(day(6, 11)));
        assert!(!h.paused_on(day(6, 21)));
        // Resuming on the day a break starts removes it.
        assert!(h.end_pauses(day(6, 12)));
        assert_eq!(h.pauses.len(), 1);
        assert!(!h.end_pauses(day(6, 12)));
    }

    #[test]
    fn parses_targets() {
        assert_eq!(parse_target(""), Ok((1, None)));
        assert_eq!(parse_target("none"), Ok((1, None)));
        assert_eq!(parse_target("8"), Ok((8, None)));
        assert_eq!(parse_target(" 8 glasses "), Ok((8, Some("glasses".into()))));
        assert_eq!(parse_target("20pages"), Ok((20, Some("pages".into()))));
        assert!(parse_target("0").is_err());
        assert!(parse_target("lots").is_err());
    }

    #[test]
    fn loads_the_original_format() {
        let old = r#"{"habits":[{"name":"Read","species":"flower",
            "schedule":{"kind":"daily"},"created":"2026-01-01",
            "completions":["2026-01-02","2026-01-03"]}]}"#;
        let g: Garden = serde_json::from_str(old).unwrap();
        let h = &g.habits[0];
        assert_eq!(h.target, 1);
        assert_eq!(
            h.done_days().collect::<Vec<_>>(),
            vec![day(1, 2), day(1, 3)]
        );

        // Saving writes the new format, which loads back the same.
        let text = serde_json::to_string(&g).unwrap();
        assert!(!text.contains("completions") && !text.contains("target"));
        let again: Garden = serde_json::from_str(&text).unwrap();
        assert_eq!(again.habits[0].log, h.log);
    }
}
