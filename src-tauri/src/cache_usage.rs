//! Cache ownership and logical payload sizes (not reclaimable disk blocks).
use cap_fs_ext::{DirExt, MetadataExt};
use cap_std::{ambient_authority, fs::Dir};
use serde::Serialize;
use std::{collections::HashSet, ffi::OsStr, io, path::Path};
use tauri::Manager;

#[derive(Serialize)]
pub(crate) struct Entry {
    id: &'static str,
    label: &'static str,
    group: &'static str,
    bytes: u64,
    #[serde(rename = "retainedReason", skip_serializing_if = "Option::is_none")]
    retained_reason: Option<&'static str>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Usage {
    entries: Vec<Entry>,
    total_bytes: u64,
}

type Seen = HashSet<(u64, u64)>;

// Only the platform-provided parent is trusted (e.g. Android's /sdcard alias).
// Open each owned component relative to an open directory, never following links.
fn owner(path: &Path) -> io::Result<Option<Dir>> {
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let base = match Dir::open_ambient_dir(parent, ambient_authority()) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        other => other?,
    };
    child(&base, path.file_name().ok_or(io::ErrorKind::InvalidInput)?)
}

fn child(dir: &Dir, name: &OsStr) -> io::Result<Option<Dir>> {
    match dir.symlink_metadata(name) {
        Ok(m) if m.is_dir() && !m.file_type().is_symlink() => dir.open_dir_nofollow(name).map(Some),
        Ok(_) => Ok(None),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn files(dir: &Dir, seen: &mut Seen, recurse: bool, accept: fn(&OsStr) -> bool) -> io::Result<u64> {
    let mut bytes = 0;
    for entry in dir.entries()? {
        let name = entry?.file_name();
        let m = match dir.symlink_metadata(&name) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            other => other?,
        };
        if m.file_type().is_symlink() { continue; }
        if m.is_dir() && recurse {
            bytes += files(&dir.open_dir_nofollow(&name)?, seen, true, accept)?;
        } else if m.is_file() && accept(&name) {
            // Windows file identity requires handle-derived metadata.
            #[cfg(windows)]
            let m = {
                use cap_fs_ext::{FollowSymlinks, OpenOptionsFollowExt};
                let mut options = cap_std::fs::OpenOptions::new();
                options.read(true).follow(FollowSymlinks::No);
                dir.open_with(&name, &options)?.metadata()?
            };
            if seen.insert((m.dev(), m.ino())) { bytes += m.len(); }
        }
    }
    Ok(bytes)
}

fn tree(base: Option<&Dir>, name: &str, seen: &mut Seen) -> io::Result<u64> {
    if let Some(base) = base {
        if let Some(dir) = child(base, name.as_ref())? { return files(&dir, seen, true, |_| true); }
    }
    Ok(0)
}

#[path = "cache_safety.rs"]
mod cache_safety;

fn plugin_bytes(staging: &Dir, id: &str, seen: &mut Seen) -> io::Result<u64> {
    let Some(dir) = child(staging, id.as_ref())? else { return Ok(0) };
    let mut bytes = 0;
    for entry in dir.entries()? {
        let name = entry?.file_name();
        let Some(name) = name.to_str() else { continue };
        if cache_safety::owned_stage(id, name) { bytes += tree(Some(&dir), name, seen)?; }
    }
    Ok(bytes)
}

fn artwork(name: &OsStr) -> bool {
    crate::covers::stored_hash(name).is_some()
}

fn waveform_bytes(db: &rusqlite::Connection) -> rusqlite::Result<u64> {
    // Demo mode has an in-memory library. Do not attribute RAM or the whole app.db.
    if db.path().unwrap_or("").is_empty() { return Ok(0); }
    db.query_row("SELECT COALESCE(SUM(length(samples)), 0) FROM track_waveforms", [], |r| r.get::<_, i64>(0)).map(|bytes| bytes as u64)
}

#[tauri::command]
pub(crate) async fn get_cache_usage(app: tauri::AppHandle, library: tauri::State<'_, crate::library::LibraryState>, plugins: tauri::State<'_, crate::plugins::PluginState>) -> Result<Usage, String> {
    cache_operation(app, library, plugins, None).await
}

fn validate_target(target: &str) -> Result<(), String> {
    match target {
        "all" | "artwork" | "waveforms" | "player.soulseek" | "player.youtube" | "webview" => Ok(()),
        #[cfg(target_os = "android")]
        "updates" => Ok(()),
        _ => Err("Unknown cache target".into()),
    }
}

#[tauri::command]
pub(crate) async fn clear_cache(app: tauri::AppHandle, library: tauri::State<'_, crate::library::LibraryState>, plugins: tauri::State<'_, crate::plugins::PluginState>, target: String) -> Result<Usage, String> {
    validate_target(&target)?;
    cache_operation(app, library, plugins, Some(target)).await
}

async fn cache_operation(app: tauri::AppHandle, library: tauri::State<'_, crate::library::LibraryState>, plugins: tauri::State<'_, crate::plugins::PluginState>, target: Option<String>) -> Result<Usage, String> {
    let library_path = library.data_dir.clone();
    let plugin_path = plugins.root.clone();
    let data_path = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let cache_path = app.path().app_cache_dir().map_err(|e| e.to_string())?;
    let db = library.conn();
    tauri::async_runtime::spawn_blocking(move || -> Result<Usage, Box<dyn std::error::Error + Send + Sync>> {
        let data = owner(&data_path)?;
        let library = if library_path.parent() == Some(data_path.as_path()) {
            data.as_ref().map(|dir| child(dir, library_path.file_name().unwrap())).transpose()?.flatten()
        } else {
            owner(&library_path)?
        };
        // plugin-system is app-data-owned; don't reopen through a linked app-data root.
        let staging = if let Some(data) = &data {
            let plugin_name = plugin_path.strip_prefix(&data_path)?;
            if plugin_name.components().count() != 1 { return Err("Unexpected plugin root".into()); }
            child(data, plugin_name.as_os_str())?.map(|dir| child(&dir, "staging".as_ref())).transpose()?.flatten()
        } else { None };
        let selected = |id: &str| target.as_deref().is_some_and(|t| t == "all" || t == id);
        let mut seen = Seen::new();
        let mut entries = Vec::new();
        let mut add = |group, id, label, bytes, retained_reason| entries.push(Entry {
            group, id, label, bytes, retained_reason,
        });
        let mut covers = 0;
        if let Some(base) = &library {
            let path = crate::covers::store_dir(&library_path);
            if let Some(dir) = child(base, path.file_name().unwrap())? {
                if selected("artwork") {
                    let db = db.lock().map_err(|_| "Library database unavailable")?;
                    crate::covers::purge_unused(&db, &dir)?;
                }
                covers = files(&dir, &mut seen, false, artwork)?;
            }
        }
        add("player", "artwork", "Artwork", covers, None);
        let waves = {
            let db = db.lock().map_err(|_| "Library database unavailable")?;
            if selected("waveforms") { crate::waveform_cache::purge(&db)?; }
            waveform_bytes(&db)?
        };
        add("player", "waveforms", "Waveforms", waves, None);
        for (id, label) in [("player.soulseek", "Soulseek"), ("player.youtube", "YouTube")] {
            let state = app.state::<crate::plugins::PluginState>();
            let available = state.with_inactive_cache(id, || -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
                if selected(id) {
                    if let Some(staging) = &staging {
                        let db = db.lock().map_err(|_| "Library database unavailable")?;
                        let playback = app.state::<crate::playback::PlaybackState>().current_file_path();
                        let keep = cache_safety::protected(&db, &library_path, playback)?;
                        cache_safety::purge(staging, &plugin_path.join("staging"), id, &keep)?;
                    }
                }
                Ok(())
            })?.transpose()?.is_some();
            let mut bytes = if let Some(dir) = &staging { plugin_bytes(dir, id, &mut seen)? } else { 0 };
            if id == "player.soulseek" {
                for root in [library.as_ref(), data.as_ref()] {
                    for name in [".soulseek-cover-cache", ".soulseek-preview-cache"] { bytes += tree(root, name, &mut seen)?; }
                }
            }
            add("plugin", id, label, bytes, if available { None } else { cache_safety::retention_reason(id) });
        }
        if let Some(cache) = owner(&cache_path)? {
            if let Some(webkit) = child(&cache, "WebKit".as_ref())? {
                add("player", "webview", "WebView network cache", tree(Some(&webkit), "NetworkCache", &mut seen)?, cache_safety::retention_reason("webview"));
            }
            #[cfg(target_os = "android")]
            add("player", "updates", "Update downloads", tree(Some(&cache), "catalog-apks", &mut seen)? + tree(Some(&cache), "self-update", &mut seen)?, cache_safety::retention_reason("updates"));
        }
        Ok(Usage { total_bytes: entries.iter().map(|e| e.bytes).sum(), entries })
    }).await.map_err(|e| e.to_string())?.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staging_is_attributed_by_owner_and_format_not_filename_alone() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for path in ["player.soulseek/preview-12", "player.soulseek/diagnostics", "player.youtube/youtube-2-3", "player.youtube/preview-12", "player.youtube/youtube-backup"] {
            std::fs::create_dir_all(root.join(path)).unwrap();
            std::fs::write(root.join(path).join("file"), b"abc").unwrap();
        }
        std::fs::hard_link(root.join("player.soulseek/preview-12/file"), root.join("player.youtube/youtube-2-3/alias")).unwrap();
        #[cfg(unix)] {
            use std::os::unix::fs::symlink;
            symlink(root, root.join("player.soulseek/preview-12/cycle")).unwrap();
            symlink(root.join("player.soulseek/diagnostics"), root.join("player.soulseek/covers")).unwrap();
        }
        let staging = owner(root).unwrap().unwrap();
        let mut seen = Seen::new();
        assert_eq!(plugin_bytes(&staging, "player.soulseek", &mut seen).unwrap(), 3);
        assert_eq!(plugin_bytes(&staging, "player.youtube", &mut seen).unwrap(), 3);
        assert!(!artwork("cover.jpg".as_ref()));
        assert!(artwork(format!("{}-512.jpg", "a".repeat(64)).as_ref()));
    }

    #[test]
    fn targets_are_ids_not_paths() {
        for id in ["all", "artwork", "waveforms", "player.youtube", "player.soulseek", "webview"] {
            assert!(validate_target(id).is_ok());
        }
        for id in ["", "ALL", "../waveforms", "/tmp", "player.unknown", "all/"] {
            assert!(validate_target(id).is_err());
        }
    }

    #[test]
    fn waveform_usage_counts_only_persisted_sample_payloads() {
        let tmp = tempfile::tempdir().unwrap();
        let db = rusqlite::Connection::open(tmp.path().join("app.db")).unwrap();
        db.execute_batch("CREATE TABLE track_waveforms(identity TEXT, samples BLOB); INSERT INTO track_waveforms VALUES ('longer than the samples', X'010203'), ('failed', NULL)").unwrap();
        assert_eq!(waveform_bytes(&db).unwrap(), 3);
        assert_eq!(waveform_bytes(&rusqlite::Connection::open_in_memory().unwrap()).unwrap(), 0);
    }
}
