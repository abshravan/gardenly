//! The dialog for planting or editing a habit: four fields, with presets
//! to pick from and a preview of the plant.

use chrono::NaiveDate;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};

use super::{Hit, PlantStyle};
use crate::model::{self, Garden, Habit, Species};
use crate::schedule::Schedule;

pub const NAME: usize = 0;
pub const SCHEDULE: usize = 1;
pub const GOAL: usize = 2;
pub const PLANT: usize = 3;
const FIELDS: usize = 4;
const LABELS: [&str; FIELDS] = ["name", "schedule", "goal", "plant"];

/// Schedules offered by ← →. Any other schedule can be typed.
const SCHEDULES: &[&str] = &[
    "daily",
    "weekdays",
    "weekends",
    "mon,wed,fri",
    "tue,thu",
    "2/week",
    "3/week",
    "4/week",
    "5/week",
];
/// Goals offered by ← →; empty is a plain done/not done habit.
const GOALS: &[&str] = &[
    "",
    "8 glasses",
    "20 pages",
    "10 minutes",
    "30 minutes",
    "10000 steps",
];

/// Habits offered when the garden is empty: name, schedule, goal.
pub const STARTERS: &[(&str, &str, &str)] = &[
    ("Read", "daily", "20 pages"),
    ("Drink water", "daily", "8 glasses"),
    ("Exercise", "3/week", ""),
    ("Meditate", "daily", "10 minutes"),
    ("Journal", "weekdays", ""),
    ("Stretch", "daily", ""),
    ("Code", "weekdays", ""),
];

pub struct Form {
    /// The habit being edited, or None for a new one.
    pub editing: Option<usize>,
    pub field: usize,
    pub name: String,
    pub schedule: String,
    pub goal: String,
    /// None: picked from the name.
    pub species: Option<Species>,
    pub error: Option<String>,
}

/// A valid form, ready to plant.
pub struct Planted {
    pub name: String,
    pub schedule: Schedule,
    pub target: u32,
    pub unit: Option<String>,
    pub species: Species,
}

pub enum Outcome {
    Open,
    Cancel,
    Save(Planted),
}

impl Form {
    pub fn new() -> Form {
        Form {
            editing: None,
            field: NAME,
            name: String::new(),
            schedule: "daily".into(),
            goal: String::new(),
            species: None,
            error: None,
        }
    }

    /// A new habit filled in from `STARTERS[i]`.
    pub fn starter(i: usize) -> Form {
        let (name, schedule, goal) = STARTERS[i];
        Form {
            name: name.into(),
            schedule: schedule.into(),
            goal: goal.into(),
            ..Form::new()
        }
    }

    pub fn edit(i: usize, h: &Habit) -> Form {
        Form {
            editing: Some(i),
            field: NAME,
            name: h.name.clone(),
            schedule: h.schedule.to_string(),
            goal: goal_text(h),
            species: Some(h.species),
            error: None,
        }
    }

    pub fn key(&mut self, key: KeyEvent, garden: &Garden) -> Outcome {
        self.error = None;
        match key.code {
            KeyCode::Esc => return Outcome::Cancel,
            KeyCode::Enter => match self.validate(garden) {
                Ok(p) => return Outcome::Save(p),
                Err((field, e)) => {
                    self.field = field;
                    self.error = Some(e);
                }
            },
            KeyCode::Tab | KeyCode::Down => self.field = (self.field + 1) % FIELDS,
            KeyCode::BackTab | KeyCode::Up => self.field = (self.field + FIELDS - 1) % FIELDS,
            KeyCode::Left => self.cycle(-1),
            KeyCode::Right => self.cycle(1),
            KeyCode::Backspace => match self.text_mut() {
                Some(t) => {
                    t.pop();
                }
                None => self.species = None,
            },
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                if let Some(t) = self.text_mut() {
                    t.clear();
                }
            }
            KeyCode::Char(c) => match self.text_mut() {
                Some(t) => t.push(c),
                None if c == ' ' => self.cycle(1),
                None => {}
            },
            _ => {}
        }
        Outcome::Open
    }

    fn text_mut(&mut self) -> Option<&mut String> {
        match self.field {
            NAME => Some(&mut self.name),
            SCHEDULE => Some(&mut self.schedule),
            GOAL => Some(&mut self.goal),
            _ => None,
        }
    }

    /// Step through the presets of the current field.
    pub fn cycle(&mut self, dir: isize) {
        match self.field {
            SCHEDULE => self.schedule = step(SCHEDULES, &self.schedule, dir),
            GOAL => self.goal = step(GOALS, &self.goal, dir),
            PLANT => {
                let options: Vec<Option<Species>> = std::iter::once(None)
                    .chain(Species::ALL.iter().copied().map(Some))
                    .collect();
                let i = options.iter().position(|o| *o == self.species).unwrap_or(0) as isize;
                let n = options.len() as isize;
                self.species = options[(i + dir).rem_euclid(n) as usize];
            }
            _ => {}
        }
    }

    pub fn species(&self) -> Species {
        self.species
            .unwrap_or_else(|| Species::for_name(self.name.trim()))
    }

    /// The habit to plant, or the field that's wrong and why.
    pub fn validate(&self, garden: &Garden) -> Result<Planted, (usize, String)> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err((NAME, "Give the habit a name.".into()));
        }
        let same = self
            .editing
            .and_then(|i| garden.habits.get(i))
            .is_some_and(|h| h.name.eq_ignore_ascii_case(name));
        if !same && garden.name_taken(name) {
            return Err((NAME, format!("There's already a habit called '{name}'.")));
        }
        let schedule = if self.schedule.trim().is_empty() {
            Schedule::Daily
        } else {
            self.schedule.parse().map_err(|e| (SCHEDULE, e))?
        };
        let (target, unit) = model::parse_target(&self.goal).map_err(|e| (GOAL, e))?;
        Ok(Planted {
            name: name.to_string(),
            schedule,
            target,
            unit,
            species: self.species(),
        })
    }
}

/// The next or previous preset after `current` (the first one if it's not a preset).
fn step(list: &[&str], current: &str, dir: isize) -> String {
    let n = list.len() as isize;
    let next = match list
        .iter()
        .position(|s| s.eq_ignore_ascii_case(current.trim()))
    {
        Some(i) => (i as isize + dir).rem_euclid(n),
        None if dir > 0 => 0,
        None => n - 1,
    };
    list[next as usize].to_string()
}

/// The goal as the form shows it: "8 glasses", or empty for done/not done.
pub fn goal_text(h: &Habit) -> String {
    match (&h.unit, h.is_quantity()) {
        (Some(u), _) => format!("{} {u}", h.target),
        (None, true) => h.target.to_string(),
        _ => String::new(),
    }
}

/// What the focused field takes.
fn hint(field: usize) -> &'static str {
    match field {
        NAME => "What will you do? Reading, Walk the dog, Floss…",
        SCHEDULE => "← → for presets, or type: daily, weekdays, mon,wed, 3/week",
        GOAL => "← → for presets, or type an amount like 8 glasses. Empty: just done or not.",
        _ => "← → or space to choose. auto picks one from the name.",
    }
}

pub fn draw(
    f: &mut Frame,
    screen: Rect,
    form: &Form,
    today: NaiveDate,
    style: PlantStyle,
    hits: &mut Vec<(Rect, Hit)>,
) {
    let width = 72.min(screen.width);
    let height = 17.min(screen.height);
    let area = Rect::new(
        screen.x + (screen.width - width) / 2,
        screen.y + (screen.height - height) / 2,
        width,
        height,
    );
    let title = match form.editing {
        Some(_) => " edit habit ",
        None => " plant a new habit ",
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(Color::LightGreen))
        .title(Span::styled(
            title,
            Style::default()
                .fg(Color::LightGreen)
                .add_modifier(Modifier::BOLD),
        ));
    let inner = block.inner(area);
    f.render_widget(Clear, area);
    f.render_widget(block, area);
    if inner.width < 20 || inner.height < 10 {
        return;
    }

    // Fields on the left, the plant preview on the right.
    let preview_w = 18.min(inner.width / 3);
    let fields_w = inner.width - preview_w - 1;
    let label_w = 11;
    let accent = Style::default()
        .fg(Color::LightGreen)
        .add_modifier(Modifier::BOLD);
    let dim = Style::default().fg(Color::Gray);
    for (i, name) in LABELS.iter().enumerate() {
        let y = inner.y + 1 + i as u16 * 2;
        let focused = form.field == i;
        let row = Rect::new(inner.x, y, fields_w, 1);
        let label = Span::styled(
            format!(
                "{} {:<w$}",
                if focused { "▸" } else { " " },
                name,
                w = label_w - 2
            ),
            if focused { accent } else { dim },
        );
        let value_style = if focused {
            Style::default().fg(Color::White).bg(Color::Rgb(40, 50, 40))
        } else {
            Style::default().fg(Color::White)
        };
        let value_w = (fields_w as usize).saturating_sub(label_w + 4);
        let mut spans = vec![label];
        match i {
            PLANT => {
                let text = match form.species {
                    Some(s) => s.to_string(),
                    None => format!("auto · {}", form.species()),
                };
                let arrows = Style::default().fg(if focused {
                    Color::LightGreen
                } else {
                    Color::DarkGray
                });
                spans.push(Span::styled("◂ ", arrows));
                spans.push(Span::styled(format!("{text:<16}"), value_style));
                spans.push(Span::styled(" ▸", arrows));
                // The arrows step through the choices when clicked.
                hits.push((
                    Rect::new(inner.x + label_w as u16, y, 2, 1),
                    Hit::Step(i, -1),
                ));
                hits.push((
                    Rect::new(inner.x + label_w as u16 + 18, y, 2, 1),
                    Hit::Step(i, 1),
                ));
            }
            _ => {
                let text = match i {
                    NAME => &form.name,
                    SCHEDULE => &form.schedule,
                    _ => &form.goal,
                };
                let shown = if text.is_empty() && !focused {
                    match i {
                        GOAL => "none: done or not".to_string(),
                        _ => String::new(),
                    }
                } else {
                    text.clone()
                };
                // Keep the end of a long value, where the cursor is, in view.
                let len = shown.chars().count();
                let shown: String = shown
                    .chars()
                    .skip(len.saturating_sub(value_w - 1))
                    .collect();
                let cursor = if focused { "█" } else { "" };
                let style = if text.is_empty() && !focused {
                    Style::default().fg(Color::DarkGray)
                } else {
                    value_style
                };
                spans.push(Span::styled(format!("{shown}{cursor}"), style));
                if i != NAME && focused {
                    spans.push(Span::styled("  ◂ ▸", Style::default().fg(Color::DarkGray)));
                }
            }
        }
        f.render_widget(Paragraph::new(Line::from(spans)), row);
        hits.push((row, Hit::Field(i)));
    }

    // Under the fields: help for the focused one, then what will be planted
    // or what's wrong.
    let y = inner.y + 1 + FIELDS as u16 * 2;
    let hint_area = Rect::new(inner.x + 2, y, fields_w.saturating_sub(2), 2);
    f.render_widget(
        Paragraph::new(hint(form.field))
            .style(
                Style::default()
                    .fg(Color::Gray)
                    .add_modifier(Modifier::ITALIC),
            )
            .wrap(ratatui::widgets::Wrap { trim: true }),
        hint_area,
    );
    let status = match &form.error {
        Some(e) => Line::styled(format!("✗ {e}"), Style::default().fg(Color::LightRed)),
        None => match summary(form) {
            Ok(s) => Line::styled(format!("→ {s}"), Style::default().fg(Color::LightGreen)),
            Err(e) => Line::styled(format!("✗ {e}"), Style::default().fg(Color::LightRed)),
        },
    };
    f.render_widget(
        Paragraph::new(status),
        Rect::new(inner.x + 2, y + 2, fields_w.saturating_sub(2), 1),
    );

    // Buttons.
    let by = inner.bottom() - 1;
    let save = match form.editing {
        Some(_) => " enter  save ",
        None => " enter  plant it ",
    };
    let cancel = " esc  cancel ";
    let save_rect = Rect::new(inner.x + 2, by, save.chars().count() as u16, 1);
    let cancel_rect = Rect::new(save_rect.right() + 2, by, cancel.chars().count() as u16, 1);
    f.render_widget(
        Paragraph::new(save).style(
            Style::default()
                .fg(Color::Black)
                .bg(Color::LightGreen)
                .add_modifier(Modifier::BOLD),
        ),
        save_rect,
    );
    f.render_widget(
        Paragraph::new(cancel).style(Style::default().fg(Color::Black).bg(Color::Gray)),
        cancel_rect,
    );
    hits.push((save_rect, Hit::Key(KeyCode::Enter)));
    hits.push((cancel_rect, Hit::Key(KeyCode::Esc)));
    let tip = "tab: next field";
    if cancel_rect.right() + 2 + tip.len() as u16 <= inner.x + fields_w {
        f.render_widget(
            Paragraph::new(tip).style(Style::default().fg(Color::DarkGray)),
            Rect::new(cancel_rect.right() + 2, by, tip.len() as u16, 1),
        );
    }

    // The plant it will grow into.
    let px = inner.x + fields_w + 1;
    let preview = Rect::new(px, inner.y, preview_w, inner.height.saturating_sub(2));
    let name = if form.name.trim().is_empty() {
        "?"
    } else {
        form.name.trim()
    };
    let habit = Habit::new(name, form.species(), Schedule::Daily, today);
    super::draw_preview(f, preview, &habit, style);
}

/// "weekdays · 8 glasses a day · a fern", or what doesn't parse.
fn summary(form: &Form) -> Result<String, String> {
    let schedule: Schedule = if form.schedule.trim().is_empty() {
        Schedule::Daily
    } else {
        form.schedule.parse()?
    };
    let (target, unit) = model::parse_target(&form.goal)?;
    let goal = match (unit, target) {
        (Some(u), t) => format!("{t} {u} a day"),
        (None, 1) => "done or not".into(),
        (None, t) => format!("{t} a day"),
    };
    Ok(format!("{schedule} · {goal} · a {}", form.species()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(form: &mut Form, garden: &Garden, codes: &[KeyCode]) -> Option<Planted> {
        let mut saved = None;
        for &c in codes {
            if let Outcome::Save(p) = form.key(KeyEvent::from(c), garden) {
                saved = Some(p);
            }
        }
        saved
    }

    fn typed(s: &str) -> Vec<KeyCode> {
        s.chars().map(KeyCode::Char).collect()
    }

    #[test]
    fn a_name_and_enter_is_enough() {
        let garden = Garden::default();
        let mut form = Form::new();
        let mut keys = typed("Walk");
        keys.push(KeyCode::Enter);
        let p = press(&mut form, &garden, &keys).expect("saved");
        assert_eq!(p.name, "Walk");
        assert_eq!(p.schedule, Schedule::Daily);
        assert_eq!((p.target, p.unit), (1, None));
        assert_eq!(p.species, Species::for_name("Walk"));
    }

    #[test]
    fn arrows_pick_presets_and_errors_focus_the_field() {
        let garden = Garden::default();
        let mut form = Form::new();
        // Empty name: refused, focus stays on the name.
        assert!(press(&mut form, &garden, &[KeyCode::Tab, KeyCode::Enter]).is_none());
        assert_eq!(form.field, NAME);
        assert!(form.error.is_some());

        let mut keys = typed("Water");
        // schedule: daily → weekdays; goal: none → 8 glasses; plant: auto → fern.
        keys.extend([KeyCode::Tab, KeyCode::Right, KeyCode::Tab, KeyCode::Right]);
        keys.extend([KeyCode::Tab, KeyCode::Right, KeyCode::Enter]);
        let p = press(&mut form, &garden, &keys).expect("saved");
        assert_eq!(p.schedule.to_string(), "weekdays");
        assert_eq!((p.target, p.unit.as_deref()), (8, Some("glasses")));
        assert_eq!(p.species, Species::ALL[0]);

        // Left from the first preset wraps to the last.
        let mut form = Form::new();
        form.field = SCHEDULE;
        form.cycle(-1);
        assert_eq!(form.schedule, "5/week");
        // A typed schedule that doesn't parse sends you back to it.
        form.name = "Run".into();
        form.schedule = "sometimes".into();
        assert!(press(&mut form, &garden, &[KeyCode::Enter]).is_none());
        assert_eq!(form.field, SCHEDULE);
    }

    #[test]
    fn editing_keeps_its_own_name_but_not_anothers() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        let garden = Garden::of(vec![
            Habit::new("Read", Species::Tree, Schedule::Daily, day),
            Habit::new("Run", Species::Fern, Schedule::Daily, day),
        ]);
        let mut form = Form::edit(0, &garden.habits[0]);
        assert_eq!(form.species, Some(Species::Tree));
        assert!(form.validate(&garden).is_ok());
        form.name = "run".into();
        assert_eq!(form.validate(&garden).err().map(|e| e.0), Some(NAME));
        let mut form = Form::new();
        form.name = "READ".into();
        assert!(form.validate(&garden).is_err());
    }
}
