//! The ratatui garden view.

mod effects;
mod form;

use std::time::{Duration as StdDuration, Instant};

use anyhow::Result;
use chrono::{Datelike, Duration, Local, NaiveDate, Timelike};
use crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind,
    KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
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
use crate::model::{Garden, Habit, Species};
use crate::schedule::Schedule;
use crate::storage;

use effects::{Effect, Kind};
use form::{Form, Outcome, STARTERS};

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
/// Frame length while a watering or sparkle effect plays.
const FAST_FRAME: StdDuration = StdDuration::from_millis(40);
/// How long a message stays in the footer.
const TOAST: StdDuration = StdDuration::from_secs(6);
/// Digits typed within this long of each other make one number.
const NUMBER_GAP: StdDuration = StdDuration::from_millis(1200);

/// Something on screen that can be clicked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hit {
    Plant(usize),
    /// A day in the four-week strip, as days back from today.
    Day(i64),
    /// Acts like pressing the key.
    Key(KeyCode),
    /// A field of the habit form.
    Field(usize),
    /// A field's ◂ ▸ arrows.
    Step(usize, isize),
    Starter(usize),
}

enum Mode {
    Normal,
    Form(Form),
    /// Jump to a habit by typing part of its name.
    Find(String),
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
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// Clickable areas from the last frame, topmost last.
    hits: Vec<(Rect, Hit)>,
    effects: Vec<Effect>,
    /// A number being typed for a quantity habit, and when its last digit came.
    number: Option<(u32, Instant)>,
}

/// The garden before a change, to go back to.
struct Snapshot {
    garden: Garden,
    selected: usize,
    /// What the change was, as its message said.
    what: String,
}

impl App {
    fn new(garden: Garden) -> App {
        App {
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
            undo: Vec::new(),
            redo: Vec::new(),
            hits: Vec::new(),
            effects: Vec::new(),
            number: None,
        }
    }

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
    // Clicks and the scroll wheel. Turned off again on exit, and on a panic
    // before ratatui's own hook restores the screen.
    let _ = crossterm::execute!(std::io::stdout(), EnableMouseCapture);
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = crossterm::execute!(std::io::stdout(), DisableMouseCapture);
        hook(info);
    }));
    let result = event_loop(&mut terminal, garden);
    let _ = crossterm::execute!(std::io::stdout(), DisableMouseCapture);
    ratatui::restore();
    result
}

fn event_loop(terminal: &mut DefaultTerminal, garden: Garden) -> Result<()> {
    let mut app = App::new(garden);
    // The message on show and when it appeared, so it can fade.
    let mut toast: (Option<String>, Instant) = (None, Instant::now());
    while !app.quit {
        if app.last_sync.is_none_or(|t| t.elapsed() >= SYNC_EVERY) {
            sync(&mut app)?;
        }
        if app.message != toast.0 {
            toast = (app.message.clone(), Instant::now());
        } else if app.message.is_some() && toast.1.elapsed() > TOAST {
            app.message = None;
            toast.0 = None;
        }
        let now = Instant::now();
        app.effects.retain(|e| !e.finished(now));
        terminal.draw(|f| draw(f, &mut app))?;
        // Wake up every frame to animate creatures and keep the clock
        // current, and faster while an effect plays.
        let wait = if app.effects.is_empty() {
            FRAME
        } else {
            FAST_FRAME
        };
        if event::poll(wait)? {
            match event::read()? {
                Event::Key(key) if key.kind == KeyEventKind::Press => handle_key(&mut app, key)?,
                Event::Mouse(m) => handle_mouse(&mut app, m)?,
                _ => {}
            }
        }
    }
    Ok(())
}

/// Clicks select and water plants, pick days, press buttons and focus form
/// fields; the wheel moves between plants or scrolls.
fn handle_mouse(app: &mut App, m: MouseEvent) -> Result<()> {
    let press = |app: &mut App, code: KeyCode| handle_key(app, KeyEvent::from(code));
    let hit = app
        .hits
        .iter()
        .rev()
        .find(|(r, _)| r.contains(ratatui::layout::Position::new(m.column, m.row)))
        .map(|(_, h)| *h);
    let normal = matches!(app.mode, Mode::Normal);
    match m.kind {
        MouseEventKind::Down(MouseButton::Left) => match hit {
            Some(Hit::Plant(i)) if normal && i == app.selected => press(app, KeyCode::Char(' '))?,
            Some(Hit::Plant(i)) => {
                if matches!(app.mode, Mode::Find(_)) {
                    app.mode = Mode::Normal;
                }
                app.selected = i;
            }
            Some(Hit::Day(back)) if normal => {
                app.back = back;
                app.message = Some(viewing(app.day(today()), today()));
            }
            Some(Hit::Key(code)) => press(app, code)?,
            Some(Hit::Field(i)) => {
                if let Mode::Form(form) = &mut app.mode {
                    form.field = i;
                }
            }
            Some(Hit::Step(i, dir)) => {
                if let Mode::Form(form) = &mut app.mode {
                    form.field = i;
                    form.cycle(dir);
                }
            }
            Some(Hit::Starter(i)) if normal => {
                app.selected = i;
                press(app, KeyCode::Enter)?;
            }
            // A click outside a window that only shows something closes it.
            None if matches!(
                app.mode,
                Mode::Help | Mode::Journal { .. } | Mode::Review { .. }
            ) =>
            {
                app.mode = Mode::Normal
            }
            _ => {}
        },
        MouseEventKind::Down(MouseButton::Right) => {
            if let (Some(Hit::Plant(i)), true) = (hit, normal) {
                app.selected = i;
                press(app, KeyCode::Char('-'))?;
            }
        }
        MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {
            let down = m.kind == MouseEventKind::ScrollDown;
            let code = match (&app.mode, down) {
                (Mode::Normal, _) if app.garden.habits.is_empty() => {
                    if down {
                        KeyCode::Down
                    } else {
                        KeyCode::Up
                    }
                }
                (Mode::Normal, true) => KeyCode::Right,
                (Mode::Normal, false) => KeyCode::Left,
                (Mode::Journal { .. } | Mode::Review { .. } | Mode::Form(_), true) => KeyCode::Down,
                (Mode::Journal { .. } | Mode::Review { .. } | Mode::Form(_), false) => KeyCode::Up,
                _ => return Ok(()),
            };
            press(app, code)?;
        }
        _ => {}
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
    let all_done_before = creatures::visitors(&app.garden, today).butterfly;
    // `changed`: an undoable edit to save; `store`: save without an undo step.
    let (mut changed, mut store) = (false, false);
    let typing_number = app.number.take();
    match &mut app.mode {
        // An empty garden offers habits to start with.
        Mode::Normal if n == 0 => {
            app.message = None;
            let last = STARTERS.len(); // "something else"
            match key.code {
                KeyCode::Char('q') | KeyCode::Esc => app.quit = true,
                KeyCode::Char('?') => app.mode = Mode::Help,
                KeyCode::Up | KeyCode::Char('k') | KeyCode::BackTab => {
                    app.selected = app.selected.saturating_sub(1)
                }
                KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab => {
                    app.selected = (app.selected + 1).min(last)
                }
                KeyCode::Enter | KeyCode::Char(' ') => {
                    app.mode = Mode::Form(if app.selected < last {
                        Form::starter(app.selected)
                    } else {
                        Form::new()
                    })
                }
                KeyCode::Char('a') => app.mode = Mode::Form(Form::new()),
                KeyCode::Char('u') | KeyCode::Char('U') => {
                    // Undo can bring back a garden that was emptied.
                    if let Some(s) = app.undo.pop() {
                        app.message = Some(format!("Undone: {}.", s.what));
                        app.redo.push(Snapshot {
                            garden: std::mem::replace(&mut app.garden, s.garden),
                            selected: app.selected,
                            what: s.what,
                        });
                        app.selected = s.selected;
                        store = true;
                    }
                }
                _ => {}
            }
        }
        Mode::Normal => {
            app.message = None;
            match key.code {
                KeyCode::Char('q') | KeyCode::Esc => app.quit = true,
                KeyCode::Char('?') => app.mode = Mode::Help,
                KeyCode::Char('/') => app.mode = Mode::Find(String::new()),
                KeyCode::Tab => app.selected = (app.selected + 1) % n,
                KeyCode::BackTab => app.selected = (app.selected + n - 1) % n,
                KeyCode::Home => app.selected = 0,
                KeyCode::End => app.selected = n - 1,
                // Typing a number sets the amount of a quantity habit.
                KeyCode::Char(c @ '0'..='9') => {
                    let h = &mut app.garden.habits[app.selected];
                    let digit = c.to_digit(10).unwrap_or(0);
                    if !h.is_quantity() {
                        app.message = Some(format!(
                            "Numbers set amounts for habits with a goal, like 8 glasses: e to give {} one.",
                            h.name
                        ));
                    } else if let Some(m) = not_yet_planted(h, day) {
                        app.message = Some(m);
                    } else {
                        let amount = match typing_number {
                            Some((so_far, at)) if at.elapsed() < NUMBER_GAP => {
                                so_far.saturating_mul(10).saturating_add(digit)
                            }
                            _ => digit,
                        }
                        .min(99_999);
                        app.number = Some((amount, Instant::now()));
                        let was_done = h.done_on(day);
                        let had = h.amount_on(day);
                        h.set_amount(day, amount, at);
                        if amount > had {
                            app.effects.push(Effect::new(&h.name, Kind::Water));
                        }
                        if h.done_on(day) && !was_done {
                            app.effects.push(Effect::after(
                                &h.name,
                                Kind::Sparkle,
                                StdDuration::from_millis(300),
                            ));
                        }
                        let when = on_day(day, today);
                        app.message = Some(format!("{}: {}{when}.", h.name, h.progress(day)));
                        changed = true;
                    }
                }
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
                KeyCode::Char(' ') | KeyCode::Enter => {
                    let h = &mut app.garden.habits[app.selected];
                    if let Some(m) = not_yet_planted(h, day) {
                        app.message = Some(m);
                    } else {
                        let when = on_day(day, today);
                        let was_done = h.done_on(day);
                        let watered = if h.is_quantity() {
                            h.add_amount(day, 1, at);
                            true
                        } else {
                            h.toggle(day, at)
                        };
                        let now_done = h.done_on(day) && !was_done;
                        let st = growth::status(h, today);
                        let streak = if st.streak > 1 {
                            format!(" · {} {} streak", st.streak, st.streak_unit)
                        } else {
                            String::new()
                        };
                        app.message = Some(match (h.is_quantity(), watered) {
                            (true, _) if now_done => {
                                format!(
                                    "{}: {}{when}. Goal reached{streak}!",
                                    h.name,
                                    h.progress(day)
                                )
                            }
                            (true, _) => format!("{}: {}{when}.", h.name, h.progress(day)),
                            (false, true) => format!("Watered {}{when}{streak}.", h.name),
                            (false, false) => format!("Unwatered {}{when}.", h.name),
                        });
                        if watered {
                            app.effects.push(Effect::new(&h.name, Kind::Water));
                        }
                        if now_done {
                            app.effects.push(Effect::after(
                                &h.name,
                                Kind::Sparkle,
                                StdDuration::from_millis(350),
                            ));
                        }
                        changed = true;
                    }
                }
                KeyCode::Char('-') | KeyCode::Backspace => {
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
                KeyCode::Char('a') => app.mode = Mode::Form(Form::new()),
                KeyCode::Char('e') => {
                    app.mode =
                        Mode::Form(Form::edit(app.selected, &app.garden.habits[app.selected]))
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
            match key.code {
                KeyCode::Char('y') => {
                    let h = app.garden.habits.remove(app.selected);
                    app.message = Some(format!("Removed {} (u to undo).", h.name));
                    changed = true;
                }
                KeyCode::Char('A') | KeyCode::Char('a') => {
                    let h = app.garden.habits.remove(app.selected);
                    app.message = Some(format!(
                        "Archived {} with its history (u to undo, or garden unarchive).",
                        h.name
                    ));
                    app.garden.archived.push(h);
                    changed = true;
                }
                _ => {}
            }
            app.mode = Mode::Normal;
        }
        Mode::Find(query) => match key.code {
            KeyCode::Esc | KeyCode::Enter => app.mode = Mode::Normal,
            KeyCode::Tab | KeyCode::Down => {
                if let Some(i) = next_match(&app.garden.habits, query, app.selected + 1) {
                    app.selected = i;
                }
            }
            KeyCode::Backspace | KeyCode::Char(_) => {
                match key.code {
                    KeyCode::Char(c) => query.push(c),
                    _ => {
                        query.pop();
                    }
                }
                if let Some(i) = first_match(&app.garden.habits, query) {
                    app.selected = i;
                }
            }
            _ => {}
        },
        Mode::Form(form) => {
            let editing = form.editing;
            match form.key(key, &app.garden) {
                Outcome::Open => {}
                Outcome::Cancel => app.mode = Mode::Normal,
                Outcome::Save(p) => {
                    match editing {
                        Some(i) => {
                            let h = &mut app.garden.habits[i];
                            h.name = p.name;
                            h.schedule = p.schedule;
                            h.species = p.species;
                            h.retarget(p.target, p.unit);
                            app.message = Some(format!("Updated {}.", h.name));
                            app.effects.push(Effect::new(&h.name, Kind::Sparkle));
                            app.selected = i;
                        }
                        None => {
                            let habit = Habit::new(&p.name, p.species, p.schedule, today)
                                .with_target(p.target, p.unit);
                            app.message = Some(format!(
                                "Planted a {} for {}. Press space, or click it, to water it.",
                                habit.species, habit.name
                            ));
                            app.effects.push(Effect::new(&habit.name, Kind::Sparkle));
                            app.garden.habits.push(habit);
                            app.selected = app.garden.habits.len() - 1;
                        }
                    }
                    app.mode = Mode::Normal;
                    changed = true;
                }
            }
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
    }
    app.selected = match app.garden.habits.len() {
        // The starter list, plus "something else".
        0 => app.selected.min(STARTERS.len()),
        len => app.selected.min(len - 1),
    };
    // Everything done for today: a moment to celebrate.
    if changed
        && day == today
        && !all_done_before
        && creatures::visitors(&app.garden, today).butterfly
    {
        app.message = Some("Everything's watered today! A butterfly came to visit.".into());
        for h in &app.garden.habits {
            app.effects.push(Effect::after(
                &h.name,
                Kind::Sparkle,
                StdDuration::from_millis(400),
            ));
        }
    }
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

/// The first habit whose name starts with `query`, or else contains it.
fn first_match(habits: &[Habit], query: &str) -> Option<usize> {
    let q = query.to_lowercase();
    if q.is_empty() {
        return None;
    }
    habits
        .iter()
        .position(|h| h.name.to_lowercase().starts_with(&q))
        .or_else(|| next_match(habits, query, 0))
}

/// The next habit from `from` on, wrapping around, whose name contains `query`.
fn next_match(habits: &[Habit], query: &str, from: usize) -> Option<usize> {
    let q = query.to_lowercase();
    let n = habits.len();
    (0..n)
        .map(|k| (from + k) % n)
        .find(|&i| !q.is_empty() && habits[i].name.to_lowercase().contains(&q))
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
        Constraint::Length(2),
    ])
    .areas(f.area());
    let mut hits = std::mem::take(&mut app.hits);
    hits.clear();
    draw_sky(f, sky, &app.garden, today);
    draw_garden(f, garden, app, today, &mut hits);
    draw_details(f, details, app, today, &mut hits);
    // A window on top takes the clicks from what is under it.
    let screen = f.area();
    match &app.mode {
        Mode::Journal { scroll } => {
            hits.clear();
            let area = garden.union(details).inner(Margin::new(4, 1));
            draw_journal(f, area, app, today, *scroll);
        }
        Mode::Review { ago, scroll } => {
            hits.clear();
            draw_review(f, sky.union(details), app, today, *ago, *scroll);
        }
        Mode::Help => {
            hits.clear();
            draw_help(f, screen);
        }
        Mode::Form(form) => {
            hits.clear();
            form::draw(f, screen, form, today, app.plant_style, &mut hits);
        }
        Mode::ConfirmDelete => {
            hits.clear();
            if let Some(h) = app.garden.habits.get(app.selected) {
                draw_confirm(f, screen, h, &mut hits);
            }
        }
        _ => {}
    }
    draw_footer(f, footer, app, &mut hits);
    app.hits = hits;
}

/// Asks before deleting, and offers archiving instead.
fn draw_confirm(f: &mut Frame, screen: Rect, h: &Habit, hits: &mut Vec<(Rect, Hit)>) {
    let days = h.done_days().count();
    let width = 58.min(screen.width);
    let height = 8.min(screen.height);
    let area = Rect::new(
        screen.x + (screen.width - width) / 2,
        screen.y + (screen.height - height) / 2,
        width,
        height,
    );
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(Color::LightRed))
        .title(" delete ");
    let inner = block.inner(area);
    f.render_widget(Clear, area);
    f.render_widget(block, area);
    let text = vec![
        Line::from(""),
        Line::from(vec![
            Span::raw(" Delete "),
            Span::styled(
                h.name.clone(),
                Style::default().add_modifier(Modifier::BOLD),
            ),
            Span::raw(format!(
                " and its {days} day{} of history?",
                if days == 1 { "" } else { "s" }
            )),
        ]),
        Line::styled(
            " Archiving puts it away and keeps the history.",
            Style::default().fg(Color::Gray),
        ),
    ];
    f.render_widget(Paragraph::new(text), inner);
    if inner.height < 5 {
        return;
    }
    let y = inner.y + 4;
    let mut x = inner.x + 1;
    for (label, code, style) in [
        (
            " y  delete ",
            KeyCode::Char('y'),
            Style::default().fg(Color::Black).bg(Color::LightRed),
        ),
        (
            " A  archive ",
            KeyCode::Char('A'),
            Style::default().fg(Color::Black).bg(Color::Yellow),
        ),
        (
            " n  keep it ",
            KeyCode::Char('n'),
            Style::default().fg(Color::Black).bg(Color::Gray),
        ),
    ] {
        let w = label.chars().count() as u16;
        if x + w > inner.right() {
            break;
        }
        let r = Rect::new(x, y, w, 1);
        f.render_widget(Paragraph::new(label).style(style), r);
        hits.push((r, Hit::Key(code)));
        x += w + 2;
    }
}

/// A plant grown to bloom, for the form's preview.
fn draw_preview(f: &mut Frame, area: Rect, habit: &Habit, style: PlantStyle) {
    if area.width < 4 || area.height < 3 {
        return;
    }
    let st = growth::Status {
        streak: 0,
        streak_unit: "d",
        missed: 0,
        health: Health::Thriving,
        stage: growth::Stage::Blooming,
    };
    let stem = Style::default().fg(health_color(st.health));
    let bloom = Style::default().fg(bloom_color(habit.species));
    let seed = creatures::name_seed(&habit.name);
    let [plant, soil, label] = Layout::vertical([
        Constraint::Min(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(area);
    match style {
        PlantStyle::LSystem => draw_lsystem(f, plant, habit, &st, seed, (stem, bloom, stem)),
        PlantStyle::Ascii => {
            let rows: Vec<Line> = art::plant(habit.species, st.stage)
                .iter()
                .map(|row| {
                    Line::from(
                        row.chars()
                            .map(|ch| {
                                let s = if "@O*o".contains(ch) { bloom } else { stem };
                                Span::styled(ch.to_string(), s)
                            })
                            .collect::<Vec<_>>(),
                    )
                    .centered()
                })
                .collect();
            let pad = plant.height.saturating_sub(rows.len() as u16);
            let at = Rect::new(plant.x, plant.y + pad, plant.width, plant.height - pad);
            f.render_widget(Paragraph::new(rows), at);
        }
    }
    f.render_widget(
        Paragraph::new("~".repeat(soil.width as usize))
            .style(Style::default().fg(Color::Rgb(150, 110, 70))),
        soil,
    );
    f.render_widget(
        Paragraph::new(
            Line::styled("in full bloom", Style::default().fg(Color::DarkGray)).centered(),
        ),
        label,
    );
}

/// Every key, grouped.
const HELP: &[(&str, &[(&str, &str)])] = &[
    (
        "tending",
        &[
            ("space / enter", "water (+1 for an amount)"),
            ("- / backspace", "unwater (-1)"),
            ("0-9", "type an amount, e.g. 12"),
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
            ("tab", "next plant"),
            ("/", "find a plant by name"),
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
    (
        "mouse",
        &[
            ("click", "select; click again to water"),
            ("right-click", "unwater"),
            ("wheel", "move between plants"),
            ("click a day", "in the 4-week strip: tend it"),
            ("click a key", "at the bottom: do it"),
        ],
    ),
];

fn draw_help(f: &mut Frame, screen: Rect) {
    // Two columns when there's room, one otherwise.
    let two = screen.width >= 100;
    let split = if two { 2 } else { HELP.len() };
    type Groups = [(&'static str, &'static [(&'static str, &'static str)])];
    let column = |groups: &'static Groups| -> Vec<Line<'static>> {
        let mut lines = Vec::new();
        for (i, (group, keys)) in groups.iter().enumerate() {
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
        lines
    };
    let left = column(&HELP[..split]);
    let right = column(&HELP[split..]);
    let col_w = 48;
    let height = (left.len().max(right.len()) as u16 + 2).min(screen.height);
    let width = (if two { col_w * 2 + 2 } else { col_w + 2 }).min(screen.width);
    let area = Rect::new(
        screen.x + (screen.width - width) / 2,
        screen.y + (screen.height - height) / 2,
        width,
        height,
    );
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .title(" keys · any key or click to close ")
        .padding(ratatui::widgets::Padding::horizontal(1));
    let inner = block.inner(area);
    f.render_widget(Clear, area);
    f.render_widget(block, area);
    let [l, r] =
        Layout::horizontal([Constraint::Length(col_w - 1), Constraint::Min(0)]).areas(inner);
    f.render_widget(Paragraph::new(left), if two { l } else { inner });
    if two {
        f.render_widget(Paragraph::new(right), r);
    }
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

fn draw_garden(
    f: &mut Frame,
    area: Rect,
    app: &mut App,
    today: NaiveDate,
    hits: &mut Vec<(Rect, Hit)>,
) {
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
        draw_starters(f, inner, app.selected, hits);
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
        let now = Instant::now();
        let playing: Vec<(Kind, f32)> = app
            .effects
            .iter()
            .filter(|e| e.habit == habit.name)
            .filter_map(|e| Some((e.kind, e.progress(now)?)))
            .collect();
        let scene = Scene {
            tick,
            visitors,
            butterfly: butterfly_on == Some(i),
            style: app.plant_style,
            flash: playing.first().map(|(k, _)| match k {
                Kind::Water => Color::LightCyan,
                Kind::Sparkle => Color::Yellow,
            }),
            dim: matches!(&app.mode, Mode::Find(q) if !q.is_empty()
                && !habit.name.to_lowercase().contains(&q.to_lowercase())),
        };
        draw_plant(f, cell, habit, i == app.selected, (today, day), scene);
        hits.push((cell, Hit::Plant(i)));
        // Effects play over the air and plant rows.
        let fx = Rect::new(
            cell.x + 1,
            cell.y + 1,
            cell.width.saturating_sub(2),
            (1 + PLANT_ROWS).min(cell.height.saturating_sub(2)),
        );
        let seed = creatures::name_seed(&habit.name);
        for (kind, t) in playing {
            effects::paint(f.buffer_mut(), fx, kind, t, seed);
        }
    }
}

/// An empty garden: habits to start with, picked with arrows or a click.
fn draw_starters(f: &mut Frame, area: Rect, selected: usize, hits: &mut Vec<(Rect, Hit)>) {
    let soil = Style::default().fg(Color::Rgb(120, 80, 40));
    let mut lines = vec![
        Line::from(""),
        Line::from(vec![
            Span::styled(
                "  Bare soil. ",
                Style::default().add_modifier(Modifier::BOLD),
            ),
            Span::raw("What would you like to grow? Each habit becomes a plant that grows"),
        ]),
        Line::from("  while you keep it up. Pick one to start, or plant your own."),
        Line::from(""),
    ];
    let top = area.y + lines.len() as u16;
    let mut rows: Vec<(String, String, String)> = STARTERS
        .iter()
        .map(|(n, s, g)| (n.to_string(), s.to_string(), g.to_string()))
        .collect();
    rows.push(("Something else…".into(), String::new(), String::new()));
    for (i, (name, schedule, goal)) in rows.iter().enumerate() {
        let on = i == selected;
        let species = if i < STARTERS.len() {
            Species::for_name(name).to_string()
        } else {
            String::new()
        };
        let style = if on {
            Style::default()
                .fg(Color::Black)
                .bg(Color::LightGreen)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default()
        };
        let goal = if goal.is_empty() && i < STARTERS.len() {
            "done or not".to_string()
        } else {
            goal.clone()
        };
        lines.push(Line::from(vec![
            Span::raw("  "),
            Span::styled(format!(" {} {name:<16}", if on { "▸" } else { " " }), style),
            Span::styled(
                format!(" {schedule:<10} {goal:<12} {species:<10}"),
                if on {
                    style
                } else {
                    Style::default().fg(Color::Gray)
                },
            ),
        ]));
        let y = top + i as u16;
        if y < area.bottom() {
            hits.push((Rect::new(area.x, y, area.width.min(64), 1), Hit::Starter(i)));
        }
    }
    lines.push(Line::from(""));
    lines.push(Line::styled(
        "  ↑↓ choose · enter or click to plant · you can change everything after",
        Style::default().fg(Color::DarkGray),
    ));
    lines.push(Line::from(""));
    lines.push(Line::styled("  ~".repeat(area.width as usize / 3), soil));
    f.render_widget(Paragraph::new(lines), area);
}

/// What is going on around a plant this frame.
#[derive(Clone, Copy)]
struct Scene {
    tick: u64,
    visitors: Visitors,
    butterfly: bool,
    style: PlantStyle,
    /// Border colour while an effect plays.
    flash: Option<Color>,
    /// Faded: it doesn't match what is being searched for.
    dim: bool,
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
    let border = if let Some(c) = scene.flash {
        Style::default().fg(c).add_modifier(Modifier::BOLD)
    } else if selected {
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

    let faded = Style::default().fg(Color::DarkGray);
    let stem = if scene.dim {
        faded
    } else {
        Style::default().fg(health_color(st.health))
    };
    let bloom = match st.health {
        _ if scene.dim => faded,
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
    let name_style = if scene.dim {
        faded
    } else if done {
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

fn draw_details(
    f: &mut Frame,
    area: Rect,
    app: &App,
    today: NaiveDate,
    hits: &mut Vec<(Rect, Hit)>,
) {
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
    let label = if app.back < days {
        "last 4 weeks "
    } else {
        "4 weeks      "
    };
    let mut strip = vec![Span::raw(label)];
    // Each day of the strip can be clicked to tend it.
    let strip_y = area.y + 1 + 2;
    let strip_x = area.x + 1 + label.len() as u16;
    // Slide the window back so the day being tended stays in it.
    let newest = (app.back - (days - 1)).max(0);
    for (x, back) in (strip_x..).zip((newest..newest + days).rev()) {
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
        if x < area.right().saturating_sub(1) && strip_y < area.bottom().saturating_sub(1) {
            hits.push((Rect::new(x, strip_y, 1, 1), Hit::Day(back)));
        }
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

/// Tips shown under the garden when there's no message, one at a time.
const TIPS: &[&str] = &[
    "Click a plant to select it, and click it again to water it.",
    "Right-click a plant to unwater it.",
    "Click a day in the 4-week strip to go back and tend it.",
    "Press / and type to find a plant by name.",
    "For a habit with a goal, type a number to set the amount: 1 2 makes 12.",
    "u undoes anything, even a delete. U redoes it.",
    "z pauses a habit while you're away: no streak is lost.",
    "Press e to change a habit's name, schedule, goal or plant.",
    "Press r on a Sunday for your weekly review.",
    "Press v to read back your notes.",
];

/// The keys that make sense right now: (key, what it does, the key it
/// presses when clicked).
fn chips(app: &App, today: NaiveDate) -> Vec<(&'static str, String, Option<KeyCode>)> {
    let key = |k: &'static str, what: &str, code: Option<KeyCode>| (k, what.to_string(), code);
    let ch = |c: char| Some(KeyCode::Char(c));
    match &app.mode {
        Mode::Normal if app.garden.habits.is_empty() => vec![
            key("↑↓", "choose", None),
            key("enter", "plant", Some(KeyCode::Enter)),
            key("a", "your own", ch('a')),
            key("?", "help", ch('?')),
            key("q", "quit", ch('q')),
        ],
        Mode::Normal => {
            let day = app.day(today);
            let mut v = Vec::new();
            if let Some(h) = app.garden.habits.get(app.selected) {
                if h.is_quantity() {
                    v.push(key("space", "+1", ch(' ')));
                    v.push(key("-", "−1", ch('-')));
                    v.push(key("0-9", "amount", None));
                } else if h.done_on(day) {
                    v.push(key("space", "unwater", ch(' ')));
                } else {
                    v.push(key("space", "water", ch(' ')));
                }
            }
            v.push(key("n", "note", ch('n')));
            v.push(key("[", "day before", ch('[')));
            if app.back > 0 {
                v.push(key("]", "day after", ch(']')));
                v.push(key("t", "today", ch('t')));
            }
            v.push(key("a", "add", ch('a')));
            v.push(key("e", "edit", ch('e')));
            v.push(key("/", "find", ch('/')));
            v.push(key("u", "undo", ch('u')));
            v.push(key("?", "all keys", ch('?')));
            v.push(key("q", "quit", ch('q')));
            v
        }
        Mode::Form(_) => vec![
            key("tab", "next field", Some(KeyCode::Tab)),
            key("←→", "choose", None),
            key("enter", "save", Some(KeyCode::Enter)),
            key("esc", "cancel", Some(KeyCode::Esc)),
        ],
        Mode::Journal { .. } => vec![
            key("↑↓", "scroll", None),
            key("esc", "close", Some(KeyCode::Esc)),
        ],
        Mode::Review { .. } => vec![
            key("←", "week before", Some(KeyCode::Left)),
            key("→", "week after", Some(KeyCode::Right)),
            key("↑↓", "scroll", None),
            key("esc", "close", Some(KeyCode::Esc)),
        ],
        Mode::Help => vec![key("esc", "close", Some(KeyCode::Esc))],
        Mode::ConfirmDelete => vec![
            key("y", "delete", ch('y')),
            key("A", "archive", ch('A')),
            key("n", "keep", ch('n')),
        ],
        Mode::Note(_) | Mode::Find(_) => vec![],
    }
}

fn draw_footer(f: &mut Frame, area: Rect, app: &App, hits: &mut Vec<(Rect, Hit)>) {
    let [top, bottom] =
        Layout::vertical([Constraint::Length(1), Constraint::Length(1)]).areas(area);
    let today = today();

    // The message of the moment, or a tip.
    let line = match &app.message {
        Some(m) => Line::from(vec![
            Span::styled(" ● ", Style::default().fg(Color::LightGreen)),
            Span::styled(m.clone(), Style::default().fg(Color::LightGreen)),
        ]),
        None if today.weekday() == chrono::Weekday::Sun && matches!(app.mode, Mode::Normal) => {
            Line::styled(
                " It's Sunday: press r for your weekly review.",
                Style::default().fg(Color::LightGreen),
            )
        }
        None if app.back > 0 && matches!(app.mode, Mode::Normal) => Line::from(vec![
            Span::styled(
                format!(" tending {} ", app.day(today).format("%a %-d %b")),
                Style::default().fg(Color::Black).bg(Color::Yellow),
            ),
            Span::styled(
                "  watering and notes go to this day · t for today",
                Style::default().fg(Color::Yellow),
            ),
        ]),
        None if matches!(app.mode, Mode::Normal) && !app.garden.habits.is_empty() => {
            let tip = TIPS[(app.started.elapsed().as_secs() / 12) as usize % TIPS.len()];
            Line::styled(format!(" tip: {tip}"), Style::default().fg(Color::DarkGray))
        }
        None => Line::raw(""),
    };
    f.render_widget(Paragraph::new(line), top);

    // Text being typed, or the keys as buttons.
    let accent = Style::default().fg(Color::Black).bg(Color::Green);
    let input = |label: &str, text: &str, help: String| {
        Line::from(vec![
            Span::styled(format!(" {label} "), accent),
            Span::raw(format!(" {text}█   ")),
            Span::styled(help, Style::default().fg(Color::DarkGray)),
        ])
    };
    match &app.mode {
        Mode::Note(text) => {
            let day = app.day(today);
            let whose = app
                .garden
                .habits
                .get(app.selected)
                .map(|h| format!("for {}{}", h.name, on_day(day, today)))
                .unwrap_or_default();
            let line = input("note", text, format!("{whose} · enter: save · esc: cancel"));
            f.render_widget(Paragraph::new(line), bottom);
            return;
        }
        Mode::Find(query) => {
            let found = app
                .garden
                .habits
                .iter()
                .filter(|h| {
                    !query.is_empty() && h.name.to_lowercase().contains(&query.to_lowercase())
                })
                .count();
            let help = match (query.is_empty(), found) {
                (true, _) => "type part of a name".to_string(),
                (false, 0) => "no plant has that in its name".to_string(),
                (false, 1) => "1 match · enter: done".to_string(),
                (false, n) => format!("{n} matches · tab: next · enter: done"),
            };
            f.render_widget(Paragraph::new(input("find", query, help)), bottom);
            return;
        }
        _ => {}
    }

    let mut items = chips(app, today);
    let width = |items: &[(&str, String, Option<KeyCode>)]| -> usize {
        items
            .iter()
            .map(|(k, w, _)| k.chars().count() + w.chars().count() + 5)
            .sum::<usize>()
            + 1
    };
    // Drop from the middle, keeping help and quit, until the row fits.
    while items.len() > 3 && width(&items) > bottom.width as usize {
        items.remove(items.len() - 3);
    }
    let key_style = Style::default().fg(Color::Black).bg(Color::Gray);
    let mut spans = vec![Span::raw(" ")];
    let mut x = bottom.x + 1;
    for (k, what, code) in items {
        let k_w = k.chars().count() as u16 + 2;
        let w = k_w + what.chars().count() as u16 + 3;
        spans.push(Span::styled(format!(" {k} "), key_style));
        spans.push(Span::styled(
            format!(" {what}  "),
            Style::default().fg(Color::Gray),
        ));
        if let Some(code) = code
            && x + w <= bottom.right()
        {
            hits.push((Rect::new(x, bottom.y, w - 2, 1), Hit::Key(code)));
        }
        x += w;
    }
    f.render_widget(Paragraph::new(Line::from(spans)), bottom);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    fn garden() -> Garden {
        let day = today() - Duration::days(40);
        let mut read = Habit::new("Read", Species::Tree, Schedule::Daily, day);
        let mut water = Habit::new("Drink water", Species::Fern, Schedule::Daily, day)
            .with_target(8, Some("glasses".into()));
        for k in 0..40 {
            let d = day + Duration::days(k);
            if k % 3 != 0 {
                read.set_amount(d, 1, None);
            }
            water.set_amount(d, (k % 9) as u32, None);
        }
        let gym = Habit::new("Gym", Species::Cactus, "3/week".parse().unwrap(), day);
        Garden::of(vec![read, water, gym])
    }

    fn render(app: &mut App, w: u16, h: u16) {
        let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
        term.draw(|f| draw(f, app)).unwrap();
    }

    fn key(app: &mut App, code: KeyCode) {
        // Keys may save: keep that away from the real garden file.
        let file = std::env::temp_dir().join("gardenly-ui-test.json");
        // SAFETY: tests in this module only read GARDEN_FILE.
        unsafe { std::env::set_var("GARDEN_FILE", &file) };
        handle_key(app, KeyEvent::from(code)).unwrap();
    }

    /// Every screen, at sizes from tiny to large, draws without panicking.
    #[test]
    fn every_screen_draws_at_any_size() {
        let sizes = [(20, 8), (40, 15), (80, 24), (120, 40), (200, 60)];
        let modes: Vec<fn() -> Mode> = vec![
            || Mode::Normal,
            || Mode::Form(Form::new()),
            || Mode::Find("re".into()),
            || Mode::Note("hello".into()),
            || Mode::Journal { scroll: 3 },
            || Mode::Review { ago: 1, scroll: 0 },
            || Mode::ConfirmDelete,
            || Mode::Help,
        ];
        for g in [garden(), Garden::default()] {
            for make in &modes {
                for &(w, h) in &sizes {
                    let mut app = App::new(g.clone());
                    app.mode = make();
                    app.back = 3;
                    app.effects.push(Effect::new("Read", Kind::Water));
                    app.effects.push(Effect::new("Read", Kind::Sparkle));
                    render(&mut app, w, h);
                    app.plant_style = PlantStyle::Ascii;
                    render(&mut app, w, h);
                }
            }
        }
    }

    #[test]
    fn clicks_select_then_water_and_buttons_press_keys() {
        let mut app = App::new(garden());
        render(&mut app, 120, 40);
        let plant = |app: &App, i: usize| {
            app.hits
                .iter()
                .find(|(_, h)| *h == Hit::Plant(i))
                .map(|(r, _)| (r.x + 2, r.y + 2))
                .unwrap()
        };
        let click = |app: &mut App, (column, row): (u16, u16)| {
            let file = std::env::temp_dir().join("gardenly-ui-test.json");
            unsafe { std::env::set_var("GARDEN_FILE", &file) };
            handle_mouse(
                app,
                MouseEvent {
                    kind: MouseEventKind::Down(MouseButton::Left),
                    column,
                    row,
                    modifiers: KeyModifiers::NONE,
                },
            )
            .unwrap();
        };
        let gym = plant(&app, 2);
        click(&mut app, gym);
        assert_eq!(app.selected, 2);
        assert!(!app.garden.habits[2].done_on(today()));
        click(&mut app, gym);
        assert!(app.garden.habits[2].done_on(today()));
        assert!(!app.effects.is_empty());

        // The "?" button in the footer opens help; a click outside closes it.
        render(&mut app, 120, 40);
        let help = app
            .hits
            .iter()
            .find(|(_, h)| *h == Hit::Key(KeyCode::Char('?')))
            .map(|(r, _)| (r.x, r.y))
            .unwrap();
        click(&mut app, help);
        assert!(matches!(app.mode, Mode::Help));
        render(&mut app, 120, 40);
        click(&mut app, (0, 0));
        assert!(matches!(app.mode, Mode::Normal));

        // Clicking a day in the strip tends that day.
        render(&mut app, 120, 40);
        let (r, _) = *app.hits.iter().find(|(_, h)| *h == Hit::Day(5)).unwrap();
        click(&mut app, (r.x, r.y));
        assert_eq!(app.back, 5);
    }

    #[test]
    fn starters_typing_numbers_finding_and_undo() {
        let mut app = App::new(Garden::default());
        // Down twice to "Exercise", enter opens the filled-in form, enter plants.
        key(&mut app, KeyCode::Down);
        key(&mut app, KeyCode::Down);
        key(&mut app, KeyCode::Enter);
        assert!(matches!(&app.mode, Mode::Form(f) if f.name == "Exercise"));
        key(&mut app, KeyCode::Enter);
        assert_eq!(app.garden.habits[0].name, "Exercise");
        assert_eq!(app.garden.habits[0].schedule.to_string(), "3/week");

        // Typed digits make one number for a quantity habit.
        let mut app = App::new(garden());
        app.selected = 1;
        key(&mut app, KeyCode::Char('1'));
        key(&mut app, KeyCode::Char('2'));
        assert_eq!(app.garden.habits[1].amount_on(today()), 12);
        key(&mut app, KeyCode::Char('u'));
        key(&mut app, KeyCode::Char('u'));
        assert_eq!(app.garden.habits[1].amount_on(today()), 0);

        // Find jumps to the first match and tab to the next.
        key(&mut app, KeyCode::Char('/'));
        for c in "r".chars() {
            key(&mut app, KeyCode::Char(c));
        }
        assert_eq!(app.selected, 0); // Read starts with r
        key(&mut app, KeyCode::Tab);
        assert_eq!(app.selected, 1); // Drink water contains r
        key(&mut app, KeyCode::Enter);
        assert!(matches!(app.mode, Mode::Normal));
    }
}
