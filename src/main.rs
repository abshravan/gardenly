mod art;
mod creatures;
mod growth;
mod insights;
mod journal;
mod model;
mod schedule;
mod storage;
mod ui;

use anyhow::{Result, bail};
use chrono::{Duration, Local, NaiveDate};
use clap::{Parser, Subcommand, ValueEnum};

use growth::{Health, due_today, status};
use model::{Garden, Habit, Species};
use schedule::Schedule;

/// Terminal Garden: a habit tracker where every habit is a plant.
/// Run with no arguments to open the garden.
#[derive(Parser)]
#[command(name = "garden", version)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Plant a new habit
    Add {
        name: String,
        /// daily, weekdays, weekends, mon,wed,fri or 3/week
        #[arg(short, long, default_value = "daily")]
        schedule: Schedule,
        /// fern, flower, cactus, sunflower or tree (default: picked from the name)
        #[arg(long)]
        species: Option<Species>,
        /// Make it a quantity habit: the daily amount that counts as done,
        /// optionally with a unit ("8 glasses")
        #[arg(short, long)]
        target: Option<String>,
        /// What the amount counts, e.g. glasses (with --target)
        #[arg(short, long, requires = "target")]
        unit: Option<String>,
    },
    /// Mark habits done, or add to a quantity habit (a name prefix is enough:
    /// `garden water read`)
    Water {
        #[arg(required = true)]
        names: Vec<String>,
        /// For quantity habits: how much to add (default 1)
        #[arg(short = 'n', long)]
        amount: Option<u32>,
        /// Attach a journal note, e.g. -m "ran 5k, felt great"
        #[arg(short = 'm', long)]
        note: Option<String>,
        #[command(flatten)]
        when: When,
    },
    /// Undo a mark, or take some amount off a quantity habit
    Unwater {
        #[arg(required = true)]
        names: Vec<String>,
        /// For quantity habits: how much to take off (default 1)
        #[arg(short = 'n', long)]
        amount: Option<u32>,
        #[command(flatten)]
        when: When,
    },
    /// Add a journal note to a habit without changing whether it's done
    Note {
        name: String,
        /// The note text
        #[arg(required = true, trailing_var_arg = true)]
        text: Vec<String>,
        #[command(flatten)]
        when: When,
    },
    /// Weekly review: what grew, what wilted, best days, and when you
    /// usually do each habit. Shows last week, or this week on Sundays.
    Review {
        /// Weeks back: 0 is this week, 1 last week
        #[arg(short, long)]
        ago: Option<u32>,
    },
    /// Show journal notes, newest first
    Journal {
        /// Only this habit
        name: Option<String>,
        /// How many days back to look
        #[arg(short, long, default_value_t = 30)]
        days: u32,
    },
    /// List habits with streaks and health
    List,
    /// One-line summary for a shell prompt
    Status {
        #[arg(short, long, value_enum, default_value_t = Format::Emoji)]
        format: Format,
    },
    /// Remove a habit
    Remove { name: String },
    /// Print where the garden is stored
    Path,
}

#[derive(clap::Args)]
struct When {
    /// Mark yesterday instead of today
    #[arg(short, long, conflicts_with = "date")]
    yesterday: bool,
    /// Mark a specific date (YYYY-MM-DD)
    #[arg(long)]
    date: Option<NaiveDate>,
}

impl When {
    fn date(&self, today: NaiveDate) -> NaiveDate {
        match (self.yesterday, self.date) {
            (true, _) => today - Duration::days(1),
            (_, Some(d)) => d,
            _ => today,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum Format {
    /// 🌱 2/5
    Emoji,
    /// garden 2/5
    Plain,
    /// {"done":2,"due":3,"total":5,...}
    Json,
}

fn main() {
    let cli = Cli::parse();
    let today = Local::now().date_naive();
    let result = match cli.command {
        None => storage::load().and_then(ui::run),
        Some(cmd) => run_command(cmd, today),
    };
    if let Err(e) = result {
        eprintln!("garden: {e:#}");
        std::process::exit(1);
    }
}

fn run_command(cmd: Command, today: NaiveDate) -> Result<()> {
    let mut garden = storage::load()?;
    match cmd {
        Command::Add {
            name,
            schedule,
            species,
            target,
            unit,
        } => {
            if name.trim().is_empty() {
                bail!("habit name can't be empty");
            }
            if garden
                .habits
                .iter()
                .any(|h| h.name.eq_ignore_ascii_case(name.trim()))
            {
                bail!("there is already a habit called '{}'", name.trim());
            }
            let species = species.unwrap_or_else(|| Species::for_name(&name));
            let (amount, parsed_unit) =
                model::parse_target(target.as_deref().unwrap_or("")).map_err(anyhow::Error::msg)?;
            let habit = Habit::new(&name, species, schedule, today)
                .with_target(amount, unit.or(parsed_unit));
            let goal = match (&habit.unit, habit.is_quantity()) {
                (Some(u), _) => format!(", {} {u} a day", habit.target),
                (None, true) => format!(", {} a day", habit.target),
                _ => String::new(),
            };
            println!(
                "Planted a {} for '{}' ({}{goal}).",
                habit.species, habit.name, habit.schedule
            );
            garden.habits.push(habit);
            storage::save(&garden)?;
        }
        Command::Water {
            names,
            amount,
            note,
            when,
        } => {
            let date = when.date(today);
            let action = Action::Add(amount.unwrap_or(1), note);
            mark(&mut garden, &names, date, today, action)?;
            storage::save(&garden)?;
        }
        Command::Unwater {
            names,
            amount,
            when,
        } => {
            let action = Action::Remove(amount.unwrap_or(1));
            mark(&mut garden, &names, when.date(today), today, action)?;
            storage::save(&garden)?;
        }
        Command::Note { name, text, when } => {
            let date = when.date(today);
            if date > today {
                bail!("can't write a note for a date in the future");
            }
            let i = garden.find(&name).map_err(anyhow::Error::msg)?;
            let text = text.join(" ");
            if text.trim().is_empty() {
                bail!("the note is empty");
            }
            let h = &mut garden.habits[i];
            h.add_note(date, &text);
            println!("Noted for '{}' on {}: {}", h.name, date, text.trim());
            storage::save(&garden)?;
        }
        Command::Review { ago } => {
            println!(
                "{}",
                insights::to_text(&insights::render(&garden, today, ago))
            );
        }
        Command::Journal { name, days } => {
            let only = match name {
                Some(n) => Some(garden.find(&n).map_err(anyhow::Error::msg)?),
                None => None,
            };
            print_journal(&garden, only, today, days);
        }
        Command::List => print_list(&garden, today),
        Command::Status { format } => println!("{}", prompt_status(&garden, today, format)),
        Command::Remove { name } => {
            let i = garden.find(&name).map_err(anyhow::Error::msg)?;
            let h = garden.habits.remove(i);
            storage::save(&garden)?;
            println!("Removed '{}'.", h.name);
        }
        Command::Path => println!("{}", storage::garden_path()?.display()),
    }
    Ok(())
}

enum Action {
    /// Mark done, or add this much to a quantity habit; with an optional note.
    Add(u32, Option<String>),
    /// Unmark, or take this much off a quantity habit.
    Remove(u32),
}

/// Local time now, to the minute.
pub(crate) fn now_time() -> chrono::NaiveTime {
    use chrono::Timelike;
    let t = Local::now().time();
    t.with_second(0)
        .and_then(|t| t.with_nanosecond(0))
        .unwrap_or(t)
}

fn mark(
    garden: &mut Garden,
    names: &[String],
    date: NaiveDate,
    today: NaiveDate,
    action: Action,
) -> Result<()> {
    if date > today {
        bail!("can't mark a date in the future");
    }
    // Resolve every name first so a typo changes nothing.
    let idx: Vec<usize> = names
        .iter()
        .map(|n| garden.find(n))
        .collect::<Result<_, _>>()
        .map_err(anyhow::Error::msg)?;
    let butterfly_before = creatures::visitors(garden, today).butterfly;
    let when = if date == today {
        String::new()
    } else {
        format!(" on {date}")
    };
    // Only live marks get a time of day; backfilled ones don't.
    let at = (date == today).then(now_time);
    for i in idx {
        let h = &mut garden.habits[i];
        let bugs_before = creatures::pests(&status(h, today));
        let was_done = h.done_on(date);
        if date < h.created {
            h.created = date; // backfilling before creation extends the history
        }
        let verb = match (&action, h.is_quantity()) {
            (Action::Add(n, _), true) => {
                h.add_amount(date, *n as i64, at);
                format!("Watered '{}' +{n}", h.name)
            }
            (Action::Remove(n), true) => {
                h.add_amount(date, -(*n as i64), at);
                format!("Took {n} off '{}'", h.name)
            }
            (Action::Add(..), false) if was_done => format!("Already watered '{}'", h.name),
            (Action::Add(..), false) => {
                h.set_amount(date, h.target, at);
                format!("Watered '{}'", h.name)
            }
            (Action::Remove(_), false) if !was_done => format!("'{}' wasn't watered", h.name),
            (Action::Remove(_), false) => {
                h.set_amount(date, 0, at);
                format!("Unwatered '{}'", h.name)
            }
        };
        if let Action::Add(_, Some(note)) = &action {
            h.add_note(date, note);
        }
        let s = status(h, today);
        let progress = if h.is_quantity() {
            let full = if h.done_on(date) && !was_done {
                " (target reached!)"
            } else {
                ""
            };
            format!(" → {}{full}", h.progress(date))
        } else {
            String::new()
        };
        println!(
            "{verb}{when}{progress} · {} {} streak · {}",
            s.streak,
            s.streak_unit,
            s.health.label()
        );
        if let Action::Add(_, Some(note)) = &action
            && !note.trim().is_empty()
        {
            println!("  Noted: {}", note.trim());
        }
        match (bugs_before, creatures::pests(&s)) {
            (0, 0) => {}
            (b, 0) => println!(
                "  Chased away {}.",
                if b == 1 { "a bug" } else { "the bugs" }
            ),
            (0, _) => println!("  A bug has moved in."),
            _ => {}
        }
    }
    if !butterfly_before && creatures::visitors(garden, today).butterfly {
        println!(
            "  {} Everything's done today. A butterfly visits your garden.",
            creatures::BUTTERFLY[0]
        );
    }
    Ok(())
}

fn print_journal(garden: &Garden, only: Option<usize>, today: NaiveDate, days: u32) {
    let lines = journal::lines(garden, only, today, days);
    if lines.is_empty() {
        println!(
            "No notes in the last {days} days. Add one: garden water read -m \"ran 5k, felt great\""
        );
    }
    for l in lines {
        println!("{l}");
    }
}

fn print_list(garden: &Garden, today: NaiveDate) {
    if garden.habits.is_empty() {
        println!("Your garden is empty. Plant something: garden add \"Read\" --schedule daily");
        return;
    }
    let w = garden
        .habits
        .iter()
        .map(|h| h.name.chars().count())
        .max()
        .unwrap_or(5)
        .max(5);
    println!(
        "{:<w$}  {:<9}  {:<14}  {:>7}  {:<9}  today",
        "habit", "species", "schedule", "streak", "health"
    );
    for h in &garden.habits {
        let s = status(h, today);
        let todays = if h.is_quantity() {
            h.progress(today)
        } else if h.done_on(today) {
            "done".into()
        } else if due_today(h, today) {
            "due".into()
        } else {
            "rest".into()
        };
        println!(
            "{:<w$}  {:<9}  {:<14}  {:>7}  {:<9}  {todays}",
            h.name,
            h.species.to_string(),
            h.schedule.to_string(),
            format!("{} {}", s.streak, s.streak_unit),
            s.health.label(),
        );
    }
}

fn prompt_status(garden: &Garden, today: NaiveDate, format: Format) -> String {
    let done = garden.habits.iter().filter(|h| h.done_on(today)).count();
    let due = garden.habits.iter().filter(|h| due_today(h, today)).count();
    let wilting = garden
        .habits
        .iter()
        .filter(|h| matches!(status(h, today).health, Health::Wilting | Health::Withered))
        .count();
    let total = done + due;
    match format {
        Format::Json => {
            format!(r#"{{"done":{done},"due":{due},"total":{total},"wilting":{wilting}}}"#)
        }
        _ if garden.habits.is_empty() => String::new(),
        Format::Plain => {
            let warn = if wilting > 0 {
                format!(" !{wilting}")
            } else {
                String::new()
            };
            format!("garden {done}/{total}{warn}")
        }
        Format::Emoji => {
            let icon = if due == 0 {
                "🌸"
            } else if wilting > 0 {
                "🥀"
            } else {
                "🌱"
            };
            format!("{icon} {done}/{total}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_status_counts_done_and_due() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap(); // Monday
        let mut g = Garden::default();
        g.habits
            .push(Habit::new("a", Species::Tree, Schedule::Daily, today));
        g.habits.push(Habit::new(
            "b",
            Species::Tree,
            "weekends".parse().unwrap(),
            today,
        ));
        g.habits
            .push(Habit::new("c", Species::Tree, Schedule::Daily, today));
        g.habits[0].toggle(today, None);
        assert_eq!(prompt_status(&g, today, Format::Plain), "garden 1/2");
        assert_eq!(prompt_status(&g, today, Format::Emoji), "🌱 1/2");
        g.habits[2].toggle(today, None);
        assert_eq!(prompt_status(&g, today, Format::Emoji), "🌸 2/2");
        assert_eq!(prompt_status(&Garden::default(), today, Format::Emoji), "");
    }
}
