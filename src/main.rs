mod art;
mod auto;
mod complete;
mod creatures;
mod growth;
mod insights;
mod journal;
mod lsystem;
mod model;
mod schedule;
mod storage;
mod ui;

use anyhow::{Result, bail};
use chrono::{Duration, Local, NaiveDate};
use clap::{CommandFactory, Parser, Subcommand, ValueEnum};
use clap_complete::{ArgValueCompleter, CompleteEnv};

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
        #[command(flatten)]
        git: GitArgs,
    },
    /// Make a habit water itself from git commits (or stop, with --off)
    Auto {
        #[arg(add = ArgValueCompleter::new(complete::habits))]
        name: String,
        #[command(flatten)]
        git: GitArgs,
        /// Stop auto-tracking (keeps everything already logged)
        #[arg(long, conflicts_with_all = ["git", "git_root", "author", "backfill"])]
        off: bool,
    },
    /// Water auto-tracked habits from your git commits now
    Sync {
        /// Only print when something changed
        #[arg(short, long)]
        quiet: bool,
    },
    /// Mark habits done, or add to a quantity habit (a name prefix is enough:
    /// `garden water read`)
    Water {
        #[arg(required = true, add = ArgValueCompleter::new(complete::habits))]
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
        #[arg(required = true, add = ArgValueCompleter::new(complete::habits))]
        names: Vec<String>,
        /// For quantity habits: how much to take off (default 1)
        #[arg(short = 'n', long)]
        amount: Option<u32>,
        #[command(flatten)]
        when: When,
    },
    /// Add a journal note to a habit without changing whether it's done
    Note {
        #[arg(add = ArgValueCompleter::new(complete::habits))]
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
        #[arg(add = ArgValueCompleter::new(complete::habits))]
        name: Option<String>,
        /// How many days back to look
        #[arg(short, long, default_value_t = 30)]
        days: u32,
    },
    /// Change a habit: name, schedule, target, unit or species. History is
    /// kept; a new target keeps each past day done or not done.
    Edit {
        #[arg(add = ArgValueCompleter::new(complete::habits))]
        name: String,
        /// New name
        #[arg(long)]
        rename: Option<String>,
        /// New schedule: daily, weekdays, mon,wed,fri, 3/week, ...
        #[arg(short, long)]
        schedule: Option<Schedule>,
        /// New daily target ("8 glasses"), or "none" for a yes/no habit
        #[arg(short, long)]
        target: Option<String>,
        /// New unit for the amount
        #[arg(short, long)]
        unit: Option<String>,
        /// New species
        #[arg(long)]
        species: Option<Species>,
    },
    /// Take a break: paused days count as rest days, so nothing wilts and
    /// streaks survive. With no names, pauses the whole garden (vacation).
    Pause {
        #[arg(add = ArgValueCompleter::new(complete::habits))]
        names: Vec<String>,
        /// Last day of the break (YYYY-MM-DD); default: until you resume
        #[arg(long, conflicts_with = "days")]
        until: Option<NaiveDate>,
        /// Length of the break in days, starting today
        #[arg(long = "for", value_name = "DAYS")]
        days: Option<u32>,
        /// First day of the break (default today)
        #[arg(long)]
        from: Option<NaiveDate>,
    },
    /// End a break from today. With no names, resumes the whole garden.
    Resume {
        #[arg(add = ArgValueCompleter::new(complete::habits))]
        names: Vec<String>,
    },
    /// Put a habit away: it leaves the garden but keeps its history
    Archive {
        #[arg(add = ArgValueCompleter::new(complete::habits))]
        name: String,
    },
    /// Bring an archived habit back
    Unarchive {
        #[arg(add = ArgValueCompleter::new(complete::archived))]
        name: String,
    },
    /// Move a habit to another position in the garden (1 is first)
    Move {
        #[arg(add = ArgValueCompleter::new(complete::habits))]
        name: String,
        position: usize,
    },
    /// List habits with streaks and health
    List {
        /// List archived habits instead
        #[arg(long)]
        archived: bool,
    },
    /// One-line summary for a shell prompt
    Status {
        #[arg(short, long, value_enum, default_value_t = Format::Emoji)]
        format: Format,
        /// Sync auto-tracked habits first (runs git, so it is slower)
        #[arg(long)]
        sync: bool,
    },
    /// Remove a habit
    Remove {
        #[arg(add = ArgValueCompleter::new(complete::any_habit))]
        name: String,
    },
    /// Print where the garden is stored
    Path,
    /// Print a shell's completion script: bash, zsh, fish, elvish or
    /// powershell. See the README for where to put it.
    Completions {
        #[arg(value_parser = ["bash", "zsh", "fish", "elvish", "powershell"])]
        shell: String,
    },
}

/// Options for auto-tracking a habit from git commits.
#[derive(clap::Args)]
struct GitArgs {
    /// Water this habit on days you commit to this repository (repeatable)
    #[arg(long = "git", value_name = "REPO")]
    git: Vec<String>,
    /// Scan this folder's subfolders for repositories at every sync, e.g.
    /// ~/code (repeatable)
    #[arg(long, value_name = "DIR")]
    git_root: Vec<String>,
    /// Only count commits by this author (default: each repo's user.email)
    #[arg(long)]
    author: Option<String>,
    /// Also water from the last N days of commits
    #[arg(long, value_name = "DAYS")]
    backfill: Option<u32>,
}

impl GitArgs {
    fn is_set(&self) -> bool {
        !self.git.is_empty() || !self.git_root.is_empty()
    }

    /// Check the paths and build the source.
    fn source(&self) -> Result<model::Source> {
        let mut repos = Vec::new();
        for g in &self.git {
            let p = auto::expand(g);
            if !auto::is_repo(&p) {
                bail!("{} is not a git repository", p.display());
            }
            repos.push(p);
        }
        let mut roots = Vec::new();
        for r in &self.git_root {
            let p = auto::expand(r);
            if !p.is_dir() {
                bail!("{} is not a folder", p.display());
            }
            roots.push(p);
        }
        Ok(model::Source::GitCommits {
            repos,
            roots,
            author: self.author.clone(),
        })
    }

    /// Attach the source to `habit`, moving its start back for a backfill.
    fn attach(&self, habit: &mut Habit, today: NaiveDate) -> Result<()> {
        habit.auto = Some(model::Auto {
            source: self.source()?,
            last_sync: None,
        });
        if let Some(days) = self.backfill {
            habit.created = habit.created.min(today - Duration::days(days as i64));
        }
        Ok(())
    }
}

/// Sync auto-tracked habits and report, optionally only on the habit named
/// `only`. Returns whether anything changed.
fn sync_and_report(garden: &mut Garden, today: NaiveDate, quiet: bool, only: Option<&str>) -> bool {
    let reports = auto::sync(garden, today);
    for r in reports.iter().filter(|r| only.is_none_or(|n| n == r.habit)) {
        for w in &r.warnings {
            eprintln!("garden: warning: {w}");
        }
        let days = r.newly_done.len();
        if days > 0 {
            let list: Vec<String> = r
                .newly_done
                .iter()
                .map(|d| d.format("%a %-d %b").to_string())
                .collect();
            println!(
                "Synced '{}' from git: watered {} day{} ({}).",
                r.habit,
                days,
                if days == 1 { "" } else { "s" },
                list.join(", ")
            );
        } else if !quiet {
            println!(
                "Synced '{}' from git: {} commit{} in {} repo{}, nothing new to water.",
                r.habit,
                r.commits,
                if r.commits == 1 { "" } else { "s" },
                r.repos,
                if r.repos == 1 { "" } else { "s" }
            );
        }
    }
    if reports.is_empty() && !quiet {
        println!("No auto-tracked habits. Try: garden auto code --git ~/code/my-project");
    }
    // last_sync moves even when nothing was watered, so always save.
    !reports.is_empty()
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
    // Answer the completion script if it is the one calling.
    CompleteEnv::with_factory(Cli::command)
        .var(complete::VAR)
        .complete();
    let cli = Cli::parse();
    let today = Local::now().date_naive();
    let result = match cli.command {
        None => storage::load().and_then(ui::run),
        Some(Command::Completions { shell }) => complete::print_script(&shell),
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
            git,
        } => {
            if name.trim().is_empty() {
                bail!("habit name can't be empty");
            }
            if garden.name_taken(&name) {
                bail!("there is already a habit called '{}'", name.trim());
            }
            let species = species.unwrap_or_else(|| Species::for_name(&name));
            let (amount, parsed_unit) =
                model::parse_target(target.as_deref().unwrap_or("")).map_err(anyhow::Error::msg)?;
            let mut habit = Habit::new(&name, species, schedule, today)
                .with_target(amount, unit.or(parsed_unit));
            if git.is_set() {
                git.attach(&mut habit, today)?;
            }
            let goal = habit.goal().map(|g| format!(", {g}")).unwrap_or_default();
            println!(
                "Planted a {} for '{}' ({}{goal}).",
                habit.species, habit.name, habit.schedule
            );
            let auto_source = habit.auto.as_ref().map(|a| auto::describe(&a.source));
            let name = habit.name.clone();
            garden.habits.push(habit);
            if let Some(src) = auto_source {
                println!("It waters itself from {src}.");
                sync_and_report(&mut garden, today, false, Some(&name));
            }
            storage::save(&garden)?;
        }
        Command::Auto { name, git, off } => {
            let i = garden.find(&name).map_err(anyhow::Error::msg)?;
            let h = &mut garden.habits[i];
            if off {
                if h.auto.take().is_some() {
                    println!("'{}' is no longer auto-tracked. Its history stays.", h.name);
                } else {
                    println!("'{}' wasn't auto-tracked.", h.name);
                }
            } else {
                if !git.is_set() {
                    bail!("say where to look: --git <repo> or --git-root <folder>");
                }
                git.attach(h, today)?;
                let src = auto::describe(&h.auto.as_ref().unwrap().source);
                let name = h.name.clone();
                println!("'{name}' now waters itself from {src}.");
                sync_and_report(&mut garden, today, false, Some(&name));
            }
            storage::save(&garden)?;
        }
        Command::Sync { quiet } => {
            if sync_and_report(&mut garden, today, quiet, None) {
                storage::save(&garden)?;
            }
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
            if sync_and_report(&mut garden, today, true, None) {
                storage::save(&garden)?;
            }
            println!(
                "{}",
                insights::to_text(&insights::render(&garden, today, ago))
            );
        }
        Command::Journal { name, days } => {
            if sync_and_report(&mut garden, today, true, None) {
                storage::save(&garden)?;
            }
            let only = match name {
                Some(n) => Some(garden.find(&n).map_err(anyhow::Error::msg)?),
                None => None,
            };
            print_journal(&garden, only, today, days);
        }
        Command::Edit {
            name,
            rename,
            schedule,
            target,
            unit,
            species,
        } => {
            let i = garden.find(&name).map_err(anyhow::Error::msg)?;
            let old_name = garden.habits[i].name.clone();
            let mut changes = Vec::new();
            if let Some(new) = rename {
                let new = new.trim().to_string();
                if new.is_empty() {
                    bail!("habit name can't be empty");
                }
                if !new.eq_ignore_ascii_case(&garden.habits[i].name) && garden.name_taken(&new) {
                    bail!("there is already a habit called '{new}'");
                }
                changes.push(format!("renamed to '{new}'"));
                garden.habits[i].name = new;
            }
            let h = &mut garden.habits[i];
            if let Some(sched) = schedule {
                changes.push(format!("schedule {sched}"));
                h.schedule = sched;
            }
            if let Some(sp) = species {
                changes.push(format!("now a {sp}"));
                h.species = sp;
            }
            match (target, unit) {
                (Some(t), unit) => {
                    let (n, parsed) = model::parse_target(&t).map_err(anyhow::Error::msg)?;
                    let clear = t.trim().eq_ignore_ascii_case("none");
                    let unit = if clear {
                        None
                    } else {
                        unit.or(parsed).or(h.unit.clone())
                    };
                    h.retarget(n, unit);
                    changes.push(h.goal().unwrap_or_else(|| "a yes/no habit".into()));
                }
                (None, Some(u)) => {
                    let u = (!u.trim().eq_ignore_ascii_case("none")).then_some(u);
                    h.retarget(h.target, u);
                    changes.push(match &h.unit {
                        Some(u) => format!("counted in {u}"),
                        None => "no unit".into(),
                    });
                }
                (None, None) => {}
            }
            if changes.is_empty() {
                bail!("nothing to change: try --rename, --schedule, --target, --unit or --species");
            }
            println!("Edited '{old_name}': {}.", changes.join(", "));
            storage::save(&garden)?;
        }
        Command::Pause {
            names,
            until,
            days,
            from,
        } => {
            let from = from.unwrap_or(today);
            let until = until.or(days.map(|n| from + Duration::days(n.max(1) as i64 - 1)));
            if until.is_some_and(|u| u < from) {
                bail!("the break would end before it starts");
            }
            let idx = resolve_or_all(&garden, &names)?;
            let span = match until {
                Some(u) => format!("through {}", u.format("%a %-d %b")),
                None => "until you resume".into(),
            };
            for i in idx {
                let h = &mut garden.habits[i];
                h.pause(from, until);
                println!(
                    "Paused '{}' from {} {span}.",
                    h.name,
                    from.format("%a %-d %b")
                );
            }
            storage::save(&garden)?;
        }
        Command::Resume { names } => {
            let idx = resolve_or_all(&garden, &names)?;
            for i in idx {
                let h = &mut garden.habits[i];
                if h.end_pauses(today) {
                    println!("Resumed '{}' from today.", h.name);
                } else if !names.is_empty() {
                    println!("'{}' wasn't paused.", h.name);
                }
            }
            storage::save(&garden)?;
        }
        Command::Archive { name } => {
            let i = garden.find(&name).map_err(anyhow::Error::msg)?;
            let h = garden.habits.remove(i);
            println!(
                "Archived '{}' with its history. Bring it back with: garden unarchive \"{}\"",
                h.name, h.name
            );
            garden.archived.push(h);
            storage::save(&garden)?;
        }
        Command::Unarchive { name } => {
            let i = garden.find_archived(&name).map_err(anyhow::Error::msg)?;
            let h = garden.archived.remove(i);
            println!("'{}' is back in the garden.", h.name);
            garden.habits.push(h);
            storage::save(&garden)?;
        }
        Command::Move { name, position } => {
            let i = garden.find(&name).map_err(anyhow::Error::msg)?;
            let to = position.clamp(1, garden.habits.len()) - 1;
            let h = garden.habits.remove(i);
            println!("Moved '{}' to position {}.", h.name, to + 1);
            garden.habits.insert(to, h);
            storage::save(&garden)?;
        }
        Command::List { archived: true } => print_archived(&garden),
        Command::List { archived: false } => {
            if sync_and_report(&mut garden, today, true, None) {
                storage::save(&garden)?;
            }
            print_list(&garden, today);
        }
        Command::Status { format, sync } => {
            // Silent: anything else on stdout would end up in the prompt.
            if sync && !auto::sync(&mut garden, today).is_empty() {
                storage::save(&garden)?;
            }
            println!("{}", prompt_status(&garden, today, format));
        }
        Command::Remove { name } => {
            // Active habits first, then archived ones.
            let h = match garden.find(&name) {
                Ok(i) => garden.habits.remove(i),
                Err(e) => match garden.find_archived(&name) {
                    Ok(i) => garden.archived.remove(i),
                    Err(_) => bail!(e),
                },
            };
            storage::save(&garden)?;
            println!("Removed '{}'.", h.name);
        }
        Command::Path => println!("{}", storage::garden_path()?.display()),
        // Handled in main, without loading the garden.
        Command::Completions { .. } => {}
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

/// Indices for the named habits, or every habit when no names are given.
fn resolve_or_all(garden: &Garden, names: &[String]) -> Result<Vec<usize>> {
    if names.is_empty() {
        return Ok((0..garden.habits.len()).collect());
    }
    names
        .iter()
        .map(|n| garden.find(n))
        .collect::<Result<_, _>>()
        .map_err(anyhow::Error::msg)
}

fn print_archived(garden: &Garden) {
    if garden.archived.is_empty() {
        println!("Nothing archived.");
        return;
    }
    for h in &garden.archived {
        let last = h.done_days().last();
        println!(
            "{}  ·  {}  ·  {} days done{}",
            h.name,
            h.species,
            h.done_days().count(),
            last.map(|d| format!(", last {}", d.format("%-d %b %Y")))
                .unwrap_or_default()
        );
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
        let todays = if let Some(p) = h.pause_on(today) {
            match p.until {
                Some(u) => format!("paused until {}", u.format("%a %-d %b")),
                None => "paused".into(),
            }
        } else if h.is_quantity() {
            h.progress(today)
        } else if h.done_on(today) {
            "done".into()
        } else if due_today(h, today) {
            "due".into()
        } else {
            "rest".into()
        };
        let auto = if h.auto.is_some() { "  (git)" } else { "" };
        println!(
            "{:<w$}  {:<9}  {:<14}  {:>7}  {:<9}  {todays}{auto}",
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
