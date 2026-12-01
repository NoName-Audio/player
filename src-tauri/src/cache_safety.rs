//! Cache accounting identifies the owner, not whether that owner has released a file.

/// Recognize a direct staging child for inventory. Not a deletion predicate.
pub(super) fn owned_stage(id: &str, name: &str) -> bool {
    fn numbered(s: &str) -> bool {
        !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit())
    }
    match id {
        "player.youtube" => name
            .strip_prefix("youtube-")
            .and_then(|s| s.split_once('-'))
            .is_some_and(|(pid, serial)| numbered(pid) && numbered(serial)),
        "player.soulseek" => name == "covers" || name.strip_prefix("preview-").is_some_and(numbered),
        _ => false,
    }
}

use cap_std::fs::Dir;
use std::{collections::HashSet, io, path::{Path, PathBuf}};

type Error = Box<dyn std::error::Error + Send + Sync>;

pub(super) fn protected(db: &rusqlite::Connection, library: &Path, playback: Option<PathBuf>) -> Result<HashSet<PathBuf>, Error> {
    let mut paths = HashSet::new();
    let mut add = |p: PathBuf| -> io::Result<()> {
        match p.canonicalize() {
            Ok(resolved) => { paths.insert(resolved); }
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
        Ok(())
    };
    if let Some(p) = playback { add(p)?; }
    let mut stmt = db.prepare("SELECT path FROM tracks UNION SELECT source_path FROM tracks WHERE source_path IS NOT NULL AND source_path != ''")?;
    for row in stmt.query_map([], |r| r.get::<_, String>(0))? { add(library.join(row?))?; }
    Ok(paths)
}

// Operate only on direct, regular payload files. Never recursively unlink an
// unexpected directory, follow links, or remove a registered library source.
fn payloads(dir: &Dir, path: &Path, keep: &HashSet<PathBuf>, accept: impl Fn(&Path) -> bool) -> io::Result<()> {
    for entry in dir.entries()? {
        let name = entry?.file_name();
        if !dir.symlink_metadata(&name)?.is_file() || !accept(Path::new(&name)) { continue; }
        if !keep.contains(&path.join(&name).canonicalize()?) { dir.remove_file(name)?; }
    }
    Ok(())
}

pub(super) fn purge(staging: &Dir, root: &Path, id: &str, keep: &HashSet<PathBuf>) -> io::Result<()> {
    let Some(owner) = super::child(staging, id.as_ref())? else { return Ok(()) };
    for entry in owner.entries()? {
        let name = entry?.file_name();
        let Some(n) = name.to_str() else { continue };
        if !owned_stage(id, n) { continue; }
        let Some(dir) = super::child(&owner, &name)? else { continue };
        let path = root.join(id).join(&name);
        if id == "player.youtube" {
            if dir.symlink_metadata(".download-complete").is_ok_and(|m| m.is_file() && m.len() == 0) {
                payloads(&dir, &path, keep, |n| n == Path::new("audio.webm"))?;
            }
        } else if n == "covers" {
            for entry in dir.entries()? {
                let hash = entry?.file_name();
                if !hash.to_str().is_some_and(crate::covers::is_hash) { continue; }
                if let Some(bucket) = super::child(&dir, &hash)? {
                    payloads(&bucket, &path.join(hash), keep, |_| true)?;
                }
            }
        } else {
            payloads(&dir, &path, keep, |_| true)?;
        }
    }
    Ok(())
}

/// Additional veto for recognized categories. `None` does not authorize removal:
/// the caller must still explicitly allowlist a purge implementation for the ID.
pub(super) fn retention_reason(id: &str) -> Option<&'static str> {
    match id {
        "player.youtube" | "player.soulseek" => Some("Disable this plugin and restart Player before clearing its media cache."),
        // Android's installers can consume a FileProvider URI asynchronously.
        "updates" => Some("Downloaded packages are managed by the updater and installer."),
        // Filesystem removal bypasses WebKit's live index and open handles.
        "webview" => Some("The running WebView manages its own network cache."),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completed_staging_only_preserves_library_playback_and_incomplete_downloads() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mut files = Vec::new();
        for i in 0..4 {
            let stage = root.join(format!("player.youtube/youtube-1-{i}"));
            std::fs::create_dir_all(&stage).unwrap();
            if i != 3 { std::fs::write(stage.join(".download-complete"), b"").unwrap(); }
            let audio = stage.join("audio.webm");
            std::fs::write(&audio, b"sample").unwrap();
            files.push(audio);
        }
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE tracks(path TEXT, source_path TEXT)").unwrap();
        db.execute("INSERT INTO tracks VALUES ('logical', ?1)", [files[1].to_str().unwrap()]).unwrap();
        let keep = protected(&db, root, Some(files[2].clone())).unwrap();
        purge(&super::super::owner(root).unwrap().unwrap(), root, "player.youtube", &keep).unwrap();
        assert!(!files[0].exists());
        assert!(files[1..].iter().all(|f| f.is_file()));
    }

    #[test]
    fn ownership_does_not_make_media_purgeable() {
        for (id, name) in [("player.youtube", "youtube-12-34"), ("player.soulseek", "preview-123"), ("player.soulseek", "covers")] {
            assert!(owned_stage(id, name));
            assert!(retention_reason(id).is_some());
        }
        assert!(!owned_stage("player.soulseek", "youtube-12-34"));
        assert!(!owned_stage("player.youtube", "youtube--34"));
        assert!(!owned_stage("player.soulseek", "preview-12/other"));
        assert!(retention_reason("webview").is_some());
        assert!(retention_reason("updates").is_some());
    }
}
