//! Shell completions. `garden completions <shell>` prints a script that
//! calls back into garden as you type, so Tab completes subcommands, flags
//! and the names of your habits.

use std::ffi::OsStr;
use std::io::Write;

use anyhow::{Result, anyhow};
use clap_complete::CompletionCandidate;
use clap_complete::env::Shells;

use crate::model::Habit;
use crate::storage;

/// The variable the completion script sets when it asks for candidates.
pub const VAR: &str = "COMPLETE";

/// Print the script that registers completions with `shell`.
pub fn print_script(shell: &str) -> Result<()> {
    let shells = Shells::builtins();
    let completer = shells.completer(shell).ok_or_else(|| {
        let names: Vec<_> = shells.names().collect();
        anyhow!("unknown shell '{shell}': try {}", names.join(", "))
    })?;
    let mut out = std::io::stdout().lock();
    completer.write_registration(VAR, "garden", "garden", "garden", &mut out)?;
    out.flush()?;
    Ok(())
}

/// Habits in the garden.
pub fn habits(current: &OsStr) -> Vec<CompletionCandidate> {
    let garden = storage::load().unwrap_or_default();
    candidates(&garden.habits, current)
}

/// Archived habits.
pub fn archived(current: &OsStr) -> Vec<CompletionCandidate> {
    let garden = storage::load().unwrap_or_default();
    candidates(&garden.archived, current)
}

/// Habits in the garden or the archive.
pub fn any_habit(current: &OsStr) -> Vec<CompletionCandidate> {
    let garden = storage::load().unwrap_or_default();
    let mut all = garden.habits;
    all.extend(garden.archived);
    candidates(&all, current)
}

fn candidates(habits: &[Habit], current: &OsStr) -> Vec<CompletionCandidate> {
    // Bash inserts candidates as typed text, so "Morning walk" would become
    // two words; the other shells quote them themselves. Only the bash
    // script sets this variable.
    let bash = std::env::var_os("_CLAP_COMPLETE_COMP_TYPE").is_some();
    // What was typed may still carry the shell's quoting: `Morning\ w`.
    let typed = current
        .to_string_lossy()
        .replace('\\', "")
        .trim_start_matches(['"', '\''])
        .to_string();
    names(habits, &typed)
        .into_iter()
        .map(|h| {
            let value = if bash {
                bash_escape(&h.name)
            } else {
                h.name.clone()
            };
            CompletionCandidate::new(value)
                .help(Some(format!("{} · {}", h.species, h.schedule).into()))
        })
        .collect()
}

/// Backslash-escape characters bash would otherwise split on or expand.
fn bash_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c.is_whitespace() || "'\"\\$`!&;|<>()[]{}*?#~".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Habits whose name starts with what was typed, ignoring case. Garden
/// accepts any unique part of a name, so if nothing starts with it, names
/// containing it are offered instead.
fn names<'a>(habits: &'a [Habit], typed: &str) -> Vec<&'a Habit> {
    let typed = typed.to_lowercase();
    let starts: Vec<_> = habits
        .iter()
        .filter(|h| h.name.to_lowercase().starts_with(&typed))
        .collect();
    if !starts.is_empty() {
        return starts;
    }
    habits
        .iter()
        .filter(|h| h.name.to_lowercase().contains(&typed))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Species;
    use crate::schedule::Schedule;
    use chrono::NaiveDate;

    fn named(names: &[&str]) -> Vec<Habit> {
        let day = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        names
            .iter()
            .map(|n| Habit::new(n, Species::Fern, Schedule::Daily, day))
            .collect()
    }

    fn matches(habits: &[Habit], typed: &str) -> Vec<String> {
        names(habits, typed)
            .iter()
            .map(|h| h.name.clone())
            .collect()
    }

    #[test]
    fn prefix_first_then_anywhere() {
        let hs = named(&["Reading", "Read news", "Running", "Floss"]);
        assert_eq!(
            matches(&hs, ""),
            ["Reading", "Read news", "Running", "Floss"]
        );
        assert_eq!(matches(&hs, "rea"), ["Reading", "Read news"]);
        assert_eq!(matches(&hs, "R"), ["Reading", "Read news", "Running"]);
        assert_eq!(matches(&hs, "oss"), ["Floss"]);
        assert!(matches(&hs, "xyz").is_empty());
    }

    #[test]
    fn bash_names_are_escaped() {
        assert_eq!(bash_escape("Morning walk"), "Morning\\ walk");
        assert_eq!(bash_escape("Mom's call"), "Mom\\'s\\ call");
        assert_eq!(bash_escape("Reading"), "Reading");
    }
}
