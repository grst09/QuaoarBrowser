//! Session persistence as JSON. Writes go to a temp file and are renamed into
//! place so a crash mid-write never corrupts the saved session.

use std::{fs, io, path::Path};

use crate::workspace::Workspace;

pub fn save(ws: &Workspace, path: &Path) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let json = serde_json::to_vec_pretty(ws).map_err(io::Error::other)?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json)?;
    fs::rename(tmp, path)
}

/// Loads a saved workspace, or returns a fresh one if none exists yet.
pub fn load(path: &Path) -> io::Result<Workspace> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Workspace::new()),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let dir = std::env::temp_dir().join(format!("quaoar-core-test-{}", std::process::id()));
        let path = dir.join("session.json");

        assert_eq!(load(&path).unwrap(), Workspace::new());

        let mut ws = Workspace::new();
        let a = ws.open_tab("https://a.example", 0);
        ws.pin_tab(a).unwrap();
        ws.add_space("Work", "💼", "#0090ff");
        save(&ws, &path).unwrap();

        let loaded = load(&path).unwrap();
        assert_eq!(loaded, ws);
        // Ids keep incrementing after a reload instead of colliding.
        let mut loaded = loaded;
        let b = loaded.open_tab("https://b.example", 1);
        let max_space = loaded.spaces.iter().map(|s| s.id.0).max().unwrap();
        assert!(b.0 > a.0 && b.0 > max_space);

        fs::remove_dir_all(dir).unwrap();
    }
}
