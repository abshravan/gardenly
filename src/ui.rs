//! The ratatui garden view.

use std::time::{Duration as StdDuration, Instant};

use anyhow::Result;
use chrono::{Datelike, Duration, Local, NaiveDate, Timelike};
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Margin, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::symbols::Marker;
use ratatui::text::{Line, Span};
use ratatui::widgets::canvas::{Canvas, Line as CanvasLine, Points};
use ratatui::widgets::{Block, BorderType, Borders, Clear, LineGauge, Paragraph};
use ratatui::{DefaultTerminal, Frame};

use crate::art;
use crate::auto;
use crate::creatures::{self, Visitors};
use crate::growth::{self, Health, Weather};
use crate::insights::{self, Tone};
use crate::journal;
use crate::lsystem;
use crate::model::{self, Garden, Habit, Species};
use crate::schedule::Schedule;
use crate::storage;

const CELL_W: u16 = 16;
/// Plant cells: border, an air row for creatures, the plant, soil, name,
/// streak, border.
const CELL_H: u16 = 6 + PLANT_ROWS;
/// Rows of the cell the plant itself grows in.
const PLANT_ROWS: u16 = 6;

/// How plants are drawn.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PlantStyle {
    /// Procedural L-system plants in braille: every plant unique.
    LSystem,
    /// Hand-drawn ASCII art, for terminals or fonts without braille.
    Ascii,
}

impl PlantStyle {
    /// GARDEN_PLANTS=ascii picks the ASCII plants.
    fn from_env() -> PlantStyle {
        match std::env::var("GARDEN_PLANTS") {
            Ok(v) if v.eq_ignore_ascii_case("ascii") => PlantStyle::Ascii,
            _ => PlantStyle::LSystem,
        }
    }
}
/// How often auto-tracked habits re-read git while the garden is open.
const SYNC_EVERY: StdDuration = StdDuration::from_secs(5 * 60);
/// Animation frame length.
const FRAME: StdDuration = StdDuration::from_millis(200);

enum Mode {
    Normal,
    AddName(String),
    AddSchedule {
        name: String,
        input: String,
    },
    AddTarget {
        name: String,
        schedule: Schedule,
        input: String,
    },
    Note(String),
    Journal {
        scroll: u16,
    },
    Review {
        /// Weeks back: 0 is this week.
        ago: u32,
        scroll: u16,
    },
    ConfirmDelete,
    Help,
}

/// What a keypress did to a text field.
enum Edit {
    Typing,
    Submit(String),
    Cancel,
}

fn edit_text(input: &mut String, code: KeyCode) -> Edit {
    match code {
        KeyCode::Esc => return Edit::Cancel,
        KeyCode::Enter => return Edit::Submit(input.trim().to_string()),
        KeyCode::Backspace => {
            input.pop();
        }
        KeyCode::Char(c) => input.push(c),
        _ => {}
    }
    Edit::Typing
}

struct App {
    garden: Garden,
    selected: usize,
    mode: Mode,
    message: Option<String>,
    columns: usize,
    quit: bool,
    started: Instant,
    last_sync: Option<Instant>,
    plant_style: PlantStyle,
    /// Days back from today that watering and notes apply to.
    back: i64,
    /// The habit the add form is editing, if it is editing one.
    editing: Option<usize>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
}

/// The garden before a change, to go back to.
struct Snapshot {
    garden: Garden,
    selected: usize,
    /// What the change was, as its message said.
    what: String,
}

impl App {
    /// The day being viewed.
    fn day(&self, today: NaiveDate) -> NaiveDate {
        today - Duration::days(self.back)
    }

    /// Animation frame counter.
    fn tick(&self) -> u64 {
        (self.started.elapsed().as_millis() / FRAME.as_millis()) as u64
    }
}

pub fn run(garden: Garden) -> Result<()> {
    let mut terminal = ratatui::init();
    let result = event_loop(&mut terminal, garden);
    ratatui::restore();
    result
}

fn event_loop(terminal: &mut DefaultTerminal, garden: Garden) -> Result<()> {
    let mut app = App {
        garden,
        selected: 0,
        mode: Mode::Normal,
        message: None,
        columns: 1,
        quit: false,
        started: Instant::now(),
        last_sync: None,
        plant_style: PlantStyle::from_env(),
        back: 0,
        editing: None,
        undo: Vec::new(),
        redo: Vec::new(),
    };
    while !app.quit {
        if app.last_sync.is_none_or(|t| t.elapsed() >= SYNC_EVERY) {
            sync(&mut app)?;
        }
        terminal.draw(|f| draw(f, &mut app))?;
        // Wake up every frame to animate creatures and keep the clock current.
        if event::poll(FRAME)?
            && let Event::Key(key) = event::read()?
            && key.kind == KeyEventKind::Press
        {
            handle_key(&mut app, key)?;
        }
    }
    Ok(())
}

/// Water auto-tracked habits from git; say so in the footer if it did.
fn sync(app: &mut App) -> Result<()> {
    app.last_sync = Some(Instant::now());
    let reports = auto::sync(&mut app.garden, today());
    if reports.is_empty() {
        return Ok(());
    }
    let watered: Vec<String> = reports
        .iter()
        .filter(|r| !r.newly_done.is_empty())
        .map(|r| format!("{} ({})", r.habit, r.newly_done.len()))
        .collect();
    if !watered.is_empty() {
        app.message = Some(format!("Watered from git: {}.", watered.join(", ")));
    } else if let Some(w) = reports.iter().flat_map(|r| &r.warnings).next() {
        app.message = Some(format!("git: {w}"));
    }
    storage::save(&app.garden)
}

fn today() -> NaiveDate {
    Local::now().date_naive()
}

/// Furthest back the day cursor goes.
const MAX_BACK: i64 = 366;
/// Undo steps kept.
const UNDO_DEPTH: usize = 100;

fn handle_key(app: &mut App, key: KeyEvent) -> Result<()> {
    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
        app.quit = true;
        return Ok(());
    }
    let n = app.garden.habits.len();
    let today = today();
    let day = app.day(today);
    // Times are only recorded for things done today.
    let at = (day == today).then(crate::now_time);
    let before = app.garden.clone();
    let selected_before = app.selected;
    // `changed`: an undoable edit to save; `store`: save without an undo step.
    let (mut changed, mut store) = (false, false);
    match &mut app.mode {
        Mode::Normal => {
            app.message = None;
            match key.code {
                KeyCode::Char('q') | KeyCode::Esc => app.quit = true,
                KeyCode::Char('?') => app.mode = Mode::Help,
                KeyCode::Left | KeyCode::Char('h') => app.selected = app.selected.saturating_sub(1),
                KeyCode::Right | KeyCode::Char('l') if n > 0 => {
                    app.selected = (app.selected + 1).min(n - 1)
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    app.selected = app.selected.saturating_sub(app.columns)
                }
                KeyCode::Down | KeyCode::Char('j') if n > 0 => {
                    app.selected = (app.selected + app.columns).min(n - 1)
                }
                KeyCode::Char('[') => {
                    app.back = (app.back + 1).min(MAX_BACK);
                    app.message = Some(viewing(app.day(today), today));
                }
                KeyCode::Char(']') => {
                    app.back = (app.back - 1).max(0);
                    app.message = Some(viewing(app.day(today), today));
                }
                KeyCode::Char('t') => {
                    app.back = 0;
                    app.message = Some(viewing(today, today));
                }
                KeyCode::Char(' ') | KeyCode::Enter if n > 0 => {
                    let h = &mut app.garden.habits[app.selected];
                    if let Some(m) = not_yet_planted(h, day) {
                        app.message = Some(m);
                    } else {
                        let when = on_day(day, today);
                        app.message = Some(if h.is_quantity() {
                            let was_done = h.done_on(day);
                            h.add_amount(day, 1, at);
                            let full = if h.done_on(day) && !was_done {
                                " Target reached!"
                            } else {
                                ""
                            };
                            format!("{}: {}{when}.{full}", h.name, h.progress(day))
                        } else if h.toggle(day, at) {
                            format!("Watered {}{when}.", h.name)
                        } else {
                            format!("Unwatered {}{when}.", h.name)
                        });
                        changed = true;
                    }
                }
                KeyCode::Char('-') | KeyCode::Backspace if n > 0 => {
                    let h = &mut app.garden.habits[app.selected];
                    if h.amount_on(day) > 0 {
                        if h.is_quantity() {
                            h.add_amount(day, -1, None);
                        } else {
                            h.set_amount(day, 0, None);
                        }
                        let when = on_day(day, today);
                        app.message = Some(format!("{}: {}{when}.", h.name, h.progress(day)));
                        changed = true;
                    }
                }
                KeyCode::Char('n') if n > 0 => {
                    match not_yet_planted(&app.garden.habits[app.selected], day) {
                        Some(m) => app.message = Some(m),
                        None => app.mode = Mode::Note(String::new()),
                    }
                }
                KeyCode::Char('v') if n > 0 => app.mode = Mode::Journal { scroll: 0 },
                KeyCode::Char('p') => {
                    app.plant_style = match app.plant_style {
                        PlantStyle::LSystem => PlantStyle::Ascii,
                        PlantStyle::Ascii => PlantStyle::LSystem,
                    };
                    app.message = Some(match app.plant_style {
                        PlantStyle::LSystem => "Procedural plants.".into(),
                        PlantStyle::Ascii => "ASCII plants.".into(),
                    });
                }
                KeyCode::Char('r') => {
                    let this = crate::schedule::week_start(today);
                    let ago = (this - insights::review_monday(today, None)).num_weeks() as u32;
                    app.mode = Mode::Review { ago, scroll: 0 };
                }
                KeyCode::Char('a') => {
                    app.editing = None;
                    app.mode = Mode::AddName(String::new());
                }
                KeyCode::Char('e') if n > 0 => {
                    app.editing = Some(app.selected);
                    app.mode = Mode::AddName(app.garden.habits[app.selected].name.clone());
                }
                KeyCode::Char('s') if n > 0 => {
                    let h = &mut app.garden.habits[app.selected];
                    let i = Species::ALL
                        .iter()
                        .position(|s| *s == h.species)
                        .unwrap_or(0);
                    h.species = Species::ALL[(i + 1) % Species::ALL.len()];
                    app.message = Some(format!("{} is now a {}.", h.name, h.species));
                    changed = true;
                }
                KeyCode::Char('z') if n > 0 => {
                    let h = &mut app.garden.habits[app.selected];
                    app.message = Some(toggle_pause(h, today));
                    changed = true;
                }
                KeyCode::Char('Z') if n > 0 => {
                    let habits = &mut app.garden.habits;
                    if habits.iter().all(|h| h.paused_on(today)) {
                        habits.iter_mut().for_each(|h| {
                            h.end_pauses(today);
                        });
                        app.message =
                            Some("Welcome back! The whole garden is growing again.".into());
                    } else {
                        habits
                            .iter_mut()
                            .filter(|h| !h.paused_on(today))
                            .for_each(|h| h.pause(today, None));
                        app.message =
                            Some("The whole garden is resting. Z again when you're back.".into());
                    }
                    changed = true;
                }
                KeyCode::Char('<') | KeyCode::Char(',') if app.selected > 0 && n > 0 => {
                    app.garden.habits.swap(app.selected, app.selected - 1);
                    app.selected -= 1;
                    app.message = Some(format!(
                        "Moved {} left.",
                        app.garden.habits[app.selected].name
                    ));
                    changed = true;
                }
                KeyCode::Char('>') | KeyCode::Char('.') if app.selected + 1 < n => {
                    app.garden.habits.swap(app.selected, app.selected + 1);
                    app.selected += 1;
                    app.message = Some(format!(
                        "Moved {} right.",
                        app.garden.habits[app.selected].name
                    ));
                    changed = true;
                }
                KeyCode::Char('A') if n > 0 => {
                    let h = app.garden.habits.remove(app.selected);
                    app.message = Some(format!(
                        "Archived {} with its history (u to undo, or garden unarchive).",
                        h.name
                    ));
                    app.garden.archived.push(h);
                    changed = true;
                }
                KeyCode::Char('d') if n > 0 => app.mode = Mode::ConfirmDelete,
                KeyCode::Char('u') => match app.undo.pop() {
                    Some(s) => {
                        app.message = Some(format!("Undone: {}.", s.what));
                        let now = Snapshot {
                            garden: std::mem::replace(&mut app.garden, s.garden),
                            selected: app.selected,
                            what: s.what,
                        };
                        app.redo.push(now);
                        app.selected = s.selected;
                        store = true;
                    }
                    None => app.message = Some("Nothing to undo.".into()),
                },
                KeyCode::Char('U') => match app.redo.pop() {
                    Some(s) => {
                        app.message = Some(format!("Redone: {}.", s.what));
                        let now = Snapshot {
                            garden: std::mem::replace(&mut app.garden, s.garden),
                            selected: app.selected,
                            what: s.what,
                        };
                        app.undo.push(now);
                        app.selected = s.selected;
                        store = true;
                    }
                    None => app.message = Some("Nothing to redo.".into()),
                },
                _ => {}
            }
        }
        Mode::Help => app.mode = Mode::Normal,
        Mode::ConfirmDelete => {
            if key.code == KeyCode::Char('y') {
                let h = app.garden.habits.remove(app.selected);
                app.message = Some(format!("Removed {} (u to undo).", h.name));
                changed = true;
            }
            app.mode = Mode::Normal;
        }
        Mode::Review { ago, scroll } => match key.code {
            KeyCode::Left | KeyCode::Char('h') => {
                *ago += 1;
                *scroll = 0;
            }
            KeyCode::Right | KeyCode::Char('l') => {
                *ago = ago.saturating_sub(1);
                *scroll = 0;
            }
            KeyCode::Up | KeyCode::Char('k') => *scroll = scroll.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => *scroll = scroll.saturating_add(1),
            _ => app.mode = Mode::Normal,
        },
        Mode::Journal { scroll } => match key.code {
            KeyCode::Up | KeyCode::Char('k') => *scroll = scroll.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => *scroll = scroll.saturating_add(1),
            KeyCode::PageUp => *scroll = scroll.saturating_sub(10),
            KeyCode::PageDown => *scroll = scroll.saturating_add(10),
            _ => app.mode = Mode::Normal,
        },
        Mode::Note(input) => match edit_text(input, key.code) {
            Edit::Typing => {}
            Edit::Cancel => app.mode = Mode::Normal,
            Edit::Submit(text) => {
                if !text.is_empty() {
                    let h = &mut app.garden.habits[app.selected];
                    h.add_note(day, &text);
                    let when = on_day(day, today);
                    app.message = Some(format!("Noted for {}{when}: {text}", h.name));
                    changed = true;
                }
                app.mode = Mode::Normal;
            }
        },
        Mode::AddName(input) => match edit_text(input, key.code) {
            Edit::Typing => {}
            Edit::Cancel => app.mode = Mode::Normal,
            Edit::Submit(name) if name.is_empty() => app.mode = Mode::Normal,
            Edit::Submit(name) => {
                let editing = app.editing.map(|i| &app.garden.habits[i]);
                let same = editing.is_some_and(|h| h.name.eq_ignore_ascii_case(&name));
                if !same && app.garden.name_taken(&name) {
                    app.message = Some(format!("There is already a habit called '{name}'."));
                } else {
                    app.message = None;
                    app.mode = Mode::AddSchedule {
                        name,
                        input: editing.map(|h| h.schedule.to_string()).unwrap_or_default(),
                    };
                }
            }
        },
        Mode::AddSchedule { name, input } => match edit_text(input, key.code) {
            Edit::Typing => {}
            Edit::Cancel => app.mode = Mode::Normal,
            Edit::Submit(text) => {
                let text = if text.is_empty() {
                    "daily".into()
                } else {
                    text
                };
                match text.parse::<Schedule>() {
                    Ok(schedule) => {
                        let editing = app.editing.map(|i| &app.garden.habits[i]);
                        app.message = None;
                        app.mode = Mode::AddTarget {
                            name: std::mem::take(name),
                            schedule,
                            input: editing.map(target_text).unwrap_or_default(),
                        };
                    }
                    Err(e) => app.message = Some(e),
                }
            }
        },
        Mode::AddTarget {
            name,
            schedule,
            input,
        } => match edit_text(input, key.code) {
            Edit::Typing => {}
            Edit::Cancel => app.mode = Mode::Normal,
            Edit::Submit(text) => match model::parse_target(&text) {
                Ok((target, unit)) => {
                    if let Some(i) = app.editing.take() {
                        let h = &mut app.garden.habits[i];
                        h.name = std::mem::take(name);
                        h.schedule = schedule.clone();
                        h.retarget(target, unit);
                        app.message = Some(format!("Updated {}.", h.name));
                        app.selected = i;
                    } else {
                        let habit =
                            Habit::new(name, Species::for_name(name), schedule.clone(), today)
                                .with_target(target, unit);
                        app.message =
                            Some(format!("Planted a {} for {}.", habit.species, habit.name));
                        app.garden.habits.push(habit);
                        app.selected = app.garden.habits.len() - 1;
                    }
                    app.mode = Mode::Normal;
                    changed = true;
                }
                Err(e) => app.message = Some(e),
            },
        },
    }
    app.selected = app.selected.min(app.garden.habits.len().saturating_sub(1));
    if changed {
        app.redo.clear();
        app.undo.push(Snapshot {
            garden: before,
            selected: selected_before,
            // "Removed x (u to undo)." is remembered as "Removed x".
            what: app.message.as_deref().map_or("a change".into(), |m| {
                m.split(" (")
                    .next()
                    .unwrap_or(m)
                    .trim_end_matches('.')
                    .to_string()
            }),
        });
        if app.undo.len() > UNDO_DEPTH {
            app.undo.remove(0);
        }
    }
    if changed || store {
        storage::save(&app.garden)?;
    }
    Ok(())
}

/// Pause the habit from today, or resume it if it is resting.
fn toggle_pause(h: &mut Habit, today: NaiveDate) -> String {
    if h.paused_on(today) {
        h.end_pauses(today);
        format!("{} is growing again.", h.name)
    } else {
        h.pause(today, None);
        format!(
            "{} is resting: no streaks lost while it's paused. z again to resume.",
            h.name
        )
    }
}

/// The target as the edit form shows it: "8 glasses", or empty for yes/no.
fn target_text(h: &Habit) -> String {
    match (&h.unit, h.is_quantity()) {
        (Some(u), _) => format!("{} {u}", h.target),
        (None, true) => h.target.to_string(),
        _ => String::new(),
    }
}

/// A refusal when `day` is before the habit was planted.
fn not_yet_planted(h: &Habit, day: NaiveDate) -> Option<String> {
    (day < h.created).then(|| {
        format!(
            "{} wasn't planted yet: it started on {}.",
            h.name,
            h.created.format("%a %-d %b")
        )
    })
}

/// " on Fri 4 Dec" for a past day, nothing for today.
fn on_day(day: NaiveDate, today: NaiveDate) -> String {
    if day == today {
        String::new()
    } else {
        format!(" on {}", day.format("%a %-d %b"))
    }
}

/// "Viewing Fri 4 Dec (3 days ago)", or back to today.
fn viewing(day: NaiveDate, today: NaiveDate) -> String {
    match (today - day).num_days() {
        0 => "Back to today.".into(),
        1 => format!(
            "Viewing yesterday, {}. t for today.",
            day.format("%a %-d %b")
        ),
        n => format!(
            "Viewing {} ({n} days ago). t for today.",
            day.format("%a %-d %b")
        ),
    }
}

fn draw(f: &mut Frame, app: &mut App) {
    let today = today();
    let [sky, garden, details, footer] = Layout::vertical([
        Constraint::Length(6),
        Constraint::Min(CELL_H),
        Constraint::Length(8),
        Constraint::Length(1),
    ])
    .areas(f.area());
    draw_sky(f, sky, &app.garden, today);
    draw_garden(f, garden, app, today);
    draw_details(f, details, app, today);
    draw_footer(f, footer, app);
    if let Mode::Journal { scroll } = app.mode {
        let area = garden.union(details).inner(Margin::new(4, 1));
        draw_journal(f, area, app, today, scroll);
    }
    if let Mode::Review { ago, scroll } = app.mode {
        let area = sky.union(details);
        draw_review(f, area, app, today, ago, scroll);
    }
    if let Mode::Help = app.mode {
        draw_help(f, f.area());
    }
}

/// Every key, grouped.
const HELP: &[(&str, &[(&str, &str)])] = &[
    (
        "tending",
        &[
            ("space / enter", "water (+1 for an amount)"),
            ("- / backspace", "unwater (-1)"),
            ("n", "note on the day"),
            ("[  ]", "previous / next day"),
            ("t", "back to today"),
            ("u  U", "undo / redo"),
        ],
    ),
    (
        "the garden",
        &[
            ("arrows / hjkl", "choose a plant"),
            ("a", "plant a new habit"),
            ("e", "edit name, schedule, target"),
            ("s", "change species"),
            ("<  >", "move left / right"),
            ("z", "pause or resume this habit"),
            ("Z", "pause or resume everything"),
            ("A", "archive (keeps history)"),
            ("d", "delete"),
        ],
    ),
    (
        "looking back",
        &[
            ("v", "journal of notes"),
            ("r", "weekly review"),
            ("p", "procedural / ASCII plants"),
            ("?", "this help"),
            ("q / esc", "quit"),
        ],
    ),
];

fn draw_help(f: &mut Frame, screen: Rect) {
    let mut lines = Vec::new();
    for (i, (group, keys)) in HELP.iter().enumerate() {
        if i > 0 {
            lines.push(Line::raw(""));
        }
        lines.push(Line::styled(
            *group,
            Style::default()
                .fg(Color::LightGreen)
                .add_modifier(Modifier::BOLD),
        ));
        for (k, what) in keys.iter() {
            lines.push(Line::from(vec![
                Span::styled(format!("  {k:<15}"), Style::default().fg(Color::Yellow)),
                Span::raw(*what),
            ]));
        }
    }
    let height = (lines.len() as u16 + 2).min(screen.height);
    let width = 50.min(screen.width);
    let area = Rect::new(
        screen.x + (screen.width - width) / 2,
        screen.y + (screen.height - height) / 2,
        width,
        height,
    );
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .title(" keys · any key to close ")
        .padding(ratatui::widgets::Padding::horizontal(1));
    f.render_widget(Clear, area);
    f.render_widget(Paragraph::new(lines).block(block), area);
}

fn tone_style(t: Tone) -> Style {
    let s = Style::default();
    match t {
        Tone::Plain => s,
        Tone::Heading => s.add_modifier(Modifier::BOLD),
        Tone::Dim => s.fg(Color::DarkGray),
        Tone::Good => s.fg(Color::LightGreen),
        Tone::Warn => s.fg(Color::Rgb(190, 200, 80)),
        Tone::Bad => s.fg(Color::LightRed),
        Tone::Heat(1) => s.fg(Color::Rgb(56, 96, 56)),
        Tone::Heat(2) => s.fg(Color::Rgb(72, 140, 72)),
        Tone::Heat(3) => s.fg(Color::Rgb(100, 190, 100)),
        Tone::Heat(_) => s.fg(Color::Rgb(150, 250, 150)),
    }
}

fn draw_review(f: &mut Frame, area: Rect, app: &App, today: NaiveDate, ago: u32, scroll: u16) {
    let lines: Vec<Line> = insights::render(&app.garden, today, Some(ago))
        .into_iter()
        .map(|l| {
            Line::from(
                l.into_iter()
                    .map(|(text, tone)| Span::styled(text, tone_style(tone)))
                    .collect::<Vec<_>>(),
            )
        })
        .collect();
    let max_scroll = (lines.len() as u16).saturating_sub(area.height.saturating_sub(2));
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .title(" weekly review ")
        .title_bottom(" ←→ change week · ↑↓ scroll · any other key closes ");
    f.render_widget(Clear, area);
    f.render_widget(
        Paragraph::new(lines)
            .block(block)
            .scroll((scroll.min(max_scroll), 0)),
        area,
    );
}

fn draw_journal(f: &mut Frame, area: Rect, app: &App, today: NaiveDate, scroll: u16) {
    let Some(h) = app.garden.habits.get(app.selected) else {
        return;
    };
    // The whole history: the journal is for looking back.
    let days = (today - h.created).num_days().max(0) as u32 + 1;
    let mut lines: Vec<Line> = journal::lines(&app.garden, Some(app.selected), today, days)
        .into_iter()
        .map(|l| {
            if l.starts_with(' ') || l.is_empty() {
                Line::raw(l)
            } else {
                Line::styled(l, Style::default().add_modifier(Modifier::BOLD))
            }
        })
        .collect();
    if lines.is_empty() {
        lines.push(Line::styled(
            "No notes yet. Press n in the garden to write one for today.",
            Style::default().fg(Color::Gray),
        ));
    }
    let max_scroll = (lines.len() as u16).saturating_sub(area.height.saturating_sub(2));
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .title(format!(" journal · {} ", h.name))
        .title_bottom(" ↑↓ scroll · any other key closes ");
    f.render_widget(Clear, area);
    f.render_widget(
        Paragraph::new(lines)
            .block(block)
            .scroll((scroll.min(max_scroll), 0)),
        area,
    );
}

// ---------- sky: weather from the week's consistency, day/night from the clock

#[derive(Clone, Copy)]
enum Phase {
    Night,
    Dawn,
    Day,
    Dusk,
}

fn phase(hour: u32) -> Phase {
    match hour {
        5..=6 => Phase::Dawn,
        7..=17 => Phase::Day,
        18..=20 => Phase::Dusk,
        _ => Phase::Night,
    }
}

fn draw_sky(f: &mut Frame, area: Rect, garden: &Garden, today: NaiveDate) {
    let now = Local::now();
    // GARDEN_HOUR=22 previews the night sky without waiting for it.
    let hour = std::env::var("GARDEN_HOUR")
        .ok()
        .and_then(|h| h.parse().ok())
        .unwrap_or(now.hour());
    let phase = phase(hour);
    let weather = growth::weather(garden, today);
    let bg = match phase {
        Phase::Night => Color::Rgb(14, 18, 48),
        Phase::Dawn => Color::Rgb(214, 132, 96),
        Phase::Day => match weather {
            Weather::Sunny | Weather::PartlyCloudy => Color::Rgb(84, 148, 214),
            _ => Color::Rgb(112, 128, 144),
        },
        Phase::Dusk => Color::Rgb(116, 64, 112),
    };
    let weather_label = match weather {
        Weather::Sunny => "sunny",
        Weather::PartlyCloudy => "partly cloudy",
        Weather::Cloudy => "cloudy",
        Weather::Rainy => "rainy",
    };
    let pct = growth::weekly_consistency(garden, today)
        .map(|r| format!(" · {:.0}% kept", r * 100.0))
        .unwrap_or_default();
    let title = format!(
        " Terminal Garden · {} · {}{} · {} ",
        today.format("%a %-d %b"),
        weather_label,
        pct,
        now.format("%H:%M")
    );
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .title(title)
        .style(Style::default().bg(bg).fg(Color::White));
    let inner = block.inner(area);
    f.render_widget(block, area);
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let (w, h) = (inner.width as usize, inner.height as usize);
    let base = Style::default().bg(bg);
    let mut grid = vec![vec![(' ', base); w]; h];
    if matches!(phase, Phase::Night) {
        for (y, row) in grid.iter_mut().enumerate() {
            for (x, cell) in row.iter_mut().enumerate() {
                // Cheap integer hash so the stars don't line up.
                let mut n =
                    (x as u32).wrapping_mul(0x9E37_79B9) ^ (y as u32).wrapping_mul(0x85EB_CA6B);
                n ^= n >> 15;
                n = n.wrapping_mul(0x2C1B_3C6D);
                n ^= n >> 12;
                if n.is_multiple_of(23) {
                    let c = if n.is_multiple_of(3) { '*' } else { '.' };
                    *cell = (c, base.fg(Color::Rgb(220, 220, 170)));
                }
            }
        }
    }

    // Stamp art onto the sky. Opaque art also paints the spaces between a
    // row's first and last glyph, so clouds hide what is behind them.
    let mut stamp = |rows: &[&str], x: usize, y: usize, style: Style, opaque: bool| {
        for (dy, row) in rows.iter().enumerate() {
            let chars: Vec<char> = row.chars().collect();
            let first = chars.iter().position(|c| *c != ' ').unwrap_or(0);
            let last = chars.iter().rposition(|c| *c != ' ').unwrap_or(0);
            for (dx, &c) in chars.iter().enumerate() {
                let inside = opaque && dx >= first && dx <= last;
                if (c != ' ' || inside) && y + dy < h && x + dx < w {
                    grid[y + dy][x + dx] = (c, style);
                }
            }
        }
    };

    let body_w = art::SUN[0].len();
    let body_x = match phase {
        Phase::Dawn => 2,
        Phase::Day => w.saturating_sub(body_w) / 2,
        Phase::Dusk | Phase::Night => w.saturating_sub(body_w + 2),
    };
    if weather != Weather::Rainy {
        match phase {
            Phase::Night => stamp(
                &art::MOON,
                body_x,
                0,
                base.fg(Color::Rgb(240, 240, 210)),
                false,
            ),
            Phase::Dawn => stamp(
                &art::SUN,
                body_x,
                0,
                base.fg(Color::Rgb(255, 200, 80)),
                false,
            ),
            Phase::Day => stamp(
                &art::SUN,
                body_x,
                0,
                base.fg(Color::Yellow).add_modifier(Modifier::BOLD),
                false,
            ),
            Phase::Dusk => stamp(
                &art::SUN,
                body_x,
                0,
                base.fg(Color::Rgb(255, 120, 60)),
                false,
            ),
        }
    }

    let clouds = match weather {
        Weather::Sunny => 0,
        Weather::PartlyCloudy => 1,
        Weather::Cloudy | Weather::Rainy => 4,
    };
    let cloud_style = match weather {
        Weather::Rainy => base.fg(Color::Rgb(170, 170, 180)),
        _ => base.fg(Color::White),
    };
    let cw = art::CLOUD[0].len();
    if weather == Weather::PartlyCloudy {
        // One cloud drifting across the sun, which peeks out on the left.
        let x = if body_x > w / 2 {
            body_x.saturating_sub(cw - 4)
        } else {
            body_x + 4
        };
        stamp(
            &art::CLOUD,
            x.min(w.saturating_sub(cw)),
            1,
            cloud_style,
            true,
        );
    } else {
        for i in 0..clouds {
            let x = (w * (2 * i + 1)) / (2 * clouds).max(1);
            let y = if weather == Weather::Rainy { 0 } else { i % 2 };
            stamp(&art::CLOUD, x.saturating_sub(cw / 2), y, cloud_style, true);
        }
    }
    if weather == Weather::Rainy && h > 3 {
        for x in (1..w).step_by(3) {
            if grid[3][x].0 == ' ' {
                grid[3][x] = ('/', base.fg(Color::Rgb(140, 180, 255)));
            }
        }
    }

    let lines: Vec<Line> = grid
        .into_iter()
        .map(|row| {
            Line::from(
                row.into_iter()
                    .map(|(c, s)| Span::styled(c.to_string(), s))
                    .collect::<Vec<_>>(),
            )
        })
        .collect();
    f.render_widget(Paragraph::new(lines), inner);
}

// ---------- garden grid

fn health_color(h: Health) -> Color {
    match h {
        Health::Thriving => Color::LightGreen,
        Health::Healthy => Color::Green,
        Health::Thirsty => Color::Rgb(190, 200, 80),
        Health::Wilting => Color::Rgb(176, 130, 60),
        Health::Withered => Color::DarkGray,
    }
}

fn bloom_color(s: Species) -> Color {
    match s {
        Species::Flower => Color::LightMagenta,
        Species::Sunflower => Color::Yellow,
        Species::Cactus => Color::LightRed,
        Species::Tree => Color::Rgb(255, 170, 200),
        Species::Fern => Color::LightGreen,
    }
}

fn draw_garden(f: &mut Frame, area: Rect, app: &mut App, today: NaiveDate) {
    let visitors = creatures::visitors(&app.garden, today);
    let day = app.day(today);
    let mut title = String::from(" garden ");
    if day != today {
        title.push_str(&format!("· tending {} ", day.format("%a %-d %b")));
    }
    if visitors.butterfly {
        title.push_str(&format!(
            "· {} everything's done today ",
            creatures::BUTTERFLY[0]
        ));
    }
    if visitors.bees {
        title.push_str(&format!("· {} the bees are here ", creatures::BEE));
    }
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .title(title);
    let inner = block.inner(area);
    f.render_widget(block, area);

    if app.garden.habits.is_empty() {
        let msg = Paragraph::new(vec![
            Line::from(""),
            Line::from("  Bare soil. Press  a  to plant your first habit."),
            Line::from(""),
            Line::from("  ~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~")
                .style(Style::default().fg(Color::Rgb(120, 80, 40))),
        ]);
        f.render_widget(msg, inner);
        return;
    }

    let cols = (inner.width / CELL_W).max(1) as usize;
    let rows_visible = (inner.height / CELL_H).max(1) as usize;
    app.columns = cols;
    let sel_row = app.selected / cols;
    let first_row = sel_row.saturating_sub(rows_visible - 1);
    let tick = app.tick();
    // The butterfly visits one plant at a time, moving on every few seconds.
    let shown: Vec<usize> = (first_row * cols..app.garden.habits.len())
        .take(rows_visible * cols)
        .collect();
    let butterfly_on = visitors
        .butterfly
        .then(|| shown[(tick / 25) as usize % shown.len()]);

    for (i, habit) in app.garden.habits.iter().enumerate() {
        let row = i / cols;
        if row < first_row || row >= first_row + rows_visible {
            continue;
        }
        let x = inner.x + (i % cols) as u16 * CELL_W;
        let y = inner.y + (row - first_row) as u16 * CELL_H;
        let cell = Rect::new(
            x,
            y,
            CELL_W.min(inner.right() - x),
            CELL_H.min(inner.bottom() - y),
        );
        let scene = Scene {
            tick,
            visitors,
            butterfly: butterfly_on == Some(i),
            style: app.plant_style,
        };
        draw_plant(f, cell, habit, i == app.selected, (today, day), scene);
    }
}

/// What is going on around a plant this frame.
#[derive(Clone, Copy)]
struct Scene {
    tick: u64,
    visitors: Visitors,
    butterfly: bool,
    style: PlantStyle,
}

fn draw_plant(
    f: &mut Frame,
    area: Rect,
    habit: &Habit,
    selected: bool,
    (today, day): (NaiveDate, NaiveDate),
    scene: Scene,
) {
    let st = growth::status(habit, today);
    let border = if selected {
        Style::default()
            .fg(Color::White)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(Color::Rgb(60, 60, 60))
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(if selected {
            BorderType::Thick
        } else {
            BorderType::Rounded
        })
        .border_style(border);
    let inner = block.inner(area);
    f.render_widget(block, area);

    let stem = Style::default().fg(health_color(st.health));
    let bloom = match st.health {
        Health::Thriving | Health::Healthy | Health::Thirsty => {
            Style::default().fg(bloom_color(habit.species))
        }
        _ => stem,
    };
    let width = inner.width as usize;
    let seed = creatures::name_seed(&habit.name);
    let mut lines = vec![air_row(&st, width, seed, scene)];

    let bug_style = Style::default()
        .fg(Color::LightRed)
        .add_modifier(Modifier::BOLD);
    match scene.style {
        // The canvas is drawn over these blank rows below.
        PlantStyle::LSystem => lines.extend((0..PLANT_ROWS).map(|_| Line::raw(""))),
        PlantStyle::Ascii => {
            let pad = width.saturating_sub(art::PLANT_W) / 2;
            let rows: Vec<String> = art::plant(habit.species, st.stage)
                .iter()
                .map(|row| art::apply_health(row, st.health))
                .collect();
            let bugs = creatures::pest_spots(&rows, creatures::pests(&st), seed);
            lines.extend((art::PLANT_H as u16..PLANT_ROWS).map(|_| Line::raw("")));
            lines.extend(rows.iter().enumerate().map(|(r, row)| {
                let mut spans = vec![Span::raw(" ".repeat(pad))];
                spans.extend(row.chars().enumerate().map(|(c, ch)| {
                    if bugs.contains(&(r, c)) {
                        Span::styled(creatures::BUG.to_string(), bug_style)
                    } else {
                        let s = if "@O*o".contains(ch) { bloom } else { stem };
                        Span::styled(ch.to_string(), s)
                    }
                }));
                Line::from(spans)
            }));
        }
    }

    // The soil darkens as it is watered: all at once for a yes/no habit,
    // in proportion to the amount for a quantity habit.
    // Soil, name and mark are for the day being tended; the plant is today's.
    let done = habit.done_on(day);
    let wet = (width * habit.amount_on(day).min(habit.target) as usize) / habit.target as usize;
    lines.push(Line::from(vec![
        Span::styled(
            "≈".repeat(wet),
            Style::default().fg(Color::Rgb(110, 70, 40)),
        ),
        Span::styled(
            "~".repeat(width - wet),
            Style::default().fg(Color::Rgb(150, 110, 70)),
        ),
    ]));

    let name: String = habit.name.chars().take(inner.width as usize).collect();
    let name_style = if done {
        Style::default()
            .fg(Color::White)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(Color::Gray)
    };
    lines.push(Line::styled(name, name_style).centered());
    let paused = habit.paused_on(day);
    let mark = if done {
        "✓"
    } else if paused {
        "‖"
    } else if (day == today && growth::due_today(habit, today))
        || (day != today && habit.expects(day) && day >= habit.created)
    {
        "○"
    } else {
        "–"
    };
    lines.push(
        Line::from(vec![
            Span::styled(
                mark,
                Style::default().fg(if done { Color::LightGreen } else { Color::Gray }),
            ),
            Span::raw(if paused && !done {
                " paused".to_string()
            } else if habit.is_quantity() {
                format!(
                    " {}/{} {}{}",
                    habit.amount_on(day),
                    habit.target,
                    st.streak,
                    st.streak_unit
                )
            } else {
                format!(" {}{}", st.streak, st.streak_unit)
            }),
        ])
        .centered(),
    );
    f.render_widget(Paragraph::new(lines), inner);

    if scene.style == PlantStyle::LSystem && inner.height > 1 {
        let rows = PLANT_ROWS.min(inner.height - 1);
        let area = Rect::new(inner.x, inner.y + 1, inner.width, rows);
        draw_lsystem(f, area, habit, &st, seed, (stem, bloom, bug_style));
    }
}

/// Dots filling a circle, for flower heads.
fn disc(cx: f64, cy: f64, r: f64) -> Vec<(f64, f64)> {
    let step = 0.5;
    let n = (r / step).ceil() as i32;
    let mut pts = vec![(cx, cy)];
    for i in -n..=n {
        for j in -n..=n {
            let (dx, dy) = (i as f64 * step, j as f64 * step);
            if dx * dx + dy * dy <= r * r {
                pts.push((cx + dx, cy + dy));
            }
        }
    }
    pts
}

/// Draw the habit's procedural plant in braille, 2×4 dots per cell.
fn draw_lsystem(
    f: &mut Frame,
    area: Rect,
    habit: &Habit,
    st: &growth::Status,
    seed: u64,
    (stem, bloom, bug_style): (Style, Style, Style),
) {
    let (w, h) = (area.width as f64 * 2.0, area.height as f64 * 4.0);
    let shape = lsystem::grow(habit.species, st.stage, st.health, seed, w, h);
    let stem_color = match (habit.species, st.health) {
        // Healthy trees get a brown trunk under green leaves.
        (Species::Tree, Health::Thriving | Health::Healthy) => Color::Rgb(150, 105, 60),
        _ => stem.fg.unwrap_or(Color::Green),
    };
    let leaf_color = match st.health {
        Health::Thriving => Color::LightGreen,
        Health::Healthy => Color::Green,
        _ => stem_color,
    };
    let bloom_color = bloom.fg.unwrap_or(Color::White);
    // Bugs on neglected plants sit on branch tips, picked from the name.
    let mut rng = lsystem::Rng::new(seed);
    let mut bugs: Vec<(f64, f64)> = Vec::new();
    for _ in 0..creatures::pests(st) {
        if shape.tips.is_empty() {
            break;
        }
        let tip = shape.tips[(rng.next_u64() % shape.tips.len() as u64) as usize];
        if !bugs.contains(&tip) {
            bugs.push(tip);
        }
    }
    let canvas = Canvas::default()
        .marker(Marker::Braille)
        .x_bounds([0.0, w])
        .y_bounds([0.0, h])
        .paint(|ctx| {
            // Stems and leaves share a layer: a braille layer replaces whole
            // cells, so a separate leaf layer would erase stem dots.
            for s in &shape.stems {
                ctx.draw(&CanvasLine::new(s.x1, s.y1, s.x2, s.y2, stem_color));
            }
            for s in &shape.leaves {
                ctx.draw(&CanvasLine::new(s.x1, s.y1, s.x2, s.y2, leaf_color));
            }
            ctx.layer();
            for b in &shape.blooms {
                ctx.draw(&Points {
                    coords: &disc(b.x, b.y, b.r),
                    color: bloom_color,
                });
                // Sunflowers have a dark seed head. A braille cell has one
                // colour, so it's a single dot inside a cell of petals.
                if habit.species == Species::Sunflower {
                    ctx.draw(&Points {
                        coords: &[(b.x, b.y)],
                        color: Color::Rgb(120, 75, 30),
                    });
                }
            }
            for &(x, y) in &bugs {
                ctx.print(x, y, Span::styled(creatures::BUG.to_string(), bug_style));
            }
        });
    f.render_widget(canvas, area);
}

/// The row above a plant: bees over healthy blooms, the butterfly, and a
/// bird perched on the right once the streak is long enough.
fn air_row(st: &growth::Status, width: usize, seed: u64, scene: Scene) -> Line<'static> {
    let mut cells: Vec<(char, Style)> = vec![(' ', Style::default()); width];
    let mut put = |x: usize, text: &str, style: Style| {
        for (i, c) in text.chars().enumerate() {
            if let Some(cell) = cells.get_mut(x + i) {
                *cell = (c, style);
            }
        }
    };
    let bird = creatures::has_bird(st);
    // Flying creatures keep clear of the bird's perch on the right.
    let sky = if bird { width.saturating_sub(5) } else { width };
    if scene.visitors.bees && creatures::attracts_bees(st) {
        let style = Style::default().fg(Color::Yellow);
        let len = creatures::BEE.chars().count();
        // Bees move every other frame, so they hover rather than race.
        put(
            creatures::flight_x(scene.tick / 2, sky, len, seed % 97),
            creatures::BEE,
            style,
        );
    }
    if scene.butterfly {
        let style = Style::default().fg(Color::LightMagenta);
        let frame = creatures::BUTTERFLY[(scene.tick % 2) as usize];
        let x = creatures::flight_x(scene.tick / 2, sky, 3, seed % 89 + 3);
        put(x, frame, style);
    }
    if bird {
        let style = Style::default().fg(Color::LightBlue);
        put(width.saturating_sub(4), creatures::BIRD, style);
    }
    Line::from(
        cells
            .into_iter()
            .map(|(c, s)| Span::styled(c.to_string(), s))
            .collect::<Vec<_>>(),
    )
}

// ---------- details for the selected plant

fn draw_details(f: &mut Frame, area: Rect, app: &App, today: NaiveDate) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .title(" plant ");
    let Some(h) = app.garden.habits.get(app.selected) else {
        f.render_widget(block, area);
        return;
    };
    let st = growth::status(h, today);
    let day = app.day(today);
    let day_label = if day == today {
        "today".to_string()
    } else {
        day.format("%a %-d %b").to_string()
    };
    let mut lines = vec![
        Line::from(vec![
            Span::styled(
                h.name.clone(),
                Style::default().add_modifier(Modifier::BOLD),
            ),
            Span::raw(format!(
                "  ·  {} {}  ·  {}{}",
                st.stage.label(),
                h.species,
                h.schedule,
                h.goal().map(|g| format!("  ·  {g}")).unwrap_or_default()
            )),
        ]),
        Line::from(vec![
            Span::raw("streak "),
            Span::styled(
                format!("{} {}", st.streak, st.streak_unit),
                Style::default().fg(Color::LightGreen),
            ),
            Span::raw("  ·  health "),
            Span::styled(
                st.health.label(),
                Style::default().fg(health_color(st.health)),
            ),
            Span::raw(match h.done_days().count() {
                1 => "  ·  1 day done".to_string(),
                n => format!("  ·  {n} days done"),
            }),
        ]),
    ];
    // Last four weeks, oldest first: ● done, ◐ partly done, · missed or rest.
    let days = 28;
    let mut strip = vec![Span::raw(if app.back < days {
        "last 4 weeks "
    } else {
        "4 weeks      "
    })];
    // Slide the window back so the day being tended stays in it.
    let newest = (app.back - (days - 1)).max(0);
    for back in (newest..newest + days).rev() {
        let d = today - Duration::days(back);
        let (c, s) = if d < h.created {
            (" ", Style::default())
        } else if h.done_on(d) {
            ("●", Style::default().fg(Color::LightGreen))
        } else if h.amount_on(d) > 0 {
            ("◐", Style::default().fg(Color::Rgb(190, 200, 80)))
        } else if h.paused_on(d) {
            ("‖", Style::default().fg(Color::DarkGray))
        } else if d == today {
            ("○", Style::default().fg(Color::Gray))
        } else if h.expects(d) && !matches!(h.schedule, Schedule::PerWeek { .. }) {
            ("·", Style::default().fg(Color::Rgb(200, 90, 70)))
        } else {
            ("·", Style::default().fg(Color::DarkGray))
        };
        let s = if d == day && app.back > 0 {
            s.add_modifier(Modifier::REVERSED)
        } else {
            s
        };
        strip.push(Span::styled(c, s));
    }
    lines.push(Line::from(strip));

    // Today: a watering-can gauge for quantity habits (drawn below), or
    // when a yes/no habit was done.
    let entry = h.log.get(&day);
    let at = entry
        .and_then(|e| e.done_at)
        .map(|t| t.format(" at %H:%M").to_string())
        .unwrap_or_default();
    lines.push(if h.is_quantity() {
        Line::raw("")
    } else if h.done_on(day) {
        Line::from(vec![
            Span::raw(format!("{day_label} ")),
            Span::styled(format!("done{at}"), Style::default().fg(Color::LightGreen)),
        ])
    } else if day == today {
        Line::raw("today not yet")
    } else {
        Line::raw(format!("{day_label} not done"))
    });
    let notes = entry.map(|e| e.notes.join(" · ")).unwrap_or_default();
    lines.push(if notes.is_empty() {
        Line::styled("note  (n to add one)", Style::default().fg(Color::DarkGray))
    } else {
        Line::from(vec![Span::raw("note  "), Span::raw(notes)])
    });

    let mut hint = String::new();
    if let Some(p) = h.pause_on(today) {
        hint.push_str(&match p.until {
            Some(u) => format!("Resting until {}.", u.format("%a %-d %b")),
            None => "Resting until you resume it (z).".into(),
        });
    }
    hint.push_str(match st.health {
        Health::Thirsty => " It's getting thirsty.",
        Health::Wilting => " It's wilting, and a bug has moved in. Water it to chase the bug away.",
        Health::Withered => {
            " Withered and full of bugs, but the roots are alive: water it to revive it."
        }
        Health::Thriving => " Thriving!",
        Health::Healthy => "",
    });
    if creatures::has_bird(&st) {
        hint.push_str(" A bird has nested here.");
    }
    if let Some(a) = &h.auto {
        hint.push_str(&format!(
            " Waters itself from {}.",
            auto::describe(&a.source)
        ));
    }
    if creatures::attracts_bees(&st) {
        hint.push_str(" Its blooms attract bees.");
    }
    lines.push(Line::styled(
        hint.trim().to_string(),
        Style::default()
            .fg(Color::Gray)
            .add_modifier(Modifier::ITALIC),
    ));
    let inner = block.inner(area);
    f.render_widget(Paragraph::new(lines).block(block), area);

    if h.is_quantity() && inner.height > 3 {
        let amount = h.amount_on(day);
        let ratio = (amount as f64 / h.target as f64).min(1.0);
        let color = if ratio >= 1.0 {
            Color::LightGreen
        } else {
            Color::LightBlue
        };
        let gauge = LineGauge::default()
            .ratio(ratio)
            .label(format!("{day_label} {}{at} ", h.progress(day)))
            .filled_style(Style::default().fg(color))
            .unfilled_style(Style::default().fg(Color::DarkGray));
        let row = Rect::new(inner.x, inner.y + 3, inner.width.min(48), 1);
        f.render_widget(gauge, row);
    }
}

fn draw_footer(f: &mut Frame, area: Rect, app: &App) {
    let accent = Style::default().fg(Color::Black).bg(Color::Green);
    let line = match &app.mode {
        Mode::AddName(input) => Line::from(vec![
            Span::styled(
                if app.editing.is_some() {
                    " edit habit "
                } else {
                    " new habit "
                },
                accent,
            ),
            Span::raw(format!(" name: {input}█   (enter: next, esc: cancel)")),
        ]),
        Mode::AddSchedule { input, .. } => Line::from(vec![
            Span::styled(" schedule ", accent),
            Span::raw(format!(
                " {input}█   daily · weekdays · mon,wed,fri · 3/week  [daily]"
            )),
        ]),
        Mode::AddTarget { input, .. } => Line::from(vec![
            Span::styled(" target ", accent),
            Span::raw(format!(
                " {input}█   a daily amount like '8 glasses', or enter for yes/no"
            )),
        ]),
        Mode::Note(input) => Line::from(vec![
            Span::styled(" note ", accent),
            Span::raw(format!(" {input}█   (enter: save, esc: cancel)")),
        ]),
        Mode::Journal { .. } | Mode::Review { .. } | Mode::Help => Line::raw(""),
        Mode::ConfirmDelete => Line::from(vec![
            Span::styled(" delete ", Style::default().fg(Color::Black).bg(Color::Red)),
            Span::raw(format!(
                " remove '{}'? y to confirm",
                app.garden
                    .habits
                    .get(app.selected)
                    .map(|h| h.name.as_str())
                    .unwrap_or("")
            )),
        ]),
        Mode::Normal => {
            let mut spans = Vec::new();
            if today().weekday() == chrono::Weekday::Sun {
                spans.push(Span::styled(
                    " It's Sunday: press r for your weekly review ·",
                    Style::default().fg(Color::LightGreen),
                ));
            }
            if app.back > 0 {
                spans.push(Span::styled(
                    format!(" {} ·", app.day(today()).format("%a %-d %b")),
                    Style::default().fg(Color::Black).bg(Color::Yellow),
                ));
                spans.push(Span::raw(" t today ·"));
            }
            spans.push(Span::raw(
                " space water · - unwater · [ ] day · e edit · z pause · u undo · ? help · q quit",
            ));
            Line::from(spans).style(Style::default().fg(Color::Gray))
        }
    };
    let line = match (&app.message, &app.mode) {
        (Some(m), Mode::Normal) => {
            Line::styled(format!(" {m}"), Style::default().fg(Color::LightGreen))
        }
        (Some(m), _) => {
            let mut l = line;
            l.push_span(Span::styled(
                format!("  {m}"),
                Style::default().fg(Color::LightRed),
            ));
            l
        }
        _ => line,
    };
    f.render_widget(Paragraph::new(line), area);
}
