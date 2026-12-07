//! Data model: a garden of habits, each with a species, a schedule and the
//! dates it was completed.

use std::collections::BTreeSet;
use std::fmt;
use std::str::FromStr;

use chrono::NaiveDate;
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Habit {
    pub name: String,
    pub species: Species,
    pub schedule: Schedule,
    pub created: NaiveDate,
    #[serde(default)]
    pub completions: BTreeSet<NaiveDate>,
}

impl Habit {
    pub fn new(name: &str, species: Species, schedule: Schedule, created: NaiveDate) -> Self {
        Habit {
            name: name.trim().to_string(),
            species,
            schedule,
            created,
            completions: BTreeSet::new(),
        }
    }

    pub fn done_on(&self, date: NaiveDate) -> bool {
        self.completions.contains(&date)
    }

    /// Flip completion for `date`; returns the new state.
    pub fn toggle(&mut self, date: NaiveDate) -> bool {
        if !self.completions.remove(&date) {
            self.completions.insert(date);
            true
        } else {
            false
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Garden {
    #[serde(default)]
    pub habits: Vec<Habit>,
}

impl Garden {
    /// Find a habit by exact (case-insensitive) name, then by unique prefix,
    /// then by unique substring, so `garden water read` finds "Reading".
    pub fn find(&self, query: &str) -> Result<usize, String> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return Err("empty habit name".into());
        }
        let names: Vec<String> = self.habits.iter().map(|h| h.name.to_lowercase()).collect();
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
                    let list: Vec<_> = hits.iter().map(|&i| self.habits[i].name.as_str()).collect();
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
        Garden {
            habits: ["Reading", "Run", "Meditate"]
                .iter()
                .map(|n| Habit::new(n, Species::Flower, Schedule::Daily, d))
                .collect(),
        }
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

    #[test]
    fn toggle_flips() {
        let mut h = garden().habits.remove(0);
        let d = NaiveDate::from_ymd_opt(2026, 2, 1).unwrap();
        assert!(h.toggle(d));
        assert!(h.done_on(d));
        assert!(!h.toggle(d));
        assert!(!h.done_on(d));
    }
}
