use std::collections::{HashSet, VecDeque};

use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager};

use crate::library::{LibraryState, Track};
use crate::playback::{PlaybackState, PlaybackStatus};

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", rename_all_fields = "camelCase")]
pub(crate) enum QueuePage {
    Library { query: String },
    RegularPlaylist { playlist_id: i64 },
    SmartPlaylist { rules_json: String, match_mode: String },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct QueueStart {
    ids: Vec<i64>,
    index: usize,
    page: Option<QueuePage>,
    include_duplicates: bool,
    autoplay: bool,
    position: f64,
    shuffled: bool,
    repeat: u8,
    record_history: bool,
    source: QueueSource,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
enum QueueSource {
    Recent,
    Library,
    Playlist,
    Plugin,
}

pub(crate) struct Queue {
    ids: Vec<i64>,
    current: usize,
    upcoming: VecDeque<usize>,
    ordered_tail: usize,
    history: Vec<usize>,
    seen: HashSet<i64>,
    page: Option<QueuePage>,
    offset: usize,
    include_duplicates: bool,
    shuffled: bool,
    repeat: u8,
    record_history: bool,
    pub(crate) source_id: u64,
    source: QueueSource,
}

impl Queue {
    #[cfg(target_os = "android")]
    pub(crate) fn has_next(&self) -> bool { !self.upcoming.is_empty() }

    fn refill(&mut self, library: &LibraryState, limit: usize) -> Result<(), String> {
        if self.repeat == 2 {
            self.upcoming.resize(5, self.current);
            return Ok(());
        }
        while self.upcoming.len() < limit {
            let last = self.upcoming.back().copied().unwrap_or(self.current);
            let next = if self.shuffled { self.pick_shuffled(last) } else {
                self.ids.get(self.ordered_tail + 1).map(|_| self.ordered_tail + 1)
            };
            if let Some(next) = next {
                if !self.shuffled { self.ordered_tail = next; }
                self.upcoming.push_back(next);
                continue;
            }
            if let Some(page) = &self.page {
                let size = 50;
                let offset = self.offset;
                let duplicates = self.include_duplicates;
                let page = match page {
                    QueuePage::Library { query } => library.tracks_page(query, size, offset, duplicates),
                    QueuePage::RegularPlaylist { playlist_id } => library.playlist_tracks_page(*playlist_id, size, offset, duplicates),
                    QueuePage::SmartPlaylist { rules_json, match_mode } => library.smart_playlist_tracks_page(rules_json, match_mode, size, offset, duplicates),
                }.map_err(|error| error.to_string())?;
                self.offset += page.tracks.len();
                if !page.has_more || page.tracks.is_empty() { self.page = None; }
                self.ids.extend(page.tracks.into_iter().map(|track| track.id));
                continue;
            }
            if self.repeat != 1 { break; }
            // Repeat-all has no end. Show at most one cycle beyond the normal preview.
            if self.upcoming.len() >= self.ids.len().max(5) { break; }
            if self.shuffled {
                self.seen.clear();
                if self.ids.iter().any(|id| *id != self.ids[last]) { self.seen.insert(self.ids[last]); }
            } else {
                self.ordered_tail = 0;
                self.upcoming.push_back(0);
            }
        }
        Ok(())
    }

    fn pick_shuffled(&mut self, last: usize) -> Option<usize> {
        // Sample without replacement by track ID, not playlist row.
        let mut pick = None;
        let mut count = 0;
        let mut eligible = HashSet::new();
        for (index, id) in self.ids.iter().copied().enumerate() {
            if id == self.ids[last] || self.seen.contains(&id) || !eligible.insert(id) { continue; }
            count += 1;
            if fastrand::usize(0..count) == 0 { pick = Some(index); }
        }
        if let Some(index) = pick { self.seen.insert(self.ids[index]); }
        if pick.is_none() && !self.seen.contains(&self.ids[last]) {
            self.seen.insert(self.ids[last]);
            return Some(last);
        }
        pick
    }

    fn reset_upcoming(&mut self, library: &LibraryState) -> Result<(), String> {
        self.upcoming.clear();
        self.seen.clear();
        self.ordered_tail = self.current;
        self.seen.insert(self.ids[self.current]);
        self.refill(library, 5)
    }
}

#[derive(Serialize)]
pub(crate) struct QueueView {
    pub(crate) track: Option<Track>,
    upcoming: Vec<Track>,
    shuffled: bool,
    repeat: u8,
    source: QueueSource,
}

pub(crate) fn snapshot(queue: Option<&Queue>, engine: &PlaybackState, library: &LibraryState) -> Option<QueueView> {
    let queue = queue.filter(|queue| queue.source_id == engine.source_generation())?;
    let connection = library.conn();
    let conn = connection.lock().ok()?;
    let track = |index: usize| crate::library::get_track_by_id(&conn, queue.ids[index]).ok();
    Some(QueueView {
        track: track(queue.current),
        upcoming: queue.upcoming.iter().copied().filter_map(track).collect(),
        shuffled: queue.shuffled,
        repeat: queue.repeat,
        source: queue.source,
    })
}

fn start_track(engine: &PlaybackState, library: &LibraryState, id: i64, autoplay: bool, position: f64, record: bool) -> Result<u64, String> {
    let connection = library.conn();
    let conn = connection.lock().map_err(|error| error.to_string())?;
    let source = crate::library::track_source_for_track(&conn, library.data_dir(), id)?.ok_or("Track not found")?;
    let gain = crate::loudness::track_gain(&conn, id);
    drop(conn);
    let generation = engine.play_queued_track(id, source, gain, autoplay, position)?;
    if autoplay && record {
        if let Err(error) = library.record_track_play(id) {
            tracing::warn!(%error, id, "Could not record queued track play");
        }
    }
    Ok(generation)
}

#[tauri::command]
pub(crate) fn playback_queue_start(request: QueueStart, app: tauri::AppHandle) -> Result<(), String> {
    if request.index >= request.ids.len() || request.ids.iter().any(|id| *id <= 0)
        || request.repeat > 2 || !request.position.is_finite() || request.position < 0.0 {
        return Err("Invalid playback queue".into());
    }
    let engine = app.state::<PlaybackState>();
    let library = app.state::<LibraryState>();
    let mut slot = engine.queue.lock().map_err(|error| error.to_string())?;
    let mut queue = Queue {
        offset: request.ids.len(), ids: request.ids, current: request.index,
        upcoming: VecDeque::new(), history: Vec::new(), seen: HashSet::new(), page: request.page,
        ordered_tail: request.index,
        include_duplicates: request.include_duplicates, shuffled: request.shuffled,
        repeat: request.repeat, record_history: request.record_history, source_id: 0,
        source: request.source,
    };
    queue.reset_upcoming(&library)?;
    queue.source_id = start_track(&engine, &library, queue.ids[queue.current], request.autoplay, request.position, queue.record_history)?;
    *slot = Some(queue);
    drop(slot);
    changed(&app);
    Ok(())
}

#[derive(Deserialize, Clone, Copy)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub(crate) enum QueueAction {
    Next { index: usize },
    Previous,
    Options { shuffled: bool, repeat: u8 },
    Restart,
}

// A decoder must not join itself. EOF hands off to a worker, which checks that
// the same source is still finished after acquiring the transport lock.
pub(crate) fn finished(app: tauri::AppHandle, source_id: u64) {
    tauri::async_runtime::spawn_blocking(move || {
        match transport(&app, QueueAction::Next { index: 0 }, Some(source_id)) {
            Ok(true) => {},
            Ok(false) => {
                if app.state::<PlaybackState>().source_generation() == source_id {
                    let _ = app.emit("playback-finished", ());
                }
            }
            Err(error) => tracing::error!(%error, "Could not advance playback queue"),
        }
    });
}

pub(crate) fn transport(app: &tauri::AppHandle, action: QueueAction, finished: Option<u64>) -> Result<bool, String> {
    let engine = app.state::<PlaybackState>();
    let library = app.state::<LibraryState>();
    let mut slot = engine.queue.lock().map_err(|error| error.to_string())?;
    let Some(queue) = slot.as_mut().filter(|queue| queue.source_id == engine.source_generation()) else { return Ok(false); };
    if finished.is_some_and(|id| id != queue.source_id || !engine.is_finished() || engine.is_stopped()) { return Ok(true); }
    let target = match action {
        QueueAction::Options { shuffled, repeat } => {
            if repeat > 2 { return Err("Invalid repeat mode".into()); }
            if (queue.shuffled, queue.repeat) == (shuffled, repeat) { return Ok(true); }
            queue.shuffled = shuffled;
            queue.repeat = repeat;
            queue.reset_upcoming(&library)?;
            None
        }
        QueueAction::Restart => Some(queue.current),
        QueueAction::Previous if !engine.is_stopped() && (queue.repeat == 2 || engine.position_secs() > 3.0) => {
            engine.seek(0.0);
            None
        }
        QueueAction::Previous if queue.repeat == 2 => Some(queue.current),
        QueueAction::Previous => {
            let target = queue.history.pop().or_else(|| queue.current.checked_sub(1)).unwrap_or(queue.current);
            queue.upcoming.clear();
            queue.seen.clear();
            Some(target)
        }
        QueueAction::Next { index } => {
            if index >= queue.upcoming.len() && index != 0 { return Err("Queue item is no longer available".into()); }
            let mut remaining = index;
            loop {
                let Some(next) = queue.upcoming.pop_front() else {
                    engine.stop();
                    break None;
                };
                if remaining > 0 { remaining -= 1; continue; }
                match start_track(&engine, &library, queue.ids[next], true, 0.0, queue.record_history) {
                    Ok(generation) => {
                        if next != queue.current { queue.history.push(queue.current); }
                        queue.source_id = generation;
                        queue.current = next;
                        break None;
                    }
                    Err(error) => {
                        tracing::warn!(%error, "Skipping unavailable queued track");
                        // Do not refill here: an all-missing repeating source must terminate.
                    }
                }
            }
        }
    };
    if let Some(target) = target {
        queue.source_id = start_track(&engine, &library, queue.ids[target], true, 0.0, queue.record_history)?;
        queue.current = target;
        queue.reset_upcoming(&library)?;
    } else if !engine.is_stopped() {
        queue.refill(&library, 5)?;
    }
    drop(slot);
    changed(app);
    Ok(true)
}

#[tauri::command]
pub(crate) fn playback_queue_action(action: QueueAction, app: tauri::AppHandle) -> Result<bool, String> {
    transport(&app, action, None)
}

#[tauri::command]
pub(crate) fn playback_queue_move(source_id: String, from: usize, to: usize, expected: Vec<i64>, app: tauri::AppHandle) -> Result<(), String> {
    let engine = app.state::<PlaybackState>();
    let mut slot = engine.queue.lock().map_err(|error| error.to_string())?;
    let queue = slot.as_mut().filter(|queue| {
        queue.source_id == engine.source_generation() && source_id.parse() == Ok(queue.source_id)
    }).ok_or("Playback queue changed")?;
    if queue.repeat == 2 || from >= expected.len() || to >= expected.len()
        || expected.len() > queue.upcoming.len()
        || !queue.upcoming.iter().take(expected.len()).map(|&index| queue.ids[index]).eq(expected) {
        return Err("Playback queue changed".into());
    }
    let item = queue.upcoming.remove(from).ok_or("Queue item is no longer available")?;
    queue.upcoming.insert(to, item);
    drop(slot);
    changed(&app);
    Ok(())
}

#[tauri::command]
pub(crate) fn playback_queue_extend(source_id: String, app: tauri::AppHandle) -> Result<bool, String> {
    let engine = app.state::<PlaybackState>();
    let library = app.state::<LibraryState>();
    let mut slot = engine.queue.lock().map_err(|error| error.to_string())?;
    let Some(queue) = slot.as_mut().filter(|queue| {
        queue.source_id == engine.source_generation() && source_id.parse() == Ok(queue.source_id)
    }) else { return Ok(false); };
    let before = queue.upcoming.len();
    queue.refill(&library, before + 20)?;
    Ok(queue.upcoming.len() > before)
}

fn changed(app: &tauri::AppHandle) {
    let _ = app.emit("playback-queue-changed", ());
}

#[cfg(target_os = "android")]
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MediaSnapshot {
    pub(crate) playback: PlaybackStatus,
    pub(crate) track: Option<Track>,
    pub(crate) has_queue: bool,
    pub(crate) has_next: bool,
}

#[cfg(target_os = "android")]
pub(crate) fn media_snapshot(app: &tauri::AppHandle) -> MediaSnapshot {
    let engine = app.state::<PlaybackState>();
    let library = app.state::<LibraryState>();
    let slot = engine.queue.lock().unwrap();
    let queue = slot.as_ref().filter(|queue| queue.source_id == engine.source_generation());
    let track = queue.and_then(|queue| {
        let connection = library.conn();
        let conn = connection.lock().ok()?;
        crate::library::get_track_by_id(&conn, queue.ids[queue.current]).ok()
    });
    MediaSnapshot {
        playback: engine.status(),
        has_queue: queue.is_some(),
        has_next: queue.is_some_and(Queue::has_next),
        track,
    }
}
