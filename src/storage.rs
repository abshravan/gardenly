//! JSON persistence. The garden lives at `$GARDEN_FILE` if set, else in the
//! platform data dir (e.g. `~/.local/share/gardenly/garden.json`).

use std::fs;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};

use crate::model::Garden;

/// File format written by this version. 1 stored plain `completions` dates;
/// 2 stores a `log` of entries with amounts, notes and times; 3 adds `auto`
/// sources such as git commits; 4 adds `pauses` and `archived` habits. Older files still load: the habit
/// deserializer converts them. Older binaries refuse newer files instead of
/// silently dropping fields they don't know.
pub const FORMAT_VERSION: u32 = 4;

#[derive(serde::Serialize)]
struct File<'a> {
    version: u32,
    #[serde(flatten)]
    garden: &'a Garden,
}

pub fn garden_path() -> Result<PathBuf> {
    if let Some(p) = std::env::var_os("GARDEN_FILE") {
        return Ok(PathBuf::from(p));
    }
    let dir = dirs::data_dir().context("could not find a data directory; set GARDEN_FILE")?;
    Ok(dir.join("gardenly").join("garden.json"))
}

/// Load the garden; a missing file is an empty garden.
pub fn load() -> Result<Garden> {
    let path = garden_path()?;
    match fs::read_to_string(&path) {
        Ok(text) => {
            #[derive(serde::Deserialize)]
            struct Version {
                #[serde(default)]
                version: u32,
            }
            let v: Version = serde_json::from_str(&text)
                .with_context(|| format!("could not parse {}", path.display()))?;
            if v.version > FORMAT_VERSION {
                bail!(
                    "{} was written by a newer version of garden (format {}); please upgrade",
                    path.display(),
                    v.version
                );
            }
            serde_json::from_str(&text)
                .with_context(|| format!("could not parse {}", path.display()))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Garden::default()),
        Err(e) => Err(e).with_context(|| format!("could not read {}", path.display())),
    }
}

/// Write atomically (temp file + rename) so a crash never truncates the garden.
pub fn save(garden: &Garden) -> Result<()> {
    let path = garden_path()?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).with_context(|| format!("could not create {}", dir.display()))?;
    }
    // A temp file of its own, so two saves at once (the garden open while a
    // prompt syncs, say) can't rename each other's file away.
    static SAVES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = SAVES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = path.with_extension(format!("json.{}-{n}.tmp", std::process::id()));
    let text = serde_json::to_string_pretty(&File {
        version: FORMAT_VERSION,
        garden,
    })?;
    fs::write(&tmp, text).with_context(|| format!("could not write {}", tmp.display()))?;
    fs::rename(&tmp, &path).with_context(|| {
        let _ = fs::remove_file(&tmp);
        format!("could not replace {}", path.display())
    })?;
    Ok(())
}
