//! JSON persistence. The garden lives at `$GARDEN_FILE` if set, else in the
//! platform data dir (e.g. `~/.local/share/gardenly/garden.json`).

use std::fs;
use std::path::PathBuf;

use anyhow::{Context, Result};

use crate::model::Garden;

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
        Ok(text) => serde_json::from_str(&text)
            .with_context(|| format!("could not parse {}", path.display())),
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
    let tmp = path.with_extension("json.tmp");
    let text = serde_json::to_string_pretty(garden)?;
    fs::write(&tmp, text).with_context(|| format!("could not write {}", tmp.display()))?;
    fs::rename(&tmp, &path).with_context(|| format!("could not replace {}", path.display()))?;
    Ok(())
}
