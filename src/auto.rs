//! Auto-tracked habits: a habit with a git source waters itself on days you
//! made commits. Syncing only ever adds; it never removes a manual mark.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use chrono::{DateTime, Duration, Local, NaiveDate, NaiveTime, Timelike};

use crate::model::{Garden, Habit, Source};

/// What a sync did for one habit.
#[derive(Debug, Clone, Default)]
pub struct Report {
    pub habit: String,
    pub repos: usize,
    pub commits: usize,
    /// Days that became done because of this sync.
    pub newly_done: Vec<NaiveDate>,
    pub warnings: Vec<String>,
}

/// Fold commit times into the habit's log for days in `from..=today`.
/// A yes/no habit is done on any day with a commit; a quantity habit (e.g.
/// "3 commits") gets the day's commit count. Amounts only ever go up, so
/// syncing twice changes nothing. The finish time is the time of the commit
/// that reached the target. Returns the days that became done.
pub fn apply_commits(
    habit: &mut Habit,
    commits: &[DateTime<Local>],
    from: NaiveDate,
    today: NaiveDate,
) -> Vec<NaiveDate> {
    let mut by_day: BTreeMap<NaiveDate, Vec<NaiveTime>> = BTreeMap::new();
    for c in commits {
        let day = c.date_naive();
        if day >= from && day <= today {
            by_day.entry(day).or_default().push(minute(c.time()));
        }
    }
    let mut newly_done = Vec::new();
    for (day, mut times) in by_day {
        times.sort();
        let want = if habit.is_quantity() {
            times.len() as u32
        } else {
            habit.target
        };
        let was_done = habit.done_on(day);
        if want > habit.amount_on(day) {
            let reached = times.get(habit.target as usize - 1).copied();
            habit.set_amount(day, want, reached);
        }
        if !was_done && habit.done_on(day) {
            newly_done.push(day);
        }
    }
    newly_done
}

fn minute(t: NaiveTime) -> NaiveTime {
    t.with_second(0)
        .and_then(|t| t.with_nanosecond(0))
        .unwrap_or(t)
}

/// Sync every auto-tracked habit. Returns one report per such habit.
pub fn sync(garden: &mut Garden, today: NaiveDate) -> Vec<Report> {
    garden
        .habits
        .iter_mut()
        .filter_map(|h| sync_habit(h, today))
        .collect()
}

fn sync_habit(h: &mut Habit, today: NaiveDate) -> Option<Report> {
    let auto = h.auto.as_ref()?;
    // Start a day before the last sync to catch commits made late that day.
    let from = auto
        .last_sync
        .map(|d| d - Duration::days(1))
        .unwrap_or(h.created)
        .max(h.created);
    let Source::GitCommits {
        repos,
        roots,
        author,
    } = &auto.source;
    let mut report = Report {
        habit: h.name.clone(),
        ..Default::default()
    };
    let mut commits = Vec::new();
    for repo in discover(repos, roots, &mut report.warnings) {
        match git_commits(&repo, author.as_deref(), from) {
            Ok((found, warning)) => {
                report.repos += 1;
                commits.extend(found);
                report.warnings.extend(warning);
            }
            Err(e) => report.warnings.push(format!("{}: {e}", repo.display())),
        }
    }
    report.commits = commits
        .iter()
        .filter(|c| c.date_naive() >= from && c.date_naive() <= today)
        .count();
    report.newly_done = apply_commits(h, &commits, from, today);
    if let Some(auto) = h.auto.as_mut() {
        auto.last_sync = Some(today);
    }
    Some(report)
}

/// The listed repositories plus any found directly inside the roots.
fn discover(repos: &[PathBuf], roots: &[PathBuf], warnings: &mut Vec<String>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = repos.to_vec();
    for root in roots {
        match std::fs::read_dir(root) {
            Ok(entries) => {
                let mut found: Vec<PathBuf> = entries
                    .filter_map(|e| e.ok().map(|e| e.path()))
                    .filter(|p| p.join(".git").exists())
                    .collect();
                found.sort();
                out.extend(found);
            }
            Err(e) => warnings.push(format!("{}: {e}", root.display())),
        }
    }
    out.sort();
    out.dedup();
    out
}

fn git(repo: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .map_err(|e| format!("could not run git: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        Err(err
            .lines()
            .next()
            .unwrap_or("git failed")
            .trim()
            .to_string())
    }
}

/// Whether `path` is inside a git repository.
pub fn is_repo(path: &Path) -> bool {
    git(path, &["rev-parse", "--git-dir"]).is_ok()
}

/// Author dates of non-merge commits on any branch since `from`, by `author`
/// or else the repository's user.email. Also returns a warning when no author
/// could be determined and every commit is being counted.
fn git_commits(
    repo: &Path,
    author: Option<&str>,
    from: NaiveDate,
) -> Result<(Vec<DateTime<Local>>, Option<String>), String> {
    let configured;
    let author = match author {
        Some(a) => Some(a),
        None => {
            configured = git(repo, &["config", "user.email"]).unwrap_or_default();
            Some(configured.trim()).filter(|a| !a.is_empty())
        }
    };
    let warning = author.is_none().then(|| {
        format!(
            "{}: no user.email configured, so counting everyone's commits",
            repo.display()
        )
    });
    // --since (on committer dates) only limits how far back git walks; the
    // author dates it returns are filtered to the window again by the caller.
    let since = format!("--since={from} 00:00");
    let mut args = vec![
        "log",
        "--all",
        "--no-merges",
        "--format=%aI",
        since.as_str(),
    ];
    let author_arg;
    if let Some(a) = author {
        author_arg = format!("--author={a}");
        args.push("--fixed-strings");
        args.push(&author_arg);
    }
    let text = git(repo, &args)?;
    let commits = text
        .lines()
        .filter_map(|l| DateTime::parse_from_rfc3339(l.trim()).ok())
        .map(|t| t.with_timezone(&Local))
        .collect();
    Ok((commits, warning))
}

/// Expand a leading `~` and make the path absolute.
pub fn expand(path: &str) -> PathBuf {
    let p = match path.strip_prefix("~") {
        Some(rest) => dirs::home_dir()
            .map(|h| h.join(rest.trim_start_matches('/')))
            .unwrap_or_else(|| PathBuf::from(path)),
        None => PathBuf::from(path),
    };
    let full = std::fs::canonicalize(&p).unwrap_or(p);
    // Windows canonical paths are verbatim (`\\?\C:\...`), which git and
    // people don't expect: drop the prefix for ordinary drive paths.
    #[cfg(windows)]
    if let Some(rest) = full.to_str().and_then(|s| s.strip_prefix(r"\\?\"))
        && !rest.starts_with("UNC\\")
    {
        return PathBuf::from(rest);
    }
    full
}

/// "git commits in gardenly and 2 more", for listings.
pub fn describe(source: &Source) -> String {
    let Source::GitCommits { repos, roots, .. } = source;
    let names: Vec<String> = repos
        .iter()
        .chain(roots.iter())
        .map(|p| {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| p.display().to_string());
            if roots.contains(p) {
                format!("{name}/*")
            } else {
                name
            }
        })
        .collect();
    match names.as_slice() {
        [] => "git commits".into(),
        [one] => format!("git commits in {one}"),
        [first, rest @ ..] => format!("git commits in {first} and {} more", rest.len()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Auto, Species};
    use crate::schedule::Schedule;
    use chrono::TimeZone;

    fn d(m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, m, day).unwrap()
    }

    fn at(day: NaiveDate, h: u32, m: u32) -> DateTime<Local> {
        Local
            .from_local_datetime(&day.and_hms_opt(h, m, 0).unwrap())
            .single()
            .unwrap()
    }

    #[test]
    fn plain_habit_is_done_on_commit_days() {
        let mut h = Habit::new("Code", Species::Tree, Schedule::Daily, d(12, 1));
        let commits = [
            at(d(12, 2), 16, 5),
            at(d(12, 2), 9, 30),
            at(d(12, 4), 23, 59),
        ];
        let newly = apply_commits(&mut h, &commits, d(12, 1), d(12, 7));
        assert_eq!(newly, vec![d(12, 2), d(12, 4)]);
        assert_eq!(h.amount_on(d(12, 2)), 1);
        // The first commit of the day is when it was done.
        assert_eq!(h.log[&d(12, 2)].done_at, NaiveTime::from_hms_opt(9, 30, 0));
        // Syncing again changes nothing.
        assert!(apply_commits(&mut h, &commits, d(12, 1), d(12, 7)).is_empty());
    }

    #[test]
    fn quantity_habit_counts_commits() {
        let mut h =
            Habit::new("Code", Species::Tree, Schedule::Daily, d(12, 1)).with_target(3, None);
        let day = d(12, 3);
        let two = [at(day, 9, 0), at(day, 11, 0)];
        assert!(apply_commits(&mut h, &two, d(12, 1), d(12, 7)).is_empty());
        assert_eq!(h.amount_on(day), 2);
        let three = [at(day, 9, 0), at(day, 11, 0), at(day, 14, 20)];
        assert_eq!(apply_commits(&mut h, &three, d(12, 1), d(12, 7)), vec![day]);
        assert_eq!(h.log[&day].done_at, NaiveTime::from_hms_opt(14, 20, 0));
    }

    #[test]
    fn never_lowers_manual_marks_or_leaves_the_window() {
        let mut h =
            Habit::new("Code", Species::Tree, Schedule::Daily, d(12, 1)).with_target(3, None);
        h.add_amount(d(12, 3), 5, None);
        h.add_note(d(12, 3), "pairing day");
        let commits = [
            at(d(12, 3), 10, 0),
            at(d(11, 28), 10, 0),
            at(d(12, 8), 10, 0),
        ];
        assert!(apply_commits(&mut h, &commits, d(12, 1), d(12, 7)).is_empty());
        assert_eq!(h.amount_on(d(12, 3)), 5);
        assert_eq!(h.log[&d(12, 3)].notes, vec!["pairing day"]);
        assert_eq!(h.log.len(), 1);
    }

    #[test]
    fn describes_sources() {
        let s = Source::GitCommits {
            repos: vec!["/x/gardenly".into()],
            roots: vec!["/home/me/code".into()],
            author: None,
        };
        assert_eq!(describe(&s), "git commits in gardenly and 1 more");
        let s = Source::GitCommits {
            repos: vec![],
            roots: vec!["/home/me/code".into()],
            author: None,
        };
        assert_eq!(describe(&s), "git commits in code/*");
    }

    /// A scratch git repository with commits at chosen times.
    struct TempRepo(PathBuf);

    impl TempRepo {
        fn new(name: &str) -> TempRepo {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "gardenly-test-{}-{nanos}/{name}",
                std::process::id()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            let repo = TempRepo(dir);
            repo.run(&["init", "-q"], None);
            repo.run(&["config", "user.email", "me@example.com"], None);
            repo.run(&["config", "user.name", "Me"], None);
            repo
        }

        fn run(&self, args: &[&str], date: Option<&str>) {
            let mut cmd = Command::new("git");
            cmd.arg("-C").arg(&self.0).args(args);
            if let Some(date) = date {
                cmd.env("GIT_AUTHOR_DATE", date)
                    .env("GIT_COMMITTER_DATE", date);
            }
            let out = cmd.output().unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
        }

        fn commit(&self, when: DateTime<Local>, email: &str) {
            let date = when.to_rfc3339();
            self.run(
                &[
                    "-c",
                    &format!("user.email={email}"),
                    "commit",
                    "-q",
                    "--allow-empty",
                    "-m",
                    "work",
                ],
                Some(&date),
            );
        }
    }

    impl Drop for TempRepo {
        fn drop(&mut self) {
            if let Some(parent) = self.0.parent() {
                let _ = std::fs::remove_dir_all(parent);
            }
        }
    }

    #[test]
    fn syncs_from_a_real_repository() {
        let today = Local::now().date_naive();
        let repo = TempRepo::new("project");
        let two_days_ago = today - Duration::days(2);
        // Oldest first, like a real history: `git log --since` stops walking
        // at the first commit older than the cutoff.
        repo.commit(at(today - Duration::days(20), 12, 0), "me@example.com");
        repo.commit(at(two_days_ago, 10, 15), "me@example.com");
        repo.commit(at(two_days_ago, 16, 40), "me@example.com");
        repo.commit(at(today - Duration::days(1), 12, 0), "someone@else.com");

        let mut h = Habit::new(
            "Code",
            Species::Tree,
            Schedule::Daily,
            today - Duration::days(7),
        );
        h.auto = Some(Auto {
            source: Source::GitCommits {
                repos: vec![],
                roots: vec![repo.0.parent().unwrap().to_path_buf()],
                author: None,
            },
            last_sync: None,
        });
        let mut g = Garden::of(vec![h]);
        let reports = sync(&mut g, today);
        let r = &reports[0];
        assert_eq!((r.repos, r.commits), (1, 2), "{r:?}");
        assert!(r.warnings.is_empty(), "{:?}", r.warnings);
        assert_eq!(r.newly_done, vec![two_days_ago]);
        let h = &g.habits[0];
        assert!(!h.done_on(today - Duration::days(1))); // someone else's commit
        assert!(!h.done_on(today - Duration::days(20))); // before the habit existed
        assert_eq!(
            h.log[&two_days_ago].done_at,
            NaiveTime::from_hms_opt(10, 15, 0)
        );
        assert_eq!(h.auto.as_ref().unwrap().last_sync, Some(today));

        // An explicit author overrides user.email.
        if let Some(Auto {
            source: Source::GitCommits { author, .. },
            last_sync,
        }) = g.habits[0].auto.as_mut()
        {
            *author = Some("someone@else.com".into());
            *last_sync = None;
        }
        let r = &sync(&mut g, today)[0];
        assert_eq!(r.newly_done, vec![today - Duration::days(1)]);
    }

    #[test]
    fn missing_repository_is_a_warning_not_an_error() {
        let mut h = Habit::new("Code", Species::Tree, Schedule::Daily, d(12, 1));
        h.auto = Some(Auto {
            source: Source::GitCommits {
                repos: vec!["/definitely/not/a/repo".into()],
                roots: vec![],
                author: None,
            },
            last_sync: None,
        });
        let mut g = Garden::of(vec![h]);
        let r = &sync(&mut g, d(12, 7))[0];
        assert_eq!(r.repos, 0);
        assert_eq!(r.warnings.len(), 1);
        assert!(!is_repo(Path::new("/definitely/not/a/repo")));
    }
}
