# Terminal Garden 🌱

A habit tracker for the terminal where every habit is a plant. Keep a habit and
its plant grows; skip it and the plant wilts. Built with
[ratatui](https://ratatui.rs).

```
╭ Terminal Garden · Mon 7 Dec · partly cloudy · 73% kept · 12:04 ───────────╮
│                     \ | /                                                 │
│                    -- O --.--.                                            │
│                     / | .(    ).                                          │
│                        (___.__)_)                                         │
╰───────────────────────────────────────────────────────────────────────────╯
╭ garden ───────────────────────────────────────────────────────────────────╮
│╭─────────────╮╭─────────────╮┏━━━━━━━━━━━━━┓╭─────────────╮               │
││             ││             │┃   (@) (@)   ┃│             │               │
││      .      ││             │┃    \(@)/    ┃│      _      │               │
││      |      ││     \ /     │┃     \|/     ┃│     | |     │               │
││     \|      ││      |      │┃      |      ┃│     | |     │               │
││≈≈≈≈≈≈≈≈≈≈≈≈≈││~~~~~~~~~~~~~│┃~~~~~~~~~~~~~┃│~~~~~~~~~~~~~│               │
││   Reading   ││  Exercise   │┃  Meditate   ┃│   Journal   │               │
││    ✓ 7d     ││    ○ 0wk    │┃    ○ 40d    ┃│    ○ 0d     │               │
│╰─────────────╯╰─────────────╯┗━━━━━━━━━━━━━┛╰─────────────╯               │
```

## Install

```bash
cargo install --path .
```

This installs a binary called `garden`.

## Use

Run `garden` with no arguments to open the garden.

| Key            | Action                              |
| -------------- | ----------------------------------- |
| `←↑↓→` / `hjkl`| Move between plants                 |
| `space`/`enter`| Water: mark done, or +1 for a quantity habit |
| `-`            | Undo: unmark, or −1 for a quantity habit |
| `n`            | Write a journal note for today      |
| `v`            | View the plant's journal            |
| `r`            | Weekly review (`←→` changes week)   |
| `a`            | Plant a new habit                   |
| `s`            | Cycle the plant's species           |
| `d`            | Remove the plant (asks to confirm)  |
| `q` / `esc`    | Quit                                |

### From the command line

You don't need to open the TUI to log a habit. Any unique part of the name
works.

```bash
garden add "Reading"                       # daily, species picked from the name
garden add "Exercise" -s 3/week --species tree
garden add "Code" -s weekdays
garden add "Journal" -s mon,wed,fri
garden water read                          # mark done today
garden water read code                     # several at once
garden water read --yesterday              # or --date 2026-12-01
garden water read -m "ran 5k, felt great"  # with a journal note
garden unwater read
garden list                                # streaks and health
garden remove journal
garden path                                # where the data file lives
```

### Quantity habits

Give a habit a daily target to measure it in amounts instead of yes/no:

```bash
garden add "Water" --target "8 glasses"    # or: -t 8 -u glasses
garden water water                         # +1 glass
garden water water -n 3                    # +3 glasses
garden unwater water                       # -1 glass
```

The tile's soil darkens as you go, and the details panel shows a watering-can
gauge (`today 5/8 glasses ━━━━━━───`). A day counts toward streaks once it hits
the target. Partial days still help the plant grow at half rate, so hitting the
full target grows it more.

### Journal

Attach a one-line note to any day's entry. Notes are kept even if you later
unmark the day.

```bash
garden water run -m "ran 5k, felt great"
garden note read "starting a new book"     # a note without marking anything
garden note walk --yesterday rainy but went anyway
garden journal                             # all notes from the last 30 days
garden journal read --days 365
```

```
Mon 7 Dec 2026
  ✓ Reading 22:04  finished Dune
                   starting Children of Dune next
  · Water   7/8 glasses  hot day, thirsty
```

Marks made live also record the time the habit was finished, shown in the journal
and the details panel. A future time-of-day view will build on this. In the TUI,
`n` writes a note for the selected plant and `v` opens its journal.

### Auto-tracked habits: git commits

A habit can water itself on days you commit code:

```bash
garden add "Code" --git ~/code/my-project              # one repository
garden add "Code" --git-root ~/code                    # every repo in ~/code
garden add "Code" --git-root ~/code --backfill 30      # and count the last 30 days
garden auto "Code" --git ~/code/other                  # make an existing habit auto-tracked
garden auto "Code" --off                               # stop (history stays)
garden sync                                            # sync now
```

* **What counts:** non-merge commits on any branch, authored by you. By default
  "you" is each repository's `user.email`; `--author` overrides it.
  `--git-root` folders are re-scanned at every sync, so new projects count
  automatically.
* **When it syncs:** when the TUI opens, every 5 minutes while it's open, and
  before `list`, `review` and `journal`. `garden status` doesn't run git unless
  you pass `--sync`, which keeps the prompt fast.
* **Only ever adds:** a sync waters days and records the time of the commit
  that did it, but never removes a manual mark. You can still water an
  auto-tracked habit by hand, say on a day of code review with no commits.
* **Quantity targets:** give the habit a target (`--target "3 commits"`) and it
  counts commits per day instead of yes/no.

To sync the moment you commit, add a post-commit hook to a repository. This
overwrites any existing `post-commit` hook, so check first:

```bash
printf '#!/bin/sh\ngarden sync --quiet >/dev/null 2>&1 &\n' > .git/hooks/post-commit
chmod +x .git/hooks/post-commit
```

### Weekly review

`garden review` (or `r` in the TUI) recaps a week. On Sundays it shows the week
ending today; on other days it shows last week. Use `--ago 0` for this week so far
or `--ago 2` for two weeks back.

```
Week of Mon 30 Nov – Sun 6 Dec  ·  62% kept

  habit    M T W T F S S   kept   growth             best day
  Reading  ● ● ● ● ● · ●   6/7    blooming           Tue   1 note
  Code     ● ● · ● ● · ·   4/5    blooming           Tue
  Gym      ● · ● · ● · ·   3/3    mature             Mon   1 note
  Water    ● ◐ ◐ ● ● ● ●   5/7    blooming           Wed   53 glasses
  Floss    · · · · · · ·   0/7    ↓ withered         Tue

Kept every day: Gym
Wilting: Floss  (a little water brings them back)
Your best day lately: Wednesday

When you water
           0     3     6     9     12    15    18    21
  Reading  · · · · · · · · · · · · · · · · · · · · · ▓▓██·   usually around 10pm
  Code     · · · · · · · · · · · · · ████▓▓██· · · · · · ·   usually around 2pm
  Gym      · · · · · · ▓▓██· · · · · · · · · · · · · · · ·   usually around 7am
```

* **The dot strip:** `●` done, `◐` partly done (quantity habits), red `·` missed,
  dim `·` a rest day.
* **Growth:** whether the plant grew a stage that week, or ended it wilting.
* **Best day:** the weekday each habit was most reliably done over the last 12
  weeks. Below the table is the same for the whole garden.
* **When you water:** an hour-of-day heatmap built from the times recorded when
  you mark habits live. Each row is shaded relative to that habit's busiest
  hour. After 3 timed completions it guesses when you *usually* do the habit,
  treating neighbouring hours as the same time, so 21:50 and 22:10 agree.

Mid-week the header counts what's done so far instead of a percentage, because
weekly targets are still open. On Sundays, the TUI's footer reminds you the
review is ready.

### Schedules

Plants only expect water on their scheduled days, so rest days never wilt them.

| Schedule              | Meaning                                       | Streak in |
| --------------------- | --------------------------------------------- | --------- |
| `daily`               | Every day                                     | days      |
| `weekdays`/`weekends` | Mon–Fri, or Sat–Sun                           | days      |
| `mon,wed,fri`         | Only those days                               | days      |
| `3/week` (or `3x`)    | Any 3 days in each Monday–Sunday week         | weeks     |

Today never counts as a miss: the day isn't over yet. A `3/week` habit is judged
when the week ends. During the week it turns *thirsty* once there aren't enough
days left to reach the target.

### Growth and health

* **Size** comes from lifetime completions: seed → sprout (1) → young (3) →
  mature (10) → blooming (30). Plants never shrink.
* **Health** comes from recent misses: one missed day makes a plant *thirsty*,
  2–3 make it *wilting*, and 4+ leave it *withered*. Watering it brings it straight
  back. A missed week wilts an N-per-week plant. Keep a 7-day (or 4-week) streak
  and the plant is *thriving*.

### Visitors

The garden has creatures in it. Rewards:

* **Butterfly** `ʚiɞ`: everything due today is done. It flutters from plant
  to plant.
* **Bees** `ɛ8`: at least 3 plants are blooming and healthy. They hover over
  those blooms.
* **Bird** `('>`: a plant keeps a 30-day streak (5 weeks for N-per-week
  habits). The bird nests there.

And a gentle warning:

* **Bugs** `ж`: a wilting plant gets a bug, and a withered one gets two. Water
  it and the bugs leave. `garden water` tells you when it chases them away.

### The sky

* **Weather** shows how consistent your whole garden was over the past 7 days:
  sunny (≥80%), partly cloudy, cloudy, or rain (<30%).
* **Day and night** follow your clock: sunrise, sun, sunset, then moon and stars.
  To preview another hour, run `GARDEN_HOUR=22 garden`.

## Shell prompt widget

`garden status` prints a one-line summary that's fast enough for a prompt:

```bash
garden status              # 🌱 2/5   (🌸 when everything due is done, 🥀 if a plant is wilting)
garden status -f plain     # garden 2/5 !1
garden status -f json      # {"done":2,"due":3,"total":5,"wilting":1}
```

It prints nothing when the garden is empty.

**Starship** (`~/.config/starship.toml`):

```toml
[custom.garden]
command = "garden status"
when = "command -v garden"
format = "[$output]($style) "
style = "green"
```

**Bash**:

```bash
PS1='$(garden status 2>/dev/null) '"$PS1"
```

**Zsh**:

```zsh
setopt PROMPT_SUBST
PROMPT='$(garden status 2>/dev/null) '"$PROMPT"
```

## Data

Habits are stored as JSON in your platform data directory (on Linux,
`~/.local/share/gardenly/garden.json`). Set `GARDEN_FILE` to use a different
file, for example one kept in a synced folder. Writes are atomic.

The file carries a format `version`. Version 2 stores a `log` per habit: for each
day, the amount, any notes, and the time it was done. Version 3 adds `auto`
sources. Files from earlier
versions, which stored a plain list of dates, are converted automatically when
loaded and rewritten in the new format the next time you change something. If a
file comes from a newer version of garden, it is refused rather than overwritten.

## Development

```bash
cargo test
```

Growth, health, schedules and weather are pure functions of dates, so they are
unit tested in `src/growth.rs`, `src/schedule.rs`, `src/creatures.rs`,
`src/model.rs` (including loading the original file format), `src/journal.rs`,
`src/insights.rs` and `src/auto.rs`. The git tests create throwaway
repositories, so `git` must be installed.

## Roadmap

Done: flexible schedules, CLI logging, shell prompt widget, weather, day/night
cycle, creatures as rewards, pests for neglect, quantity habits, journal notes
with timestamps, weekly review, time-of-day heatmap, git auto-tracking, tests
for growth logic.

Next ideas: more auto-tracking sources (a notes folder, fitness exports), a
correlation finder, L-system procedural plants, and SSH visit mode.
