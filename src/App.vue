<script setup lang="ts">
import { ref, shallowRef, computed, watch, onMounted, onUnmounted, nextTick } from "vue";
import ArtistLink from "./components/ArtistLink.vue";
import { PLAYBACK_SESSION_KEY, readPlaybackContext, matchesPlaybackContext, type SavedPlaybackContext } from './utils/playbackSession';
import { usePlaybackProgress } from './composables/usePlaybackProgress';
import { Channel, invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { openUrl } from "@tauri-apps/plugin-opener";
import { relaunch } from "@tauri-apps/plugin-process";
import { ask, open as openFileDialog } from "@tauri-apps/plugin-dialog";
import { check, type Update } from "@tauri-apps/plugin-updater";
import {
  TRACK_RARITY_OPTIONS,
  type AudioDevice,
  type DeviceList,
  type Track,
  type TrackPage,
} from "./types";
import {
  formatDuration,
  formatSampleRate,
  formatTime,
} from "./utils/format";
import {
  normalizeNonNegativeInteger,
  normalizeOptionalInteger,
  normalizeTrackTagsInput,
  parseTrackDateInput,
  trackDateInputValue,
} from "./utils/tracks";
import { highlightedRarity, rarityClass, rarityColorName, rarityVars } from "./utils/rarity";
import { activeThemeColors, translucent } from "./theme";
import AppSidebar from "./components/AppSidebar.vue";
import AppIcon from "./components/AppIcon.vue";
import IdentifyProgressBar from "./components/IdentifyProgressBar.vue";
import type { AppIconName } from "./icons";
import AppSelect from "./components/AppSelect.vue";
import PlaylistArtwork from "./components/PlaylistArtwork.vue";
import AppTopbar from "./components/AppTopbar.vue";
import PlayerBar from "./components/PlayerBar.vue";
import PlaybackVideo from './components/PlaybackVideo.vue';
import SeekSpectrum from "./components/SeekSpectrum.vue";
import WebGLAlbumRenderer from "./components/WebGLAlbumRenderer.vue";
import ResponsivePopup from "./components/ResponsivePopup.vue";
import { createPluginHost, providePluginHost } from './plugins/host';
import { pluginTrack } from './plugins/tracks';
import type { ResourceIdentity, UiContribution } from './plugins/types';
import PluginPanel from './plugins/components/PluginPanel.vue';
import PluginStatus from './plugins/components/PluginStatus.vue';
import PluginTree from './plugins/components/PluginTree.vue';
import PluginSearch from './plugins/components/PluginSearch.vue';
import SettingsView from "./components/SettingsView.vue";
import AboutPanel from "./components/AboutPanel.vue";
import { useAppearance } from "./composables/useAppearance";
import { SETTINGS_SECTIONS, SETTINGS_SUBSECTIONS, type SettingsSection, type DeviceSettings, type AboutInfo, type AboutUpdateStatus, type AndroidUpdateStatus } from "./types/settings";
import ArtistView from "./components/ArtistView.vue";
import AlbumView from "./components/AlbumView.vue";
import TrackRow from "./components/TrackRow.vue";
import CoverImage from "./components/CoverImage.vue";
import { provideTrackActions } from "./composables/useTrackActions";
import { useHistoryNavigation, useTransientHistoryEntry } from "./composables/useHistoryNavigation";
import { artistLabel, hasArtistPage } from "./utils/artists";
import { countAlbumTracks } from "./api";
import { coverUrl, placeholderCoverColors } from "./utils/covers";

const { preferences: appearance, reducedMotion } = useAppearance();
watch([reducedMotion, () => appearance.rarityAnimations], ([reduce, rarity]) => {
  document.documentElement.classList.toggle('player-reduced-motion', reduce);
  document.documentElement.classList.toggle('player-no-rarity-motion', !rarity);
}, { immediate: true });

const madeForYou = [
  { id: 7,  title: "The Logic Gate Sh...", artist: "John von Neumann", colors: ["#4527a0", "#283593"] },
  { id: 8,  title: "C++ Concerto", artist: "Bjarne Stroustrup", colors: ["#bf360c", "#b71c1c"] },
  { id: 9,  title: "Unix Serenade", artist: "Ken Thompson", colors: ["#ad1457", "#e91e8c"] },
  { id: 10, title: "The Art of Progra...", artist: "Donald Knuth", colors: ["#1565c0", "#0d47a1"] },
  { id: 11, title: "Python Polka", artist: "Guido van Rossum", colors: ["#2e7d32", "#1b5e20"] },
  { id: 12, title: "Graph Theory Gro...", artist: "Edsger Dijkstra", colors: ["#f57f17", "#e65100"] },
];

const isPlaying = ref(false);
const currentTime = ref(0);
const duration = ref(213);
const volume = ref(70);
const volumeBeforeMute = ref(70);
const VOLUME_BEFORE_MUTE_KEY = 'player.volume-before-mute';
try {
  const saved = Number(sessionStorage.getItem(VOLUME_BEFORE_MUTE_KEY));
  if (Number.isFinite(saved) && saved > 0 && saved <= 100) volumeBeforeMute.value = saved;
} catch { /* Keep the fallback if storage is unavailable. */ }
function rememberAudibleVolume(value: number) {
  if (value <= 0 || value > 100 || !Number.isFinite(value)) return;
  volumeBeforeMute.value = value;
  try { sessionStorage.setItem(VOLUME_BEFORE_MUTE_KEY, String(value)); } catch { /* Muting does not require storage. */ }
}
watch(volume, value => { if (value > 0) rememberAudibleVolume(value); });
const isShuffled = ref(false);
const repeatMode = ref(0);
const showUserMenu = ref(false);
const showDeviceMenu = ref(false);
const showMobileNav = ref(false);
const outputDevices = ref<AudioDevice[]>([]);
const currentDevice = ref<string | null>(null);
const selectedOutputDevice = ref<string | null>(null);
const audioLoading = ref(false);
const audioBusy = ref(false);
const currentSampleRate = ref<number | null>(null);
const nativeSampleRate = ref<number | null>(null);
const deviceMenuError = ref('');
const activeNav = ref("home");
const pluginPageContext = ref<Record<string, unknown>>({});
const isSettingsNav = computed(() => activeNav.value === 'settings' || activeNav.value.startsWith('settings/'));
const settingsSection = computed<SettingsSection | null>(() => {
  const section = activeNav.value.slice('settings/'.length);
  return SETTINGS_SECTIONS.some(item => item.id === section) || Object.values(SETTINGS_SUBSECTIONS).some(children => children?.some(item => item.id === section)) || section.startsWith('plugin:') ? section as SettingsSection : null;
});
function openSettings(section: SettingsSection | null = null) {
  activeNav.value = section ? `settings/${section}` : 'settings';
  showMobileNav.value = false;
  showDeviceMenu.value = false;
  showQueueMenu.value = false;
}
const navTarget = ref('');
const navTargetArtist = ref('');
interface NavEntry { nav: string; target: string; targetArtist: string; pluginContext?: Record<string, unknown> }
let _navSkipHistory = false;
function showNavEntry(entry: NavEntry) {
  _navSkipHistory = true;
  pluginPageContext.value = entry.pluginContext || {};
  navTarget.value = entry.target;
  navTargetArtist.value = entry.targetArtist;
  activeNav.value = entry.nav;
  nextTick(() => { _navSkipHistory = false; });
}
const navigation = useHistoryNavigation<NavEntry>({ nav: 'home', target: '', targetArtist: '' }, showNavEntry);
function pushNavHistory(entry: NavEntry) {
  const current = navigation.current();
  if (current.nav === entry.nav && current.target === entry.target
    && current.targetArtist === entry.targetArtist && JSON.stringify(current.pluginContext) === JSON.stringify(entry.pluginContext)) return;
  navigation.push(entry);
}
watch(activeNav, (nav) => {
  if (_navSkipHistory) return;
  const hasTarget = nav === 'artist' || nav === 'album';
  pushNavHistory({
    nav,
    target: hasTarget ? navTarget.value : '',
    targetArtist: nav === 'album' ? navTargetArtist.value : '',
    ...(nav.startsWith('plugins/') ? { pluginContext: pluginPageContext.value } : {}),
  });
});
const canNavBack = navigation.canBack;
const canNavForward = navigation.canForward;
const navBack = navigation.back;
const navForward = navigation.forward;
function openArtist(name: string) {
  navTarget.value = name;
  navTargetArtist.value = '';
  activeNav.value = 'artist';
  pushNavHistory({ nav: 'artist', target: name, targetArtist: '' });
  showMobileNav.value = false;
}
function replaceAlbumNavEntry(name: string, albumArtistOrArtist: string) {
  navTarget.value = name;
  navTargetArtist.value = albumArtistOrArtist;
  navigation.replace({ nav: 'album', target: name, targetArtist: albumArtistOrArtist });
}
function openAlbum(name: string, albumArtistOrArtist: string) {
  navTarget.value = name;
  navTargetArtist.value = albumArtistOrArtist;
  activeNav.value = 'album';
  pushNavHistory({ nav: 'album', target: name, targetArtist: albumArtistOrArtist });
  showMobileNav.value = false;
}
const libraryTracks = ref<Track[]>([]);
const showDuplicateTracks = ref(false);
const libraryLoading = ref(true);
const libraryQuery = ref("");
// The query that produced the currently retained pages. Playback can continue
// after navigating away from Library, so it must not depend on activeNav.
const libraryLoadedQuery = ref("");
const libraryTotal = ref(0);
const libraryOffset = ref(0);
const libraryHasMore = ref(false);
const libraryPageSize = ref(12);
const libraryLoadingMore = ref(false);
const searchQuery = ref("");
const headerSearchExpanded = ref(false);
const headerSearchToggle = ref<HTMLButtonElement>();
async function expandHeaderSearch(event: MouseEvent) {
  const input = (event.currentTarget as HTMLElement).parentElement?.querySelector('input');
  headerSearchExpanded.value = true;
  await nextTick();
  if (headerSearchExpanded.value) input?.focus();
}
async function dismissHeaderSearch() {
  if (!headerSearchExpanded.value) return;
  headerSearchExpanded.value = false;
  await nextTick();
  headerSearchToggle.value?.focus();
}
watch(activeNav, () => { headerSearchExpanded.value = false; });

function clearSearchQuery(event: MouseEvent) {
  searchQuery.value = '';
  handleSearchInput();
  const toggle = headerSearchToggle.value;
  if (toggle?.offsetWidth) toggle.focus();
  else (event.currentTarget as HTMLElement).closest('section')?.querySelector<HTMLButtonElement>('[aria-selected="true"]')?.focus();
}
const localSearchTracks = ref<Track[]>([]);
const localSearchTotal = ref(0);
const localSearchOffset = ref(0);
const localSearchHasMore = ref(false);
const localSearchLoading = ref(false);
const editingTrack = ref<Track | null>(null);
const embeddedTrackTags = ref<[string, string][]>([]);
const embeddedTagsLoading = ref(false);
const embeddedTagsError = ref('');
watch(() => editingTrack.value?.id, (id, _, onCleanup) => {
  embeddedTrackTags.value = [];
  embeddedTagsError.value = '';
  embeddedTagsLoading.value = id !== undefined;
  if (id === undefined) return;
  let active = true;
  onCleanup(() => { active = false; });
  void invoke<[string, string][]>('get_embedded_track_tags', { id })
    .then(tags => { if (active) embeddedTrackTags.value = tags; })
    .catch(error => { if (active) embeddedTagsError.value = String(error); })
    .finally(() => { if (active) embeddedTagsLoading.value = false; });
});
const editForm = ref({
  title: '',
  artist: '',
  album: '',
  album_artist: '',
  track_number: null as number | null,
  disc_number: null as number | null,
  year: null as number | null,
  genre: '',
  tags: '',
  play_count: 0,
  is_liked: false,
  date_added: '',
  rarity: '',
});
const libraryVersion = ref(0);

const HOME_TRACK_PAGE_SIZE = 12;
const LIBRARY_TRACK_PAGE_SIZE = 50;

function filterDuplicateTracks(tracks: Track[]) {
  return showDuplicateTracks.value ? tracks : tracks.filter((track) => !track.is_duplicate);
}

/* ── Beat animation ── */
const beatScale = ref(1);
let beatRafId: number | null = null;
let beatStartTime = 0;
const scheduledBeatTimeoutIds = new Set<number>();
const BEAT_AMP = 0.10;    // max scale overshoot (1.10× at peak)
const BEAT_TAU = 130;     // exponential decay time-constant in ms

function scheduleBeatAnimation(delayMs: number) {
  const timeoutId = window.setTimeout(() => {
    scheduledBeatTimeoutIds.delete(timeoutId);
    if (!isPlaying.value) return;
    startBeatAnimation(0);
  }, delayMs);
  scheduledBeatTimeoutIds.add(timeoutId);
}

function startBeatAnimation(lagMs = 0) {
  if (reducedMotion.value) return;
  if (lagMs < -8) {
    scheduleBeatAnimation(-lagMs);
    return;
  }

  beatStartTime = performance.now() - Math.max(0, lagMs);
  if (beatRafId !== null) return; // already running — just reset start time
  function tick() {
    const elapsed = performance.now() - beatStartTime;
    const s = 1 + BEAT_AMP * Math.exp(-elapsed / BEAT_TAU);
    beatScale.value = s;
    if (s - 1 > 0.001) {
      beatRafId = requestAnimationFrame(tick);
    } else {
      beatScale.value = 1;
      beatRafId = null;
    }
  }
  beatRafId = requestAnimationFrame(tick);
}

/* ── Identify state ── */
const identifyRunning = ref(false);
const identifyMinimized = ref(false);
const identifyCurrent = ref(0);
const identifyTotal = ref(0);
const identifyDone = ref(false);
const identifyPhase = ref('Preparing…');
const identifyStage = ref('preparing');
interface IdentifyItem { track_id: number; track_name: string | null; status: string; message: string | null; segmentIndex?: number }
interface IdentifyProgress extends IdentifyItem { current: number; total: number; track?: Track }
const identifyResults = ref<IdentifyItem[]>([]);
const identifyFailedSegments = computed(() => identifyResults.value.filter(item => item.status === 'error' && item.segmentIndex !== undefined).map(item => item.segmentIndex!));
const identifyLogRef = ref<HTMLElement | null>(null);
const contentRef = ref<HTMLElement | null>(null);

/* ── Dedup state ── */
interface DuplicateGroup {
  tracks: Track[];
  reasons: string[];
}
const dedupLoading = ref(false);
const dedupGroups = ref<DuplicateGroup[]>([]);
const dedupError = ref('');
// Map of groupIndex → selected track ids that should be flagged as duplicates.
const dedupDuplicateIds = ref<Map<number, Set<number>>>(new Map());
// Filter: 'all' | 'unresolved'
const dedupFilter = ref<'all' | 'unresolved'>('all');
// Tracks pending delete after preview confirmation
const dedupConfirmOpen = ref(false);
const dedupApplying = ref(false);

function buildInitialDedupSelections(groups: DuplicateGroup[]) {
  const initialSelections = new Map<number, Set<number>>();
  groups.forEach((group, groupIdx) => {
    const persistedDuplicates = group.tracks.filter((track) => track.is_duplicate).map((track) => track.id);
    if (persistedDuplicates.length > 0) {
      initialSelections.set(groupIdx, new Set(persistedDuplicates));
      return;
    }
    initialSelections.set(groupIdx, new Set(group.tracks.slice(1).map((track) => track.id)));
  });
  return initialSelections;
}

function dedupIsMarkedDuplicate(groupIdx: number, trackId: number) {
  return dedupDuplicateIds.value.get(groupIdx)?.has(trackId) ?? false;
}

function dedupMarkedCount(groupIdx: number, tracks: Track[]) {
  return tracks.reduce((count, track) => count + (dedupIsMarkedDuplicate(groupIdx, track.id) ? 1 : 0), 0);
}

function dedupToggleTrack(groupIdx: number, trackId: number) {
  const nextSelections = new Map(dedupDuplicateIds.value);
  const groupSelections = new Set(nextSelections.get(groupIdx) ?? []);
  if (groupSelections.has(trackId)) {
    groupSelections.delete(trackId);
  } else {
    groupSelections.add(trackId);
  }
  nextSelections.set(groupIdx, groupSelections);
  dedupDuplicateIds.value = nextSelections;
}

const dedupMarkedTotal = computed(() => dedupGroups.value.reduce(
  (count, group, groupIdx) => count + dedupMarkedCount(groupIdx, group.tracks),
  0,
));

const dedupHasPersistedFlags = computed(() => dedupGroups.value.some((group) => group.tracks.some((track) => track.is_duplicate)));

async function openDedup() {
  if (dedupLoading.value) return;
  dedupLoading.value = true;
  dedupError.value = '';
  dedupGroups.value = [];
  dedupDuplicateIds.value = new Map();
  try {
    const groups = await invoke<DuplicateGroup[]>('find_duplicates');
    dedupGroups.value = groups;
    dedupDuplicateIds.value = buildInitialDedupSelections(groups);
  } catch (e) {
    dedupError.value = String(e ?? 'Failed to scan for duplicates');
  } finally {
    dedupLoading.value = false;
  }
}

const dedupFilteredGroups = computed(() => {
  if (dedupFilter.value === 'unresolved') {
    return dedupGroups.value.map((g, i) => ({ g, i })).filter(({ g, i }) => {
      const markedCount = dedupMarkedCount(i, g.tracks);
      return markedCount > 0 && markedCount < g.tracks.length;
    });
  }
  return dedupGroups.value.map((g, i) => ({ g, i }));
});

async function applyDedup() {
  dedupApplying.value = true;
  dedupError.value = '';
  try {
    interface DedupeResolution { keep_ids: number[]; duplicate_ids: number[] }
    const resolutions: DedupeResolution[] = [];
    dedupGroups.value.forEach((g, i) => {
      const keepIds = g.tracks.filter((track) => !dedupIsMarkedDuplicate(i, track.id)).map((track) => track.id);
      const duplicateIds = g.tracks.filter((track) => dedupIsMarkedDuplicate(i, track.id)).map((track) => track.id);
      if (keepIds.length > 0 || duplicateIds.length > 0) {
        resolutions.push({ keep_ids: keepIds, duplicate_ids: duplicateIds });
      }
    });
    await invoke('apply_dedup', { resolutions });
    dedupConfirmOpen.value = false;
    await openDedup();
    await loadLibrary();
    await loadRecent();
  } catch (e) {
    dedupError.value = String(e ?? 'Failed to mark duplicates');
  } finally {
    dedupApplying.value = false;
  }
}

/* ── Index progress state ── */
const indexRunning = ref(false);
const libraryScanBusy = ref(false);
const identifyPreparing = ref(false);
const indexCurrent = ref(0);
const indexTotal = ref(0);
const indexAdded = ref(0);
const indexDone = ref(false);
const analysisRunning = ref(false);
const analysisCurrent = ref(0);
const analysisTotal = ref(0);
let indexDismissTimer: ReturnType<typeof setTimeout> | null = null;

interface LogSession {
  id: string;           // unique per session
  kind: 'local' | 'sync';
  // local
  addedCount: number;
  // sync
  device?: string;
  emoji?: string;
  filesAdded: number;
  files: string[];
  total?: number;
  currentMessage?: string;
  phase?: string;
  // shared
  startedAt: number;
  finishedAt?: number;
  status: 'running' | 'done' | 'error';
  errorMsg?: string;
}
const indexLog = ref<LogSession[]>([]);
const indexLogRef = ref<HTMLElement | null>(null);
const indexLogOpen = ref(false);
let suppressLocalIndexLogUntil = 0;

/* ── Queue state ── */
type QueueSource = 'recent' | 'library' | 'playlist' | 'plugin';
type QueuedPagedSource =
  | { kind: 'library'; query: string; includeDuplicates: boolean; hasMore: boolean }
  | { kind: 'regular-playlist'; playlistId: number; name: string; includeDuplicates: boolean; hasMore: boolean }
  | { kind: 'smart-playlist'; playlist: SmartPlaylist; includeDuplicates: boolean; hasMore: boolean };
const queueSource = ref<QueueSource>('library');
const queueSourceIndex = ref(0);       // index into source list of the LAST item pushed
const queueLibraryTracks = ref<Track[]>([]);
const queuePlaylistTracks = ref<Track[]>([]); // tracks for 'playlist' source
const queuePluginTracks = ref<Track[]>([]);
const queuedPagedSource = ref<QueuedPagedSource | null>(null);
const queuedPageLoading = ref(false);
const queue = ref<Track[]>([]);         // upcoming tracks (max 5 visible)
interface NativeQueueView { track: Track | null; upcoming: Track[]; shuffled: boolean; repeat: number; source: QueueSource; }
const nativeQueue = ref<NativeQueueView | null>(null);
const displayedQueue = computed(() => remoteOutputPeer.value || !nativeQueue.value ? queue.value : nativeQueue.value.upcoming);
const nowPlaying = ref<Track | null>(null);
const trackWaveform = ref<number[] | null>(null);
let waveformRequest = 0;
async function refreshTrackWaveform() {
  const trackId = nowPlaying.value?.id;
  const request = ++waveformRequest;
  if (!appearance.seekWaveform || trackId === undefined) {
    trackWaveform.value = null;
    return;
  }
  try {
    const waveform = await invoke<number[] | null>('get_track_waveform', { trackId });
    if (request === waveformRequest && nowPlaying.value?.id === trackId) trackWaveform.value = waveform;
  } catch {
    if (request === waveformRequest) trackWaveform.value = null;
  }
}
watch([() => nowPlaying.value?.id, () => appearance.seekWaveform], () => {
  trackWaveform.value = null;
  void refreshTrackWaveform();
}, { immediate: true, flush: 'sync' });

function seekKeydown(event: KeyboardEvent) {
  if (!nowPlaying.value || duration.value <= 0) return;
  const positions: Record<string, number> = {
    ArrowLeft: currentTime.value - 5, ArrowDown: currentTime.value - 5,
    ArrowRight: currentTime.value + 5, ArrowUp: currentTime.value + 5,
    Home: 0, End: duration.value,
  };
  const position = positions[event.key];
  if (position === undefined) return;
  event.preventDefault();
  event.stopPropagation();
  if (!event.repeat) void seek(Math.max(0, Math.min(duration.value, position)));
}
const pendingLikes = ref(new Set<number>());
const recentTracks = ref<Track[]>([]);
const showQueueMenu = ref(false);

interface PlayHistoryEntry {
  played_at: number; // unix timestamp (seconds)
  track: Track;
}
const historyEntries = ref<PlayHistoryEntry[]>([]);
const historyLoading = ref(false);
const aboutInfo = ref<AboutInfo | null>(null);
const aboutLoading = ref(false);
const aboutError = ref('');
const aboutUpdateStatus = ref<AboutUpdateStatus | null>(null);
const aboutCheckingUpdates = ref(false);
const aboutUpdateError = ref('');
const aboutUpdating = ref(false);
const aboutUpdateDone = ref('');
const aboutUpdateProgress = ref<number | null>(null);
const aboutDesktopUpdateReady = ref(false);
const aboutDesktopUpdateDownloaded = ref(false);
const updatePromptOpen = ref(false);
const AUTO_UPDATE_KEY = 'player.autoUpdateChecks';
const autoUpdateChecks = ref(true);
try {
  autoUpdateChecks.value = localStorage.getItem(AUTO_UPDATE_KEY) !== 'off';
} catch {
  autoUpdateChecks.value = true;
}
watch(autoUpdateChecks, (enabled) => {
  try {
    localStorage.setItem(AUTO_UPDATE_KEY, enabled ? 'on' : 'off');
  } catch {
    return;
  }
});
let pendingDesktopUpdate: Update | null = null;
const aboutAndroidUpdate = ref<AndroidUpdateStatus | null>(null);
let aboutUpdatePollTimer: ReturnType<typeof setTimeout> | null = null;
let aboutUpdatePollPending = false;
let aboutUpdateDisposed = false;
let aboutUpdateStarting = false;

function applyAndroidUpdateStatus(status: AndroidUpdateStatus) {
  aboutAndroidUpdate.value = status;
  aboutUpdating.value = ['downloading', 'verifying', 'permission', 'installing'].includes(status.status);
  aboutUpdateProgress.value = status.status === 'downloading' && status.total > 0
    ? Math.min(100, Math.floor(status.downloaded / status.total * 100)) : null;
  if (status.status !== 'idle') aboutUpdateError.value = status.status === 'error' ? (status.error || 'Update failed') : '';
  aboutUpdateDone.value = status.status === 'cancelled' ? 'Update cancelled.' : '';
}

async function refreshAndroidUpdateStatus() {
  if (aboutUpdateDisposed || aboutUpdatePollPending || aboutInfo.value?.platform !== 'android') return;
  if (aboutUpdatePollTimer) clearTimeout(aboutUpdatePollTimer);
  aboutUpdatePollTimer = null;
  aboutUpdatePollPending = true;
  try {
    const status = await invoke<AndroidUpdateStatus>('about_update_status');
    if (!aboutUpdateDisposed) applyAndroidUpdateStatus(status);
  } catch (error) {
    aboutUpdateError.value = String(error ?? 'Failed to read update status');
  } finally {
    aboutUpdatePollPending = false;
    if (!aboutUpdateDisposed && aboutUpdating.value) {
      aboutUpdatePollTimer = setTimeout(() => { void refreshAndroidUpdateStatus(); }, 500);
    }
  }
}

async function cancelAboutUpdate() {
  try {
    applyAndroidUpdateStatus(await invoke<AndroidUpdateStatus>('about_update_cancel'));
  } catch (error) {
    aboutUpdateError.value = String(error ?? 'Failed to cancel update');
  }
  void refreshAndroidUpdateStatus();
}
let autoDownloading = false;
let lastActivityAt = Date.now();
let lastUpdateCheckAt = 0;
let updateTimer: ReturnType<typeof setInterval> | null = null;
const UPDATE_RECHECK_MS = 6 * 60 * 60_000;
const UPDATE_IDLE_MS = 2 * 60_000;

const supportsTauriUpdater = computed(() => (
  aboutInfo.value !== null
  && ['linux', 'macos', 'windows'].includes(aboutInfo.value.platform)
));
const hasAvailableUpdate = computed(() => aboutUpdateStatus.value?.has_update === true);

// ── Playlists ──────────────────────────────────────────────────────────────
interface Playlist {
  id: number;
  name: string;
  created_at: number;
  track_count: number;
  pinned: boolean;
  pinned_at: number | null;
}
const playlists = ref<Playlist[]>([]);
interface PlaylistView {
  id: number;
  name: string;
  tracks: Track[];
  total: number;
  hasMore: boolean;
  loadingMore: boolean;
}
const playlistView = ref<PlaylistView | null>(null);
const showNewPlaylistInput = ref(false);
const newPlaylistName = ref('');
const homePinnedRegularTracks = ref<Record<number, Track[]>>({});
// context menu for "add to playlist"
const addToPlaylistMenu = ref<{ track: Track; x: number; y: number } | null>(null);
const trackContextMenu = ref<{ track: Track; x: number; y: number; playlistId: number | null; fromDetail?: boolean } | null>(null);
const homePinnedContextMenu = ref<{ item: HomePinnedPlaylistItem; x: number; y: number } | null>(null);
const TRACK_MENU_MARGIN = 12;
const TRACK_MENU_WIDTH = 240;
const TRACK_LONG_PRESS_DELAY = 420;
const TRACK_LONG_PRESS_MOVE_TOLERANCE = 12;
let trackLongPressTimer: ReturnType<typeof setTimeout> | null = null;
let trackTouchStartX = 0;
let trackTouchStartY = 0;
let trackLongPressContext: { track: Track; x: number; y: number; playlistId: number | null } | null = null;
let homePinnedLongPressTimer: ReturnType<typeof setTimeout> | null = null;
let homePinnedTouchStartX = 0;
let homePinnedTouchStartY = 0;
let homePinnedLongPressContext: { item: HomePinnedPlaylistItem; x: number; y: number } | null = null;
let suppressTrackRowClickUntil = 0;

async function loadPlaylists() {
  try {
    playlists.value = await invoke<Playlist[]>('get_playlists');
    return true;
  } catch (e) {
    console.error('Failed to load playlists:', e);
    return false;
  }
}

async function createPlaylist() {
  const name = newPlaylistName.value.trim();
  await invoke('create_playlist', { name });
  newPlaylistName.value = '';
  showNewPlaylistInput.value = false;
  await loadPlaylists();
}

async function deletePlaylist(id: number) {
  await invoke('delete_playlist', { id });
  if (playlistView.value?.id === id) playlistView.value = null;
  await loadPlaylists();
}

async function togglePlaylistPinned(pl: Playlist) {
  await invoke('set_playlist_pinned', { id: pl.id, pinned: !pl.pinned });
  await loadPlaylists();
}

async function loadHomePinnedRegularTracks() {
  const pinnedPlaylists = playlists.value.filter((pl) => pl.pinned);
  if (pinnedPlaylists.length === 0) {
    homePinnedRegularTracks.value = {};
    return;
  }

  const entries = await Promise.all(
    pinnedPlaylists.map(async (pl) => [
      pl.id,
      filterDuplicateTracks(await invoke<Track[]>('get_playlist_tracks', { playlistId: pl.id })),
    ] as const),
  );

  homePinnedRegularTracks.value = Object.fromEntries(entries);
}

async function openPlaylist(pl: Playlist) {
  await loadPlaylistPage(pl.id, pl.name);
}

async function loadPlaylistPage(playlistId: number, name: string, append = false) {
  const current = playlistView.value;
  const offset = append && current?.id === playlistId ? current.tracks.length : 0;
  if (append && current) current.loadingMore = true;
  try {
    const page = await invoke<TrackPage>('get_playlist_tracks_page', {
      playlistId,
      limit: LIBRARY_TRACK_PAGE_SIZE,
      offset,
      includeDuplicates: showDuplicateTracks.value,
    });
    const tracks = append && current?.id === playlistId
      ? [...current.tracks, ...page.tracks]
      : page.tracks;
    playlistView.value = {
      id: playlistId,
      name,
      tracks,
      total: page.total,
      hasMore: page.has_more,
      loadingMore: false,
    };
  } catch (error) {
    if (current?.id === playlistId) current.loadingMore = false;
    console.error('Failed to load playlist:', error);
  }
}

function loadMorePlaylistTracks() {
  const view = playlistView.value;
  if (!view || !view.hasMore || view.loadingMore) return;
  void loadPlaylistPage(view.id, view.name, true);
}

async function addTrackToPlaylist(playlistId: number, trackId: number) {
  await invoke('add_track_to_playlist', { playlistId, trackId });
  await loadPlaylists();
  if (playlistView.value?.id === playlistId) {
    await loadPlaylistPage(playlistId, playlistView.value.name);
  }
  addToPlaylistMenu.value = null;
}

async function removeTrackFromPlaylist(playlistId: number, trackId: number) {
  await invoke('remove_track_from_playlist', { playlistId, trackId });
  if (playlistView.value?.id === playlistId) {
    playlistView.value.tracks = playlistView.value.tracks.filter(t => t.id !== trackId);
  }
  await loadPlaylists();
}

function clampMenuPosition(x: number, y: number) {
  const maxX = Math.max(TRACK_MENU_MARGIN, window.innerWidth - TRACK_MENU_WIDTH - TRACK_MENU_MARGIN);
  const maxY = Math.max(TRACK_MENU_MARGIN, window.innerHeight - 280);
  return {
    x: Math.max(TRACK_MENU_MARGIN, Math.min(x, maxX)),
    y: Math.max(TRACK_MENU_MARGIN, Math.min(y, maxY)),
  };
}

function openAddToPlaylistMenuAt(track: Track, x: number, y: number) {
  const pos = clampMenuPosition(x, y);
  homePinnedContextMenu.value = null;
  trackContextMenu.value = null;
  addToPlaylistMenu.value = { track, x: pos.x, y: pos.y };
}

function openTrackContextMenuAt(track: Track, x: number, y: number, playlistId: number | null = null) {
  const pos = clampMenuPosition(x, y);
  homePinnedContextMenu.value = null;
  addToPlaylistMenu.value = null;
  trackContextMenu.value = { track, x: pos.x, y: pos.y, playlistId };
  window.getSelection?.()?.removeAllRanges();
  void nextTick(() => window.getSelection?.()?.removeAllRanges());
}

function openTrackContextMenu(e: MouseEvent, track: Track, playlistId: number | null = null) {
  e.preventDefault();
  e.stopPropagation();
  openTrackContextMenuAt(track, e.clientX, e.clientY, playlistId);
}

function openDetailTrackMenu(event: MouseEvent) {
  if (!nowPlaying.value) return;
  openTrackContextMenu(event, nowPlaying.value);
  if (trackContextMenu.value) trackContextMenu.value.fromDetail = true;
}

function openHomePinnedContextMenuAt(item: HomePinnedPlaylistItem, x: number, y: number) {
  const pos = clampMenuPosition(x, y);
  addToPlaylistMenu.value = null;
  trackContextMenu.value = null;
  homePinnedContextMenu.value = { item, x: pos.x, y: pos.y };
}

function openHomePinnedContextMenu(e: MouseEvent, item: HomePinnedPlaylistItem) {
  e.preventDefault();
  e.stopPropagation();
  openHomePinnedContextMenuAt(item, e.clientX, e.clientY);
}

function clearTrackLongPress() {
  if (trackLongPressTimer) clearTimeout(trackLongPressTimer);
  trackLongPressTimer = null;
  trackLongPressContext = null;
}

function clearHomePinnedLongPress() {
  if (homePinnedLongPressTimer) clearTimeout(homePinnedLongPressTimer);
  homePinnedLongPressTimer = null;
  homePinnedLongPressContext = null;
}

function startTrackRowLongPress(e: TouchEvent, track: Track, playlistId: number | null = null) {
  if (e.touches.length !== 1) return;
  clearTrackLongPress();
  const touch = e.touches[0];
  trackTouchStartX = touch.clientX;
  trackTouchStartY = touch.clientY;
  trackLongPressContext = { track, x: touch.clientX, y: touch.clientY, playlistId };
  trackLongPressTimer = setTimeout(() => {
    const ctx = trackLongPressContext;
    if (!ctx) return;
    suppressTrackRowClickUntil = performance.now() + 500;
    openTrackContextMenuAt(ctx.track, ctx.x, ctx.y, ctx.playlistId);
    clearTrackLongPress();
  }, TRACK_LONG_PRESS_DELAY);
}

function moveTrackRowLongPress(e: TouchEvent) {
  if (!trackLongPressTimer || !e.touches.length) return;
  const touch = e.touches[0];
  const dx = touch.clientX - trackTouchStartX;
  const dy = touch.clientY - trackTouchStartY;
  if (Math.hypot(dx, dy) > TRACK_LONG_PRESS_MOVE_TOLERANCE) clearTrackLongPress();
}

function endTrackRowLongPress() {
  clearTrackLongPress();
}

function startHomePinnedCardLongPress(e: TouchEvent, item: HomePinnedPlaylistItem) {
  if (e.touches.length !== 1) return;
  clearHomePinnedLongPress();
  const touch = e.touches[0];
  homePinnedTouchStartX = touch.clientX;
  homePinnedTouchStartY = touch.clientY;
  homePinnedLongPressContext = { item, x: touch.clientX, y: touch.clientY };
  homePinnedLongPressTimer = setTimeout(() => {
    const ctx = homePinnedLongPressContext;
    if (!ctx) return;
    suppressTrackRowClickUntil = performance.now() + 500;
    openHomePinnedContextMenuAt(ctx.item, ctx.x, ctx.y);
    clearHomePinnedLongPress();
  }, TRACK_LONG_PRESS_DELAY);
}

function moveHomePinnedCardLongPress(e: TouchEvent) {
  if (!homePinnedLongPressTimer || !e.touches.length) return;
  const touch = e.touches[0];
  const dx = touch.clientX - homePinnedTouchStartX;
  const dy = touch.clientY - homePinnedTouchStartY;
  if (Math.hypot(dx, dy) > TRACK_LONG_PRESS_MOVE_TOLERANCE) clearHomePinnedLongPress();
}

function endHomePinnedCardLongPress() {
  clearHomePinnedLongPress();
}

function shouldSuppressTrackRowClick() {
  return performance.now() < suppressTrackRowClickUntil;
}

function playLibraryTrack(index: number) {
  if (index < 0 || shouldSuppressTrackRowClick()) return;
  queueLibraryTracks.value = [...libraryFlatList.value];
  queuedPagedSource.value = {
    kind: 'library',
    query: libraryLoadedQuery.value,
    includeDuplicates: showDuplicateTracks.value,
    hasMore: libraryHasMore.value,
  };
  playTrackFrom('library', index);
}

function playPlaylistTrack(tracks: Track[], index: number) {
  if (index < 0 || shouldSuppressTrackRowClick()) return;
  playFromPlaylist(tracks, index);
}

function playRegularPlaylistTrack(index: number) {
  const view = playlistView.value;
  if (!view || index < 0 || shouldSuppressTrackRowClick()) return;
  playFromPlaylist(view.tracks, index, {
    kind: 'regular-playlist',
    playlistId: view.id,
    name: view.name,
    includeDuplicates: showDuplicateTracks.value,
    hasMore: view.hasMore,
  });
}

function playSmartPlaylistTrack(index: number) {
  const playlist = smartView.value;
  if (!playlist || index < 0 || shouldSuppressTrackRowClick()) return;
  playFromPlaylist(smartViewTracks.value, index, {
    kind: 'smart-playlist',
    playlist,
    includeDuplicates: showDuplicateTracks.value,
    hasMore: smartViewHasMore.value,
  });
}

async function playRecentCard(index: number) {
  if (shouldSuppressTrackRowClick()) return;
  await playTrackFrom('recent', index);
}

async function toggleRecentCardPlayback(index: number, trackId: number) {
  if (shouldSuppressTrackRowClick()) return;
  await toggleCardPlayback('recent', index, trackId);
}

function toggleLikeFromTrackContext() {
  const track = trackContextMenu.value?.track;
  trackContextMenu.value = null;
  if (!track) return;
  toggleLike(track);
}

function editTrackFromTrackContext() {
  const track = trackContextMenu.value?.track;
  if (trackContextMenu.value?.fromDetail) showDetail.value = false;
  trackContextMenu.value = null;
  if (!track) return;
  openEditor(track);
}

function identifyTrackFromTrackContext() {
  const track = trackContextMenu.value?.track;
  trackContextMenu.value = null;
  if (!track) return;
  identifySingle(track);
}

async function shareTrackFromTrackContext() {
  const track = trackContextMenu.value?.track;
  trackContextMenu.value = null;
  if (!track?.path || track.plugin_source) return;

  const bridge = (window as any).AndroidBridge;

  if (bridge?.shareFile) {
    bridge.shareFile(track.path);
    return;
  }

  try {
    await invoke('reveal_track_in_folder', { path: track.path });
  } catch (error) {
    console.error('Failed to reveal shared track:', error);
    alert(`Failed to reveal track in folder.\n${String(error)}`);
  }
}

async function deleteTrackFromContext() {
  const menu = trackContextMenu.value;
  trackContextMenu.value = null;
  if (!menu || menu.track.id <= 0 || menu.track.plugin_source) return;
  const { track } = menu;
  try {
    if (!await ask(`Permanently delete “${track.title || track.path}” from disk and remove it from your library?`, {
      title: 'Delete track', kind: 'warning', okLabel: 'Delete', cancelLabel: 'Cancel',
    })) return;
    await invoke('delete_track_from_disk', { id: track.id });
    queue.value = queue.value.filter(item => item.id !== track.id);
    queuePlaylistTracks.value = queuePlaylistTracks.value.filter(item => item.id !== track.id);
    if (menu.fromDetail) showDetail.value = false;
    if (playlistView.value) await loadPlaylistPage(playlistView.value.id, playlistView.value.name);
  } catch (error) {
    alert(`Could not delete track.\n${String(error)}`);
  }
}

function addTrackToPlaylistFromTrackContext() {
  const menu = trackContextMenu.value;
  if (!menu) return;
  openAddToPlaylistMenuAt(menu.track, menu.x, menu.y);
}

function removeTrackFromPlaylistFromTrackContext() {
  const menu = trackContextMenu.value;
  trackContextMenu.value = null;
  if (!menu || menu.playlistId === null) return;
  removeTrackFromPlaylist(menu.playlistId, menu.track.id);
}

async function hideTrackAsDuplicateFromTrackContext() {
  const track = trackContextMenu.value?.track;
  trackContextMenu.value = null;
  if (!track) return;
  try {
    await invoke('mark_track_as_duplicate', { id: track.id });
    await loadLibrary();
    await loadRecent();
  } catch (e) {
    console.error('mark_track_as_duplicate failed', e);
  }
}

// ── Smart Playlists ──────────────────────────────────────────────────────────
type SPField = 'any' | 'title' | 'artist' | 'album' | 'album_artist_or_artist' | 'genre' | 'tags' | 'rarity' | 'path' | 'extension' | 'disc_number' | 'track_number' | 'duration_secs' | 'year' | 'play_count' | 'is_liked' | 'date_added' | 'sort';
type SPOp = 'contains' | 'in' | 'eq' | 'gte' | 'lte' | 'is_true' | 'is_false' | 'sort_asc' | 'sort_desc';
type SPSortField = Exclude<SPField, 'any' | 'sort'>;
type SPSortOp = Extract<SPOp, 'sort_asc' | 'sort_desc'>;
interface SPRule { id: string; field: SPField; op: SPOp; value: string; }
interface SmartPlaylist {
  id: string;
  name: string;
  match: 'all' | 'any';
  rules: SPRule[];
  pinned: boolean;
  pinned_at: number | null;
}

const SP_SORT_FIELD_OPTIONS: Array<{ value: SPSortField; label: string }> = [
  { value: 'title', label: 'Title' },
  { value: 'artist', label: 'Artist' },
  { value: 'album', label: 'Album' },
  { value: 'album_artist_or_artist', label: 'Album artist' },
  { value: 'genre', label: 'Genre' },
  { value: 'tags', label: 'Tags' },
  { value: 'rarity', label: 'Rarity' },
  { value: 'path', label: 'Path' },
  { value: 'extension', label: 'Extension' },
  { value: 'disc_number', label: 'Disc #' },
  { value: 'track_number', label: 'Track #' },
  { value: 'duration_secs', label: 'Duration (sec)' },
  { value: 'year', label: 'Year' },
  { value: 'play_count', label: 'Play count' },
  { value: 'is_liked', label: 'Is liked' },
  { value: 'date_added', label: 'Date added' },
];

const SP_SORT_FIELD_SET = new Set<SPSortField>(SP_SORT_FIELD_OPTIONS.map((option) => option.value));
const smartPlaylists = ref<SmartPlaylist[]>([]);
const smartView = ref<SmartPlaylist | null>(null);
const editingSP = ref<SmartPlaylist | null>(null);
const smartViewTracks = ref<Track[]>([]);
const smartViewTotal = ref(0);
const smartViewHasMore = ref(false);
const smartViewLoading = ref(false);
const smartViewLoadingMore = ref(false);
const editingSPTracks = ref<Track[]>([]);
const editingSPTotal = ref(0);
const editingSPLoading = ref(false);
const smartPlaylistPreviews = ref<Record<string, TrackPage & { coverHash: string | null }>>({});
const smartPlaylistValues = ref<Partial<Record<SPField, string[]>>>({});
const showNewSPInput = ref(false);
const newSPName = ref('');
const playlistTab = ref<'regular' | 'smart'>('regular');
let smartViewRequest = 0;
let editingSPRequest = 0;
let editingSPTimer: ReturnType<typeof setTimeout> | null = null;

async function getSmartPlaylistPage(sp: SmartPlaylist, limit: number, offset = 0) {
  return invoke<TrackPage>('get_smart_playlist_tracks_page', {
    rulesJson: JSON.stringify(sp.rules),
    matchMode: sp.match,
    limit,
    offset,
    includeDuplicates: showDuplicateTracks.value,
  });
}

async function loadSmartViewPage(sp: SmartPlaylist, append = false) {
  const request = ++smartViewRequest;
  const offset = append ? smartViewTracks.value.length : 0;
  if (append) smartViewLoadingMore.value = true;
  else smartViewLoading.value = true;
  try {
    const page = await getSmartPlaylistPage(sp, LIBRARY_TRACK_PAGE_SIZE, offset);
    if (request !== smartViewRequest || smartView.value?.id !== sp.id) return;
    smartViewTracks.value = append ? [...smartViewTracks.value, ...page.tracks] : page.tracks;
    smartViewTotal.value = page.total;
    smartViewHasMore.value = page.has_more;
  } catch (error) {
    if (request === smartViewRequest) console.error('Failed to load flexible playlist:', error);
  } finally {
    if (request === smartViewRequest) {
      smartViewLoading.value = false;
      smartViewLoadingMore.value = false;
    }
  }
}

function loadMoreSmartViewTracks() {
  const sp = smartView.value;
  if (!sp || !smartViewHasMore.value || smartViewLoading.value || smartViewLoadingMore.value) return;
  void loadSmartViewPage(sp, true);
}

async function loadEditingSmartPreview(sp: SmartPlaylist) {
  const request = ++editingSPRequest;
  editingSPLoading.value = true;
  try {
    const page = await getSmartPlaylistPage(sp, 50);
    if (request !== editingSPRequest || editingSP.value?.id !== sp.id) return;
    editingSPTracks.value = page.tracks;
    editingSPTotal.value = page.total;
  } catch (error) {
    if (request === editingSPRequest) console.error('Failed to preview flexible playlist:', error);
  } finally {
    if (request === editingSPRequest) editingSPLoading.value = false;
  }
}

async function loadSmartPlaylistPreviews() {
  if (!smartPlaylists.value.length) {
    smartPlaylistPreviews.value = {};
    return;
  }
  const pages = await Promise.all(smartPlaylists.value.map(async (sp) => {
    const page = await getSmartPlaylistPage(sp, 4);
    let coverHash = page.tracks.find(track => track.cover_hash)?.cover_hash ?? null;
    if (sp.pinned && !coverHash && page.has_more) {
      coverHash = await invoke<string | null>('get_smart_playlist_cover', {
        rulesJson: JSON.stringify(sp.rules),
        matchMode: sp.match,
        includeDuplicates: showDuplicateTracks.value,
      });
    }
    return [sp.id, { ...page, coverHash }] as const;
  }));
  smartPlaylistPreviews.value = Object.fromEntries(pages);
}

async function loadSmartPlaylistValues(field: SPField) {
  if (spFieldType(field) !== 'multiselect') return;
  if (smartPlaylistValues.value[field]) return;
  try {
    const values = await invoke<string[]>('get_smart_playlist_values', { field });
    smartPlaylistValues.value = { ...smartPlaylistValues.value, [field]: values };
  } catch (error) {
    console.error('Failed to load flexible playlist values:', error);
  }
}

function loadSmartPlaylistValuesForRules(sp: SmartPlaylist) {
  for (const rule of sp.rules) void loadSmartPlaylistValues(rule.field);
}

async function loadSmartPlaylists() {
  try {
    // Migrate from localStorage to DB (one-time)
    const old = localStorage.getItem('smart_playlists');
    if (old) {
      const arr: SmartPlaylist[] = JSON.parse(old);
      for (const sp of arr) {
        await invoke('save_smart_playlist', {
          id: sp.id, name: sp.name, matchMode: sp.match,
          rulesJson: JSON.stringify(sp.rules),
        });
      }
      localStorage.removeItem('smart_playlists');
    }
    const rows = await invoke<{
      id: string;
      name: string;
      match_mode: string;
      rules_json: string;
      pinned: boolean;
      pinned_at: number | null;
    }[]>('get_smart_playlists');
    smartPlaylists.value = rows.map(r => ({
      id: r.id, name: r.name, match: r.match_mode as 'all' | 'any',
      rules: JSON.parse(r.rules_json || '[]'),
      pinned: !!r.pinned,
      pinned_at: r.pinned_at ?? null,
    }));
    await loadSmartPlaylistPreviews();
    return true;
  } catch (error) {
    console.error('Failed to load flexible playlists:', error);
    return false;
  }
}
async function createSmartPlaylist() {
  const name = newSPName.value.trim();
  const id = crypto.randomUUID();
  const savedName = await invoke<string>('save_smart_playlist', {
    id, name, matchMode: 'all', rulesJson: '[]',
  });
  const sp: SmartPlaylist = { id, name: savedName, match: 'all', rules: [], pinned: false, pinned_at: null };
  smartPlaylists.value.push(sp);
  newSPName.value = '';
  showNewSPInput.value = false;
  editingSP.value = { ...sp };
}
async function deleteSmartPlaylist(id: string) {
  await invoke('delete_smart_playlist', { id });
  smartPlaylists.value = smartPlaylists.value.filter(sp => sp.id !== id);
  delete smartPlaylistPreviews.value[id];
  if (editingSP.value?.id === id) editingSP.value = null;
  if (smartView.value?.id === id) smartView.value = null;
}

async function toggleSmartPlaylistPinned(sp: SmartPlaylist) {
  await invoke('set_smart_playlist_pinned', { id: sp.id, pinned: !sp.pinned });
  await loadSmartPlaylists();
}
function saveSP() {
  if (!editingSP.value) return;
  const idx = smartPlaylists.value.findIndex(p => p.id === editingSP.value!.id);
  if (idx !== -1) smartPlaylists.value[idx] = { ...editingSP.value };
  const sp = editingSP.value;
  invoke<string>('save_smart_playlist', {
    id: sp.id, name: sp.name, matchMode: sp.match,
    rulesJson: JSON.stringify(sp.rules),
  }).then((savedName) => {
    if (editingSP.value?.id === sp.id) {
      editingSP.value.name = savedName;
    }
    const playlistIndex = smartPlaylists.value.findIndex((playlist) => playlist.id === sp.id);
    if (playlistIndex !== -1) {
      smartPlaylists.value[playlistIndex] = {
        ...smartPlaylists.value[playlistIndex],
        name: savedName,
      };
    }
    void loadSmartPlaylistPreviews();
  });
}

watch(smartView, (sp) => {
  if (!sp) {
    smartViewRequest++;
    smartViewTracks.value = [];
    smartViewTotal.value = 0;
    smartViewHasMore.value = false;
    return;
  }
  void loadSmartViewPage(sp);
});

watch(editingSP, (sp) => {
  if (editingSPTimer) clearTimeout(editingSPTimer);
  if (!sp) {
    editingSPRequest++;
    editingSPTracks.value = [];
    editingSPTotal.value = 0;
    editingSPLoading.value = false;
    return;
  }
  loadSmartPlaylistValuesForRules(sp);
  // Rule controls update on every keystroke. Debouncing avoids a SQLite query
  // for each character while keeping the preview current.
  editingSPTimer = setTimeout(() => void loadEditingSmartPreview(sp), 200);
}, { deep: true });

function addSPRule() {
  if (!editingSP.value) return;
  editingSP.value.rules.push({ id: crypto.randomUUID(), field: 'any', op: 'contains', value: '' });
  saveSP();
}
function removeSPRule(ruleId: string) {
  if (!editingSP.value) return;
  editingSP.value.rules = editingSP.value.rules.filter(r => r.id !== ruleId);
  saveSP();
}
function onSPRuleFieldChange(rule: SPRule) {
  switch (spFieldType(rule.field)) {
    case 'sort': rule.op = 'sort_asc'; rule.value = 'title'; break;
    case 'bool': rule.op = 'is_true'; rule.value = ''; break;
    case 'number': rule.op = 'gte'; rule.value = '0'; break;
    case 'date': rule.op = 'gte'; rule.value = new Date().toISOString().slice(0, 10); break;
    case 'multiselect': rule.op = 'in'; rule.value = '[]'; break;
    default: rule.op = 'contains'; rule.value = '';
  }
  saveSP();
}
function spFieldType(field: SPField): 'text' | 'multiselect' | 'number' | 'bool' | 'date' | 'sort' {
  switch (field) {
    case 'sort': return 'sort';
    case 'is_liked': return 'bool';
    case 'year': case 'play_count': case 'disc_number': case 'track_number': case 'duration_secs': return 'number';
    case 'date_added': return 'date';
    case 'genre': case 'tags': case 'rarity': case 'extension': case 'artist': case 'album': case 'album_artist_or_artist':
      return 'multiselect';
    default: return 'text';
  }
}
function spUniqueValues(field: SPField): string[] {
  return smartPlaylistValues.value[field] ?? [];
}
function spToggleValue(rule: SPRule, v: string) {
  const sel: string[] = JSON.parse(rule.value || '[]');
  const idx = sel.indexOf(v);
  if (idx === -1) sel.push(v); else sel.splice(idx, 1);
  rule.value = JSON.stringify(sel);
  saveSP();
}
function spIsSelected(rule: SPRule, v: string): boolean {
  try { return (JSON.parse(rule.value) as string[]).includes(v); } catch { return false; }
}

function isSPSortField(value: string): value is SPSortField {
  return SP_SORT_FIELD_SET.has(value as SPSortField);
}

function normalizeSPSortField(value: string): SPSortField {
  return isSPSortField(value) ? value : 'title';
}

function normalizeSPSortOp(value: string): SPSortOp {
  return value === 'sort_desc' ? 'sort_desc' : 'sort_asc';
}

type HomePinnedPlaylistItem = {
  key: string;
  kind: 'regular' | 'smart';
  name: string;
  subtitle: string;
  trackCount: number;
  pinnedAt: number;
  playlist: Playlist | SmartPlaylist;
};

type HomePinnedPlaylistSection = HomePinnedPlaylistItem & {
  tracks: Track[];
  previewTracks: Track[];
};

const hasHomePlaylistCandidates = computed(() => playlists.value.length > 0 || smartPlaylists.value.length > 0);
const homePinnedItems = computed<HomePinnedPlaylistItem[]>(() => {
  const regular = playlists.value
    .filter((pl) => pl.pinned)
    .map((pl) => ({
      key: `playlist:${pl.id}`,
      kind: 'regular' as const,
      name: pl.name,
      subtitle: `Playlist · ${pl.track_count} track${pl.track_count !== 1 ? 's' : ''}`,
      trackCount: pl.track_count,
      pinnedAt: pl.pinned_at ?? 0,
      playlist: pl,
    }));
  const smart = smartPlaylists.value
    .filter((sp) => sp.pinned)
    .map((sp) => {
      const trackCount = smartPlaylistPreviews.value[sp.id]?.total ?? 0;
      return {
        key: `smart:${sp.id}`,
        kind: 'smart' as const,
        name: sp.name,
        subtitle: `Flexible playlist · ${trackCount} track${trackCount !== 1 ? 's' : ''}`,
        trackCount,
        pinnedAt: sp.pinned_at ?? 0,
        playlist: sp,
      };
    });

  return [...regular, ...smart].sort((left, right) => {
    if (right.pinnedAt !== left.pinnedAt) return right.pinnedAt - left.pinnedAt;
    return left.name.localeCompare(right.name);
  });
});
const HOME_PLAYLIST_PREVIEW_LIMIT = 4;
const homePinnedSections = computed<HomePinnedPlaylistSection[]>(() => {
  return homePinnedItems.value.map((item) => {
    const tracks = item.kind === 'regular'
      ? homePinnedRegularTracks.value[(item.playlist as Playlist).id] ?? []
      : smartPlaylistPreviews.value[(item.playlist as SmartPlaylist).id]?.tracks ?? [];

    return {
      ...item,
      tracks,
      previewTracks: tracks.slice(0, HOME_PLAYLIST_PREVIEW_LIMIT),
    };
  });
});

function homePinnedCoverUrl(item: HomePinnedPlaylistItem) {
  const hash = item.kind === 'regular'
    ? homePinnedRegularTracks.value[(item.playlist as Playlist).id]?.find(track => track.cover_hash)?.cover_hash
    : smartPlaylistPreviews.value[(item.playlist as SmartPlaylist).id]?.coverHash;
  return coverUrl(hash, 'medium');
}

async function openHomePinnedItem(item: HomePinnedPlaylistItem) {
  activeNav.value = 'playlists';
  playlistView.value = null;
  editingSP.value = null;

  if (item.kind === 'regular') {
    playlistTab.value = 'regular';
    smartView.value = null;
    await openPlaylist(item.playlist as Playlist);
    return;
  }

  playlistTab.value = 'smart';
  smartView.value = item.playlist as SmartPlaylist;
}

async function playHomePinnedItem(item: HomePinnedPlaylistItem, index = 0) {
  if (item.trackCount === 0 || index < 0 || shouldSuppressTrackRowClick()) return;
  const includeDuplicates = showDuplicateTracks.value;
  if (item.kind === 'regular') {
    const playlist = item.playlist as Playlist;
    const page = await invoke<TrackPage>('get_playlist_tracks_page', {
      playlistId: playlist.id, limit: LIBRARY_TRACK_PAGE_SIZE, offset: 0, includeDuplicates,
    });
    if (index < page.tracks.length) playFromPlaylist(page.tracks, index, {
      kind: 'regular-playlist', playlistId: playlist.id, name: playlist.name,
      includeDuplicates, hasMore: page.has_more,
    });
    return;
  }
  const playlist = item.playlist as SmartPlaylist;
  const page = await getSmartPlaylistPage(playlist, LIBRARY_TRACK_PAGE_SIZE);
  if (index < page.tracks.length) playFromPlaylist(page.tracks, index, {
    kind: 'smart-playlist', playlist, includeDuplicates, hasMore: page.has_more,
  });
}

async function openHomePinnedCard(item: HomePinnedPlaylistItem) {
  if (shouldSuppressTrackRowClick()) return;
  await openHomePinnedItem(item);
}

async function playHomePinnedCard(item: HomePinnedPlaylistItem) {
  if (shouldSuppressTrackRowClick()) return;
  await playHomePinnedItem(item);
}

async function openHomePinnedFromContextMenu() {
  const item = homePinnedContextMenu.value?.item;
  homePinnedContextMenu.value = null;
  if (!item) return;
  await openHomePinnedItem(item);
}

async function playHomePinnedFromContextMenu() {
  const item = homePinnedContextMenu.value?.item;
  homePinnedContextMenu.value = null;
  if (!item) return;
  await playHomePinnedItem(item);
}

async function unpinHomePinnedFromContextMenu() {
  const item = homePinnedContextMenu.value?.item;
  homePinnedContextMenu.value = null;
  if (!item) return;
  if (item.kind === 'regular') {
    await togglePlaylistPinned(item.playlist as Playlist);
    return;
  }
  await toggleSmartPlaylistPinned(item.playlist as SmartPlaylist);
}

function editHomePinnedFromContextMenu() {
  const item = homePinnedContextMenu.value?.item;
  homePinnedContextMenu.value = null;
  if (!item || item.kind !== 'smart') return;
  activeNav.value = 'playlists';
  playlistTab.value = 'smart';
  smartView.value = null;
  editingSP.value = { ...(item.playlist as SmartPlaylist) };
}

async function deleteHomePinnedFromContextMenu() {
  const item = homePinnedContextMenu.value?.item;
  homePinnedContextMenu.value = null;
  if (!item) return;
  if (item.kind === 'regular') {
    await deletePlaylist((item.playlist as Playlist).id);
    return;
  }
  await deleteSmartPlaylist((item.playlist as SmartPlaylist).id);
}

watch(
  playlists,
  () => {
    loadHomePinnedRegularTracks().catch(() => {
      homePinnedRegularTracks.value = {};
    });
  },
  { immediate: true },
);

watch(showDuplicateTracks, async (show) => {
  if (!show) {
    queue.value = queue.value.filter((track) => !track.is_duplicate);
  }

  refillQueue();

  await loadHomePinnedRegularTracks().catch(() => {
    homePinnedRegularTracks.value = {};
  });
  await loadSmartPlaylistPreviews().catch(() => {
    smartPlaylistPreviews.value = {};
  });

  if (playlistView.value) {
    await loadPlaylistPage(playlistView.value.id, playlistView.value.name);
  }
  if (smartView.value) {
    await loadSmartViewPage(smartView.value);
  }

  await loadLibraryPage({
    offset: 0,
    limit: activeNav.value === 'library' ? LIBRARY_TRACK_PAGE_SIZE : HOME_TRACK_PAGE_SIZE,
  });
  if (searchQuery.value.trim()) await loadLocalSearchPage(0);
});
// ────────────────────────────────────────────────────────────────────────────


interface PeerPlayback {
  state: 'playing' | 'paused' | 'stopped' | 'ended';
  hash?: string | null;
  title?: string | null;
  artist?: string | null;
  album?: string | null;
  position?: number;
  duration?: number;
  volume?: number | null;
  beat_seq?: number | null;
}

interface RemoteDeviceStatus {
  version: string;
  device_name?: string | null;
  device_emoji?: string | null;
  playback?: PeerPlayback | null;
}

interface Peer {
  name: string;
  host: string;
  port: number;
  addresses: string[];
  device_name?: string;
  device_emoji?: string;
  playback?: PeerPlayback | null;
}
const peers = ref<Peer[]>([]);
const remoteOutputPeer = ref<Peer | null>(null);
const remoteControlled = ref(false);
let lastRemoteBeatSeq = 0;

interface SyncProgress {
  peer: string;
  device_name?: string | null;
  device_emoji?: string | null;
  phase: string;
  total: number;
  done: number;
  message?: string;
  item_done?: number | null;
  item_total?: number | null;
}
const syncEnabled = ref(false);
const syncProgress = ref<Record<string, SyncProgress>>({});
const syncActive = computed(() => Object.values(syncProgress.value).some((progress) => (
  ['index', 'download', 'reindex', 'merging'].includes(progress.phase)
)));
const peerDeviceNames = ref<Record<string, string>>({});
const deviceEmoji = ref('🎵');
const syncBusy = ref(false);
const syncError = ref('');
const settingsActionError = ref('');
const settingsActionMessage = ref('');
const libraryDataDir = ref<string | null>(null);
const displayedLibraryDataDir = computed(() => {
  const path = libraryDataDir.value;
  if (!path?.startsWith('/sdcard/')) return path;
  const storage = (window as any).AndroidBridge?.primaryStoragePath?.();
  return storage ? `${storage}${path.slice('/sdcard'.length)}` : path;
});
let unlistenDragDrop: (() => void) | null = null;
const fileDragActive = ref(false);

const tracksByHash = computed<Record<string, Track>>(() => {
  const index: Record<string, Track> = {};
  for (const track of libraryTracks.value) {
    if (track.file_hash) index[track.file_hash] = track;
  }
  return index;
});

const remoteOutputDevices = computed(() => peers.value);

function openDeviceSettings() { openSettings('devices'); }
function onDeviceSettingsSaved(config: DeviceSettings) {
  deviceEmoji.value = config.emoji;
}

function nativeSampleRateLabel() {
  const formatted = formatSampleRate(nativeSampleRate.value);
  return formatted ? `Native rate (${formatted})` : 'Native rate';
}
async function ensureLibraryDataDir() {
  if (!libraryDataDir.value) libraryDataDir.value = await invoke<string>('get_data_dir');
  return libraryDataDir.value;
}
function maybeLoadMoreResults() {
  const content = contentRef.value;
  if (!content || content.scrollHeight - content.scrollTop - content.clientHeight > 180) return;
  if (activeNav.value === 'library') { loadMoreLibraryTracks(); return; }
  if (activeNav.value === 'playlists' && playlistTab.value === 'regular' && playlistView.value) loadMorePlaylistTracks();
  if (activeNav.value === 'playlists' && playlistTab.value === 'smart' && smartView.value) loadMoreSmartViewTracks();
}
function handleSearchInput() {
  if (localSearchTimer) clearTimeout(localSearchTimer);
  if (!searchQuery.value.trim()) {
    localSearchTracks.value = []; localSearchTotal.value = 0; localSearchOffset.value = 0;
    localSearchHasMore.value = false; localSearchLoading.value = false;
  } else {
    localSearchLoading.value = true;
    localSearchTimer = setTimeout(() => { localSearchTimer = null; void loadLocalSearchPage(0); }, 250);
  }
}

async function toggleSync() {
  if (syncBusy.value) return;
  syncBusy.value = true;
  syncError.value = '';
  const nextEnabled = !syncEnabled.value;
  syncEnabled.value = nextEnabled;
  try {
    await invoke('sync_set_enabled', { enabled: nextEnabled });
    if (nextEnabled) {
      // Kick off sync with all currently known peers
      for (const peer of peers.value) {
        invoke('sync_with_peer', { peerHost: peer.host, peerName: peer.name, peerAddresses: peer.addresses, peerPort: peer.port }).catch(() => {});
      }
    }
  } catch (error) {
    syncEnabled.value = !nextEnabled;
    syncError.value = 'Could not change LAN sync. Please try again.';
    console.error('Failed to update sync setting:', error);
  } finally { syncBusy.value = false; }
}

function syncPeer(peer: Peer) {
  invoke('sync_with_peer', { peerHost: peer.host, peerName: peer.name, peerAddresses: peer.addresses, peerPort: peer.port }).catch(() => {});
}

async function startOnboardingSync() {
  activeNav.value = 'discovery';
  showMobileNav.value = false;

  if (!syncEnabled.value) {
    await toggleSync();
    return;
  }

  peers.value.forEach((peer) => syncPeer(peer));
}

function percent(value: number, total: number) {
  if (!Number.isFinite(value) || !Number.isFinite(total) || total <= 0) return 0;
  return Math.max(0, Math.min(100, (value / total) * 100));
}

function syncOverallPercent(progress: SyncProgress) {
  return percent(progress.done, progress.total);
}

function syncItemPercent(progress: SyncProgress) {
  if (progress.phase !== 'download') return syncOverallPercent(progress);
  const itemDone = progress.item_done ?? 0;
  const itemTotal = progress.item_total ?? 0;
  return itemTotal > 0 ? percent(itemDone, itemTotal) : 0;
}

function syncStatusText(progress: SyncProgress) {
  if (progress.phase === 'index') return progress.message || 'Fetching index';
  if (progress.phase === 'download') return progress.message || 'Downloading track';
  if (progress.phase === 'reindex') return 'Indexing downloaded tracks';
  if (progress.phase === 'merging') return progress.message || 'Merging library data';
  if (progress.phase === 'done') return progress.message || 'Sync complete';
  if (progress.phase === 'error') return progress.message || 'Sync failed';
  return progress.message || progress.phase;
}

function syncCountText(progress: SyncProgress) {
  if (progress.total <= 0) return '';
  return `${progress.done}/${progress.total}`;
}

function parseSyncAddedCount(message?: string | null) {
  const match = message?.match(/^(\d+)\s+new track/i);
  return match ? Number(match[1]) : null;
}

function addSessionFile(session: LogSession, file: string | null | undefined) {
  const value = file?.trim();
  if (!value) return;
  if (session.files.some((existing) => existing.trim().toLowerCase() === value.toLowerCase())) return;
  session.files.push(value);
}

function peerLabel(peer: Peer) {
  return peer.device_name || peerDeviceNames.value[peer.name] || peer.name;
}

function samePeer(a: Peer | null | undefined, b: Peer | null | undefined) {
  return !!a && !!b && a.host === b.host && a.port === b.port;
}

function remotePeerArgs(peer: Peer) {
  return { peerHost: peer.host, peerAddresses: peer.addresses, peerPort: peer.port };
}

function isRemoteOutputPeer(peer: Peer) {
  return samePeer(remoteOutputPeer.value, peer);
}

function peerPlaybackLabel(peer: Peer) {
  switch (peer.playback?.state) {
    case 'playing': return 'Playing';
    case 'paused': return 'Paused';
    case 'stopped': return 'Stopped';
    case 'ended': return 'Finished';
    default: return 'Idle';
  }
}

function peerPlaybackClass(peer: Peer) {
  return `peer-status-${peer.playback?.state ?? 'idle'}`;
}

function peerNowPlayingText(peer: Peer) {
  const playback = peer.playback;
  if (!playback) return '';
  const title = playback.title?.trim();
  const artist = playback.artist?.trim();
  const album = playback.album?.trim();
  if (title) return title;
  if (artist) return artist;
  return album || '';
}

watch(peers, (list) => {
  if (!remoteOutputPeer.value) return;
  const updated = list.find((peer) => samePeer(peer, remoteOutputPeer.value));
  if (updated) {
    remoteOutputPeer.value = updated;
    return;
  }
  remoteOutputPeer.value = null;
  stopTicker();
  refreshPlaybackState().catch(() => {});
});

const currentTrack = computed<{ title: string; artist: string; colors: [string, string] }>(() => {
  if (nowPlaying.value) {
    return {
      title: nowPlaying.value.title || nowPlaying.value.path,
      artist: artistLabel(nowPlaying.value.artist),
      colors: placeholderCoverColors(nowPlaying.value.file_hash),
    };
  }
  const rp = remoteOutputPeer.value?.playback;
  if (rp && (rp.title || rp.hash)) {
    return {
      title: rp.title || 'Unknown',
      artist: artistLabel(rp.artist),
      colors: placeholderCoverColors(rp.hash ?? null),
    };
  }
  return { title: 'No track', artist: '', colors: placeholderCoverColors(null) };
});

const beatIntensity = computed(() => {
  if (BEAT_AMP <= 0) return 0;
  return Math.max(0, Math.min(1.4, (beatScale.value - 1) / BEAT_AMP));
});

const currentCoverUrl = computed(() => coverUrl(nowPlaying.value?.cover_hash, 'medium'));

const currentRarityColor = computed(() => {
  const rarity = highlightedRarity(nowPlaying.value?.rarity ?? null);
  return rarity ? activeThemeColors.value[rarityColorName(rarity)] : null;
});

const detailBackdropWashStyle = computed(() => {
  const [colorA, colorB] = currentTrack.value.colors;
  const pulse = beatIntensity.value;
  return {
    background: `radial-gradient(circle at 18% 20%, ${colorA} 0%, transparent ${Math.max(28, 46 - pulse * 5)}%), radial-gradient(circle at 82% 18%, ${colorB} 0%, transparent ${Math.max(26, 44 - pulse * 4)}%), linear-gradient(180deg, ${translucent('bg', 22)}, ${translucent('bg', 74)} 38%, ${translucent('bg', 95)})`,
    opacity: (0.62 + pulse * 0.18).toFixed(2),
  };
});

const detailAuraStyle = computed(() => {
  const [colorA, colorB] = currentTrack.value.colors;
  const pulse = beatIntensity.value;
  return {
    background: `radial-gradient(circle at 34% 34%, ${colorA} 0%, transparent 48%), radial-gradient(circle at 66% 62%, ${colorB} 0%, transparent 46%), radial-gradient(circle at 50% 50%, ${translucent('text', 20)} 0%, transparent 34%)`,
    opacity: (0.42 + pulse * 0.18).toFixed(2),
    transform: `scale(${(1.01 + pulse * 0.05).toFixed(3)})`,
    filter: `blur(${(24 + pulse * 10).toFixed(0)}px) saturate(${(1.02 + pulse * 0.2).toFixed(2)})`,
  };
});

const SPECTRUM_SEGMENT_COUNT = 32;

function createEmptySpectrum() {
  return Array.from({ length: SPECTRUM_SEGMENT_COUNT }, () => 0);
}

const spectrumLevels = ref<number[]>(createEmptySpectrum());

const spectrumSegments = Array.from({ length: SPECTRUM_SEGMENT_COUNT }, (_, index) => {
  const seed = (Math.sin(index * 12.9898) + 1) * 0.5;
  return {
    index,
    angle: (index / SPECTRUM_SEGMENT_COUNT) * 360,
    width: `${(3.2 + seed * 1.7).toFixed(1)}px`,
    height: `${(12 + seed * 16).toFixed(1)}px`,
    glow: `${(6 + seed * 10).toFixed(1)}px`,
  };
});

const detailSpectrumStyle = computed(() => ({
  '--ring-pulse': beatIntensity.value.toFixed(3),
}));

function spectrumSpokeStyle(segment: (typeof spectrumSegments)[number]) {
  return {
    transform: `rotate(${segment.angle}deg)`,
  };
}

function spectrumBarStyle(segment: (typeof spectrumSegments)[number]) {
  const level = spectrumLevels.value[segment.index] ?? 0;
  const pulse = beatIntensity.value;
  const colorA = currentTrack.value.colors[segment.index % 2];
  const colorB = currentTrack.value.colors[(segment.index + 1) % 2];
  const scale = 0.2 + level * 1.9 + pulse * 0.14;
  const lift = 3 + level * 18 + pulse * 5;
  const opacity = Math.min(1, 0.16 + level * 0.88 + pulse * 0.06);

  return {
    '--bar-width': segment.width,
    '--bar-height': segment.height,
    '--bar-scale': scale.toFixed(3),
    '--bar-lift': `${lift.toFixed(1)}px`,
    background: `linear-gradient(180deg, ${colorA} 0%, ${translucent('text', 95)} 58%, ${colorB} 100%)`,
    boxShadow: `0 0 ${segment.glow} ${translucent('text', Number((8 + level * 36).toFixed(1)))}`,
    filter: `saturate(${(1 + level * 0.7).toFixed(2)})`,
    opacity: opacity.toFixed(3),
  };
}

const mobileSeekActive = ref(false);
const seekPreviewPos = ref<number | null>(null);
const showDetail = ref(false);
useTransientHistoryEntry(() => showDetail.value && !!nowPlaying.value, () => { showDetail.value = false; });
function openPlayerArtist(name: string) {
  showDetail.value = false;
  showQueueMenu.value = false;
  showDeviceMenu.value = false;
  openArtist(name);
}

const SPECTRUM_POLL_INTERVAL_MS = 50;
let spectrumPollTimer: ReturnType<typeof setInterval> | null = null;
let spectrumPollPending = false;
let spectrumPollVersion = 0;
const spectrumDocumentVisible = ref(document.visibilityState === 'visible');
const spectrumActive = computed(() => spectrumDocumentVisible.value && !reducedMotion.value
  && (appearance.footerSpectrum || showDetail.value)
  && isPlaying.value && !!nowPlaying.value && !remoteOutputPeer.value && seekPreviewPos.value === null);

function normalizeSpectrum(values: number[]) {
  return Array.from({ length: SPECTRUM_SEGMENT_COUNT }, (_, index) => {
    const value = values[index] ?? 0;
    return Number.isFinite(value) ? Math.max(0, Math.min(1, value)) : 0;
  });
}

function resetSpectrum() {
  spectrumLevels.value = createEmptySpectrum();
}

async function refreshSpectrum(version = spectrumPollVersion) {
  if (version !== spectrumPollVersion || spectrumPollPending || !spectrumActive.value) {
    return;
  }

  spectrumPollPending = true;
  try {
    const next = await invoke<number[]>('playback_spectrum');
    if (version !== spectrumPollVersion || !spectrumActive.value) return;
    spectrumLevels.value = normalizeSpectrum(next);
  } catch (_) {
    if (version !== spectrumPollVersion) return;
    resetSpectrum();
  } finally {
    spectrumPollPending = false;
  }
}

function startSpectrumPolling() {
  if (spectrumPollTimer || !spectrumActive.value) return;
  spectrumPollVersion += 1;
  const version = spectrumPollVersion;
  void refreshSpectrum(version);
  spectrumPollTimer = setInterval(() => {
    void refreshSpectrum(version);
  }, SPECTRUM_POLL_INTERVAL_MS);
}

function stopSpectrumPolling(reset = true) {
  spectrumPollVersion += 1;
  if (spectrumPollTimer) {
    clearInterval(spectrumPollTimer);
    spectrumPollTimer = null;
  }
  if (reset) resetSpectrum();
}

// ── 3D cover card ──────────────────────────────────────────────────────────
const cardRotX = ref(0);
const cardRotY = ref(0);
const cardTX = ref(0);   // translation X in px
const cardTY = ref(0);   // translation Y in px
const cardInteracting = ref(false);
const cardDragging = ref(false);
let cardAmbientRaf = 0;
let cardSpringRaf = 0;

const MAX_TILT = 18;      // max tilt degrees from hover
const MAX_TILT_DRAG = 4;  // max tilt degrees while dragging
const MAX_TRANS = 100;    // max translate px from interaction
const AMBIENT_R = 10;    // ambient rotation radius in degrees
const AMBIENT_PERIOD = 8000; // ms for one ambient orbit

function startAmbient() {
  const t0 = performance.now();
  function tick(now: number) {
    if (cardInteracting.value) { cardAmbientRaf = requestAnimationFrame(tick); return; }
    const phase = ((now - t0) / AMBIENT_PERIOD) * Math.PI * 2;
    cardRotY.value = AMBIENT_R * Math.sin(phase);
    cardRotX.value = AMBIENT_R * 0.5 * Math.sin(phase * 2);
    cardAmbientRaf = requestAnimationFrame(tick);
  }
  cardAmbientRaf = requestAnimationFrame(tick);
}

function stopAmbient() {
  cancelAnimationFrame(cardAmbientRaf);
}

function springBack() {
  if (reducedMotion.value || !appearance.album3d) return;
  cancelAnimationFrame(cardSpringRaf);
  const FACTOR = 0.15;
  function tick() {
    cardRotX.value *= (1 - FACTOR);
    cardRotY.value *= (1 - FACTOR);
    cardTX.value   *= (1 - FACTOR);
    cardTY.value   *= (1 - FACTOR);
    if (Math.abs(cardRotX.value) > 0.05 || Math.abs(cardRotY.value) > 0.05 ||
        Math.abs(cardTX.value) > 0.05 || Math.abs(cardTY.value) > 0.05) {
      cardSpringRaf = requestAnimationFrame(tick);
    } else {
      cardRotX.value = 0; cardRotY.value = 0;
      cardTX.value = 0;   cardTY.value = 0;
    }
  }
  cardSpringRaf = requestAnimationFrame(tick);
}


// Plain (non-reactive) vars for pending mouse/touch values — flushed to refs via RAF
let _pendX = 0;
let _pendY = 0;
let _pendTX = 0;
let _pendTY = 0;
let _mouseRafId = 0;

function _flushCardRot() {
  cardRotX.value = _pendX;
  cardRotY.value = _pendY;
  cardTX.value = _pendTX;
  cardTY.value = _pendTY;
  _mouseRafId = 0;
}

function _scheduleFlush() {
  if (!_mouseRafId) _mouseRafId = requestAnimationFrame(_flushCardRot);
}

let _mouseDown = false;

function onCardMouseMove(e: MouseEvent) {
  if (reducedMotion.value || !appearance.album3d) return;
  const el = e.currentTarget as HTMLElement;
  const r = el.getBoundingClientRect();
  const nx = (e.clientX - (r.left + r.width / 2)) / (r.width / 2);   // -1..1
  const ny = (e.clientY - (r.top + r.height / 2)) / (r.height / 2);  // -1..1
  const tiltMax = _mouseDown ? MAX_TILT_DRAG : MAX_TILT;
  _pendY = nx * tiltMax;
  _pendX = -ny * tiltMax;
  _pendTX = _mouseDown ? nx * MAX_TRANS : 0;
  _pendTY = _mouseDown ? ny * MAX_TRANS : 0;
  _scheduleFlush();
}

function onCardMouseDown() {
  if (reducedMotion.value || !appearance.album3d) return;
  _mouseDown = true;
  cardDragging.value = true;
}

function onCardMouseUp() {
  _mouseDown = false;
  cardDragging.value = false;
}

function onCardMouseLeave() {
  _mouseDown = false;
  cardDragging.value = false;
  cardInteracting.value = false;
  springBack();
}

function onCardMouseEnter() {
  if (reducedMotion.value || !appearance.album3d) return;
  cancelAnimationFrame(cardSpringRaf);
  cardInteracting.value = true;
}

let cardTouchStartX = 0;
let cardTouchStartY = 0;

function onCardTouchStart(e: TouchEvent) {
  if (reducedMotion.value || !appearance.album3d) return;
  cardInteracting.value = true;
  cardDragging.value = true;
  cancelAnimationFrame(cardSpringRaf);
  cardTouchStartX = e.touches[0].clientX;
  cardTouchStartY = e.touches[0].clientY;
}

function onCardTouchMove(e: TouchEvent) {
  if (reducedMotion.value || !appearance.album3d) return;
  e.preventDefault();
  const dx = e.touches[0].clientX - cardTouchStartX;
  const dy = e.touches[0].clientY - cardTouchStartY;
  _pendY  = Math.max(-MAX_TILT_DRAG, Math.min(MAX_TILT_DRAG, dx * 0.1));
  _pendX  = Math.max(-MAX_TILT_DRAG, Math.min(MAX_TILT_DRAG, -dy * 0.1));
  _pendTX = Math.max(-MAX_TRANS, Math.min(MAX_TRANS, dx * 0.25));
  _pendTY = Math.max(-MAX_TRANS, Math.min(MAX_TRANS, dy * 0.25));
  _scheduleFlush();
}

function onCardTouchEnd() {
  cardInteracting.value = false;
  cardDragging.value = false;
  springBack();
}

watch([showDetail, reducedMotion, () => appearance.album3d], ([open, reduce, album3d]) => {
  stopAmbient();
  cancelAnimationFrame(cardSpringRaf);
  if (_mouseRafId) cancelAnimationFrame(_mouseRafId);
  _mouseRafId = 0;
  cardRotX.value = 0;
  cardRotY.value = 0;
  cardTX.value = 0;
  cardTY.value = 0;
  _mouseDown = false;
  cardInteracting.value = false;
  cardDragging.value = false;
  if (open && !reduce) {
    if (album3d) startAmbient();
  }
});
watch(reducedMotion, (reduce) => {
  if (!reduce) return;
  if (beatRafId !== null) cancelAnimationFrame(beatRafId);
  beatRafId = null;
  beatScale.value = 1;
  for (const id of scheduledBeatTimeoutIds) clearTimeout(id);
  scheduledBeatTimeoutIds.clear();
});

watch(() => isPlaying.value && appearance.desktopIconAnimation && !reducedMotion.value, enabled => {
  void invoke('set_desktop_icon_motion', { enabled }).catch(console.error);
}, { immediate: true });

watch(() => nowPlaying.value?.id, () => {
  cancelSeekGesture();
});

// Both visualizations consume one current-output FFT stream. Invalidate in-flight
// responses synchronously when playback, the track, or a seek changes.
watch([spectrumActive, () => nowPlaying.value?.id, seekPreviewPos], () => {
  stopSpectrumPolling();
  startSpectrumPolling();
}, { flush: 'sync' });
// ────────────────────────────────────────────────────────────────────────────

const { renderedPosition, reconcile: reconcileProgress } = usePlaybackProgress({
  position: currentTime, duration, playing: isPlaying, preview: seekPreviewPos, reducedMotion,
  identity: () => `${remoteOutputPeer.value?.name ?? 'local'}:${nowPlaying.value?.id ?? ''}`,
});

const displayProgressPercent = computed(() => {
  const pos = seekPreviewPos.value ?? renderedPosition.value;
  return duration.value > 0 ? Math.max(0, Math.min(100, (pos / duration.value) * 100)) : 0;
});

function queuedSourceHasMore() {
  return !!queuedPagedSource.value?.hasMore;
}

/**
 * Extends the playback source at the moment the queue reaches the loaded
 * boundary.  It deliberately uses the same page commands as scrolling, but
 * keeps its own track array so changing the Library filter cannot redirect an
 * already playing queue.
 */
async function loadNextQueuedSourcePage(): Promise<boolean> {
  const source = queuedPagedSource.value;
  if (!source || !source.hasMore || queuedPageLoading.value) return false;
  queuedPageLoading.value = true;
  if (source.kind === 'library') libraryLoadingMore.value = true;
  if (source.kind === 'regular-playlist' && playlistView.value?.id === source.playlistId) {
    playlistView.value.loadingMore = true;
  }
  if (source.kind === 'smart-playlist' && smartView.value?.id === source.playlist.id) {
    smartViewLoadingMore.value = true;
  }
  try {
    if (source.kind === 'library') {
      const offset = queueLibraryTracks.value.length;
      const page = await invoke<TrackPage>('get_tracks_page', {
        query: source.query || null,
        limit: LIBRARY_TRACK_PAGE_SIZE,
        offset,
        includeDuplicates: source.includeDuplicates,
      });
      // Playback may have switched sources while the request was in flight.
      if (queuedPagedSource.value !== source) return false;
      queueLibraryTracks.value = [...queueLibraryTracks.value, ...page.tracks];
      source.hasMore = page.has_more;
      if (libraryLoadedQuery.value === source.query) {
        libraryTracks.value = [...libraryTracks.value, ...page.tracks];
        libraryHasMore.value = page.has_more;
      }
      return page.tracks.length > 0;
    }

    if (source.kind === 'regular-playlist') {
      const offset = queuePlaylistTracks.value.length;
      const page = await invoke<TrackPage>('get_playlist_tracks_page', {
        playlistId: source.playlistId,
        limit: LIBRARY_TRACK_PAGE_SIZE,
        offset,
        includeDuplicates: source.includeDuplicates,
      });
      if (queuedPagedSource.value !== source) return false;
      queuePlaylistTracks.value = [...queuePlaylistTracks.value, ...page.tracks];
      source.hasMore = page.has_more;
      if (playlistView.value?.id === source.playlistId) {
        playlistView.value = {
          ...playlistView.value,
          tracks: [...playlistView.value.tracks, ...page.tracks],
          total: page.total,
          hasMore: page.has_more,
          loadingMore: false,
        };
      }
      return page.tracks.length > 0;
    }

    const offset = queuePlaylistTracks.value.length;
    const page = await invoke<TrackPage>('get_smart_playlist_tracks_page', {
      rulesJson: JSON.stringify(source.playlist.rules),
      matchMode: source.playlist.match,
      limit: LIBRARY_TRACK_PAGE_SIZE,
      offset,
      includeDuplicates: source.includeDuplicates,
    });
    if (queuedPagedSource.value !== source) return false;
    queuePlaylistTracks.value = [...queuePlaylistTracks.value, ...page.tracks];
    source.hasMore = page.has_more;
    if (smartView.value?.id === source.playlist.id) {
      smartViewTracks.value = [...smartViewTracks.value, ...page.tracks];
      smartViewTotal.value = page.total;
      smartViewHasMore.value = page.has_more;
    }
    return page.tracks.length > 0;
  } catch (error) {
    console.error('Failed to load the next playback page:', error);
    return false;
  } finally {
    queuedPageLoading.value = false;
    if (source.kind === 'library') libraryLoadingMore.value = false;
    if (source.kind === 'regular-playlist' && playlistView.value?.id === source.playlistId) {
      playlistView.value.loadingMore = false;
    }
    if (source.kind === 'smart-playlist' && smartView.value?.id === source.playlist.id) {
      smartViewLoadingMore.value = false;
    }
  }
}

/** Return the full ordered list currently available for a given source */
function sourceList(src: QueueSource): Track[] {
  if (src === 'recent') {
    const recent = filterDuplicateTracks(recentTracks.value);
    return recent.length ? recent : filterDuplicateTracks(libraryTracks.value).slice(0, 12);
  }
  if (src === 'playlist') return queuePlaylistTracks.value;
  if (src === 'plugin') return queuePluginTracks.value;
  // 'library' – flattened in grouped order (same as libraryFlatList). Once
  // playback starts, use its stable paged copy rather than the visible filter.
  return queuedPagedSource.value?.kind === 'library'
    ? queueLibraryTracks.value
    : filterDuplicateTracks(libraryFlatList.value);
}

// IDs reserved in the cycle at the tail of the visible queue (not just played IDs).
const shuffleSeen = new Set<number>();

function resetUpcomingQueue() {
  const current = nowPlaying.value;
  shuffleSeen.clear();
  queue.value = [];
  if (!current) return;
  shuffleSeen.add(current.id);
  queueSourceIndex.value = sourceList(queueSource.value).findIndex(track => track.id === current.id);
  refillQueue();
}

function refillShuffleQueue(list: Track[], limit: number) {
  const eligible = new Map<number, number>();
  list.forEach((track, index) => {
    if (showDuplicateTracks.value || !track.is_duplicate) eligible.set(track.id, index);
  });
  if (!eligible.size) return;
  let bag = [...eligible.keys()].filter(id => !shuffleSeen.has(id));
  while (queue.value.length < limit) {
    if (!bag.length) {
      if (queuedSourceHasMore() || ((queueSource.value === 'playlist' || queueSource.value === 'plugin') && repeatMode.value !== 1)) return;
      shuffleSeen.clear();
      bag = [...eligible.keys()];
    }
    // Sample without replacement; avoid the last reserved track across a cycle boundary.
    const previous = queue.value[queue.value.length - 1]?.id ?? nowPlaying.value?.id;
    const avoid = bag.length > 1 && previous !== undefined ? bag.indexOf(previous) : -1;
    let pick = Math.floor(Math.random() * (bag.length - Number(avoid >= 0)));
    if (avoid >= 0 && pick >= avoid) pick++;
    const id = bag[pick];
    bag[pick] = bag[bag.length - 1];
    bag.pop();
    shuffleSeen.add(id);
    queueSourceIndex.value = eligible.get(id)!;
    queue.value.push(list[queueSourceIndex.value]);
  }
}

/** Fill the upcoming queue, normally just the compact preview. */
function refillQueue(limit = 5) {
  if (repeatMode.value === 2 && nowPlaying.value) {
    // repeat-one: queue is just the current track repeated
    queue.value = Array(5).fill(nowPlaying.value);
    return;
  }
  const list = sourceList(queueSource.value);
  if (!list.length) return;
  if (isShuffled.value) return refillShuffleQueue(list, limit);
  let attempts = 0;
  const maxAttempts = Math.max(list.length * 2, 8);
  while (queue.value.length < limit && attempts < maxAttempts) {
    attempts += 1;
    const nextIdx = queueSourceIndex.value + 1;
    if (nextIdx >= list.length) {
      if (queuedSourceHasMore()) break;
      if ((queueSource.value === 'playlist' || queueSource.value === 'plugin') && repeatMode.value !== 1) break; // stop at end of finite queue sources
      queueSourceIndex.value = -1; // wrap (library or repeat-all)
    } else {
      queueSourceIndex.value = nextIdx;
    }
    if (queueSourceIndex.value >= 0) {
      const candidate = list[queueSourceIndex.value];
      if (showDuplicateTracks.value || !candidate.is_duplicate) {
        queue.value.push(candidate);
      }
    }
  }
}

/** Notify Android foreground service of current playback state. */
function syncAndroid() {
  const bridge = (window as any).AndroidBridge;
  if (!bridge) return;
  if (nowPlaying.value && (!nativeQueue.value || remoteOutputPeer.value || nativePlaybackSourceId.value)) {
    bridge.updatePlayback(
      currentTrack.value.title,
      currentTrack.value.artist,
      isPlaying.value,
      currentTime.value,
      duration.value,
      !remoteOutputPeer.value
    );
  } else {
    bridge.stopPlayback?.();
  }
}

let activeSeekGesture: { pointerId: number; element: HTMLElement; trackId: number; playbackSequence: number } | null = null;
let seekRequestSequence = 0;

function releaseSeekPointer() {
  const gesture = activeSeekGesture;
  activeSeekGesture = null;
  mobileSeekActive.value = false;
  if (gesture?.element.hasPointerCapture?.(gesture.pointerId)) gesture.element.releasePointerCapture(gesture.pointerId);
}

function cancelSeekGesture() {
  seekRequestSequence++;
  releaseSeekPointer();
  seekPreviewPos.value = null;
}

function seekPosFromEvent(e: MouseEvent | PointerEvent, el: HTMLElement): number {
  const rect = el.getBoundingClientRect();
  if (rect.width <= 0) return seekPreviewPos.value ?? currentTime.value;
  const ratio = (e.clientX - rect.left) / rect.width;
  return Math.max(0, Math.min(1, ratio)) * duration.value;
}

function mobileSeekHoldStart(e: PointerEvent) {
  if (e.button !== 0 || activeSeekGesture || !nowPlaying.value || duration.value <= 0) return;
  const el = e.currentTarget as HTMLElement;
  e.preventDefault();
  seekRequestSequence++;
  activeSeekGesture = { pointerId: e.pointerId, element: el, trackId: nowPlaying.value.id, playbackSequence: playbackTransitionSequence };
  mobileSeekActive.value = true;
  el.focus({ preventScroll: true });
  el.setPointerCapture?.(e.pointerId);
  const pos = seekPosFromEvent(e, el);
  seekPreviewPos.value = pos;
  currentTime.value = Math.round(pos);
}

function mobileSeekHoldMove(e: PointerEvent) {
  if (!activeSeekGesture || e.pointerId !== activeSeekGesture.pointerId) return;
  const pos = seekPosFromEvent(e, activeSeekGesture.element);
  seekPreviewPos.value = pos;
  currentTime.value = Math.round(pos);
}

async function mobileSeekHoldEnd(e: PointerEvent) {
  const gesture = activeSeekGesture;
  if (!gesture || e.pointerId !== gesture.pointerId) return;
  const pos = e.type === 'pointercancel' || e.type === 'lostpointercapture' ? (seekPreviewPos.value ?? currentTime.value) : seekPosFromEvent(e, gesture.element);
  // Clear capture before awaiting IPC, so a second pointerup cannot seek twice.
  releaseSeekPointer();
  if (nowPlaying.value?.id !== gesture.trackId || playbackTransitionSequence !== gesture.playbackSequence) {
    cancelSeekGesture();
    return;
  }
  await seek(pos, gesture.playbackSequence);
}

/** Start playing a specific track from a given source list at a given index */
function playFromPlaylist(tracks: Track[], index: number, pagedSource: QueuedPagedSource | null = null) {
  queuePlaylistTracks.value = [...tracks];
  queuedPagedSource.value = pagedSource;
  playTrackFrom('playlist', index);
}

function isCurrentTrack(trackId: number) {
  return nowPlaying.value?.id === trackId;
}

function isTrackPlaying(trackId: number) {
  return isCurrentTrack(trackId) && isPlaying.value;
}

async function toggleCardPlayback(src: QueueSource, index: number, trackId: number) {
  if (isCurrentTrack(trackId)) {
    await togglePlay();
    return;
  }
  await playTrackFrom(src, index);
}

function isNextTrack(trackId: number) {
  const nextTrackId = displayedQueue.value[0]?.id;
  return nextTrackId !== undefined && nextTrackId !== null && nextTrackId !== nowPlaying.value?.id && nextTrackId === trackId;
}

function restoreContentScroll(scrollTop: number | null) {
  if (scrollTop === null) return;
  nextTick(() => {
    requestAnimationFrame(() => {
      if (contentRef.value) contentRef.value.scrollTop = scrollTop;
    });
  });
}

async function playTrackFrom(src: QueueSource, index: number) {
  if (src !== 'library' && src !== 'playlist') {
    queuedPagedSource.value = null;
  }
  const list = sourceList(src);
  if (!list[index]) return;
  bumpPlaybackTransitionSequence();
  const contentScrollTop = contentRef.value?.scrollTop ?? null;
  if (!remoteOutputPeer.value && list[index].id > 0 && !list[index].plugin_source) {
    await startNativeQueue(src, list, index, isPlaying.value);
    restoreContentScroll(contentScrollTop);
    return;
  }
  const wasPlaying = isPlaying.value;
  queueSource.value = src;
  const track = list[index];
  nowPlaying.value = track;
  duration.value = track.duration_secs || 0;
  currentTime.value = 0;
  resetUpcomingQueue();
  await playTrackOnCurrentOutput(track, wasPlaying, 0);
  if (!wasPlaying) {
    isPlaying.value = false;
    stopTicker();
  } else {
    await refreshPlaybackState();
    recordPlayIfTracked(track);
    startTicker();
  }
  syncAndroid();
  restoreContentScroll(contentScrollTop);
}

/** Advance to next track in queue */
async function playNext() {
  if (playbackRestoring.value && playbackRestorePromise) await playbackRestorePromise;
  bumpPlaybackTransitionSequence();
  if (await actOnNativeQueue({ kind: 'next', index: 0 })) return;
  if (!queue.value.length && queuedPageLoading.value) return;
  while (!queue.value.length && queuedSourceHasMore()) {
    const source = queuedPagedSource.value;
    const loaded = await loadNextQueuedSourcePage();
    if (source !== queuedPagedSource.value) return;
    if (!loaded) break;
    refillQueue();
  }
  if (!queue.value.length) {
    isPlaying.value = false;
    stopTicker();
    await stopCurrentOutput();
    syncAndroid();
    return;
  }
  const next = queue.value.shift()!;
  nowPlaying.value = next;
  duration.value = next.duration_secs || 0;
  currentTime.value = 0;
  refillQueue();
  await playTrackOnCurrentOutput(next, true, 0);
  isPlaying.value = true;
  await refreshPlaybackState();
  isPlaying.value = true;
  recordPlayIfTracked(next);
  startTicker();
  syncAndroid();
}

/** Restart the current track in repeat-one or after 3s; otherwise go back. */
async function playPrev() {
  if (playbackRestoring.value && playbackRestorePromise) await playbackRestorePromise;
  bumpPlaybackTransitionSequence();
  if (await actOnNativeQueue({ kind: 'previous' })) return;
  if (nowPlaying.value && (repeatMode.value === 2 || currentTime.value > 3)) {
    currentTime.value = 0;
    await seekCurrentOutput(0);
    return;
  }
  const list = sourceList(queueSource.value).filter(track => showDuplicateTracks.value || !track.is_duplicate);
  if (!list.length) return;
  const curIdx = list.findIndex(t => t.id === nowPlaying.value?.id);
  const prevIdx = curIdx > 0 ? curIdx - 1 : list.length - 1;
  const track = list[prevIdx];
  nowPlaying.value = track;
  duration.value = track.duration_secs || 0;
  currentTime.value = 0;
  resetUpcomingQueue();
  isPlaying.value = true;
  await playTrackOnCurrentOutput(track, true, 0);
  await refreshPlaybackState();
  isPlaying.value = true;
  recordPlayIfTracked(track);
  startTicker();
  syncAndroid();
}

function jumpToQueueItem(index: number) {
  if (nativeQueue.value && !remoteOutputPeer.value) {
    void actOnNativeQueue({ kind: 'next', index });
    showQueueMenu.value = false;
    return;
  }
  // remove everything before that item, play it
  queue.value.splice(0, index);
  playNext();
  showQueueMenu.value = false;
}

interface PlaybackStatus { source_id?: string | null; video_available?: boolean; playing: boolean; finished: boolean; position: number; duration: number; source_sample_rate?: number | null; }

interface NativePlaybackSession {
  playback: PlaybackStatus;
  queue: NativeQueueView | null;
  volume: number;
  library_dir: string;
  source: { path: string; follow_growing: boolean; resource: ResourceIdentity | null } | null;
  track: Track | null;
  tracks: Track[];
}
const nativePlaybackSourceId = ref<string | null>(null);
const footerVideoTarget = ref<HTMLElement | null>(null);
const playbackVideo = ref<InstanceType<typeof PlaybackVideo> | null>(null);
const savingFrameCover = ref(false);
async function saveVideoFrameCover() {
  const menu = trackContextMenu.value;
  const video = playbackVideo.value;
  if (!menu?.fromDetail || menu.track.id !== nowPlaying.value?.id || !video || savingFrameCover.value) return;
  trackContextMenu.value = null;
  savingFrameCover.value = true;
  try {
    const png = await video.captureFrame();
    const track = await invoke<Track>('set_video_frame_cover', { id: menu.track.id, png });
    applyIdentifiedTrack(track);
  } catch (error) {
    alert(`Could not use the video frame as cover.\n${String(error)}`);
  } finally {
    savingFrameCover.value = false;
  }
}
const detailVideoTarget = ref<HTMLElement | null>(null);
const detailVideoControls = ref(false);
const detailVideoMouseHover = ref(false);
const detailVideoKeyboard = ref(true);
function moveDetailVideoPointer(event: PointerEvent) {
  if (event.pointerType !== 'mouse') return;
  detailVideoKeyboard.value = false;
  detailVideoControls.value = false;
  detailVideoMouseHover.value = !!(event.target as Element).closest('.detail-info, .detail-seek-wrap, .detail-controls');
}
let detailSwipeStart: { id: number; x: number; y: number } | null = null;
let detailWheelDistance = 0;
let detailWheelTime = 0;
function startDetailSwipe(event: PointerEvent) {
  if (!canShowPlaybackVideo.value || !event.isPrimary || event.button !== 0) return;
  detailSwipeStart = { id: event.pointerId, x: event.clientX, y: event.clientY };
  (event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
}
function endDetailSwipe(event: PointerEvent) {
  const start = detailSwipeStart;
  if (!start || start.id !== event.pointerId) return;
  detailSwipeStart = null;
  const down = event.clientY - start.y;
  const across = Math.abs(event.clientX - start.x);
  if (down >= 64 && down > across * 1.5) showDetail.value = false;
  else if (event.pointerType !== 'mouse' && Math.abs(down) < 12 && across < 12) {
    detailVideoControls.value = !detailVideoControls.value;
  }
}
function wheelDetailSwipe(event: WheelEvent) {
  if (!canShowPlaybackVideo.value || event.ctrlKey || event.deltaMode !== 0) return;
  if (event.timeStamp - detailWheelTime > 160 || event.deltaY <= Math.abs(event.deltaX)) detailWheelDistance = 0;
  detailWheelTime = event.timeStamp;
  if (event.deltaY <= Math.abs(event.deltaX)) return;
  detailWheelDistance += event.deltaY;
  if (detailWheelDistance >= 72) showDetail.value = false;
}
watch(showDetail, () => {
  if (trackContextMenu.value?.fromDetail) trackContextMenu.value = null;
  detailVideoControls.value = false;
  detailVideoMouseHover.value = false;
  detailVideoKeyboard.value = true;
  detailSwipeStart = null;
  detailWheelDistance = 0;
});
const playbackVideoTarget = computed(() => (showDetail.value ? detailVideoTarget.value : null) ?? footerVideoTarget.value);
const nativeVideoAvailable = ref(false);
const unavailableVideoSource = ref<string | null>(null);
const canShowPlaybackVideo = computed(() => !remoteOutputPeer.value && !!nativePlaybackSourceId.value && nativeVideoAvailable.value && unavailableVideoSource.value !== nativePlaybackSourceId.value);
const playbackRestoring = ref(true);
let playbackRestorePromise: Promise<void> | null = null;
let playbackRestoreDisposed = false;
let playbackContextSaveTimer: ReturnType<typeof setTimeout> | undefined;
let applyingNativeQueue = false;

function nativeQueuePage(source: QueuedPagedSource | null) {
  if (!source?.hasMore) return null;
  switch (source.kind) {
    case 'library': return { kind: source.kind, query: source.query };
    case 'regular-playlist': return { kind: source.kind, playlistId: source.playlistId };
    case 'smart-playlist': return { kind: source.kind, rulesJson: JSON.stringify(source.playlist.rules), matchMode: source.playlist.match };
  }
}

async function startNativeQueue(source: QueueSource, tracks: Track[], index: number, autoplay: boolean, position = 0) {
  remoteControlled.value = false;
  // Keep the source descriptor for switching output, not as the local transport queue.
  queueSource.value = source;
  await invoke('playback_queue_start', { request: {
    ids: tracks.map(track => track.id), index, autoplay, position,
    source,
    page: nativeQueuePage(queuedPagedSource.value),
    includeDuplicates: queuedPagedSource.value?.includeDuplicates ?? showDuplicateTracks.value,
    shuffled: isShuffled.value, repeat: repeatMode.value,
    recordHistory: source !== 'recent' || !filterDuplicateTracks(recentTracks.value).length,
  } });
  await refreshNativeQueue();
}

type NativeQueueAction = { kind: 'next'; index: number } | { kind: 'previous' | 'restart' } | { kind: 'options'; shuffled: boolean; repeat: number };

async function actOnNativeQueue(action: NativeQueueAction) {
  if (remoteOutputPeer.value || !nativeQueue.value) return false;
  const handled = await invoke<boolean>('playback_queue_action', { action });
  if (handled) await refreshNativeQueue();
  return handled;
}

function applyNativeQueue(session: NativePlaybackSession) {
  nativeQueue.value = session.queue;
  if (!session.queue) return false;
  queueSource.value = session.queue.source;
  applyingNativeQueue = true;
  isShuffled.value = session.queue.shuffled;
  repeatMode.value = session.queue.repeat;
  applyingNativeQueue = false;
  nowPlaying.value = session.queue.track;
  nativePlaybackSourceId.value = session.playback.source_id ?? null;
  nativeVideoAvailable.value = !!session.playback.video_available;
  nativeSampleRate.value = session.playback.source_sample_rate ?? nativeSampleRate.value;
  duration.value = Math.floor(session.playback.duration || session.queue.track?.duration_secs || 0);
  isPlaying.value = session.playback.playing;
  currentTime.value = Math.floor(session.playback.position);
  reconcileProgress(session.playback.position, session.playback.playing);
  if (isPlaying.value) { if (!ticker) startTicker(); } else stopTicker();
  syncAndroid();
  return true;
}

let nativeQueueSnapshotRequest = 0;
async function refreshNativeQueue() {
  if (remoteOutputPeer.value || remoteControlled.value) return;
  const sequence = playbackTransitionSequence;
  const request = ++nativeQueueSnapshotRequest;
  const session = await invoke<NativePlaybackSession>('playback_session');
  if (request !== nativeQueueSnapshotRequest || sequence !== playbackTransitionSequence || remoteOutputPeer.value || remoteControlled.value) return;
  if (applyNativeQueue(session)) void loadRecent();
}

let detailQueueLoading = false;
async function extendDetailQueue() {
  if (detailQueueLoading || repeatMode.value === 2) return;
  detailQueueLoading = true;
  try {
    if (nativeQueue.value && !remoteOutputPeer.value) {
      const sourceId = nativePlaybackSourceId.value;
      if (sourceId && await invoke<boolean>('playback_queue_extend', { sourceId })) await refreshNativeQueue();
      return;
    }
    const length = queue.value.length;
    refillQueue(Math.min(length + 20, Math.max(5, sourceList(queueSource.value).length)));
    if (queue.value.length < length + 20 && queuedSourceHasMore() && await loadNextQueuedSourcePage()) {
      refillQueue(Math.min(length + 20, Math.max(5, sourceList(queueSource.value).length)));
    }
  } catch (error) {
    console.error('Could not load upcoming tracks', error);
  } finally {
    detailQueueLoading = false;
  }
}

const detailQueueOpen = ref(false);
function setDetailQueueOpen(open: boolean) {
  if (detailQueueOpen.value === open) return;
  stopDetailQueueDrag?.();
  detailQueueOpen.value = open;
  if (open) void extendDetailQueue();
}

function toggleDetailQueue(event: MouseEvent) {
  if (!suppressDetailQueueToggle || !event.detail) setDetailQueueOpen(!detailQueueOpen.value);
  suppressDetailQueueToggle = false;
}
function dismissPlayerDetailBackdrop() {
  if (detailQueueOpen.value) setDetailQueueOpen(false);
  else showDetail.value = false;
}

function onDetailQueueScroll(event: Event) {
  const list = event.currentTarget as HTMLElement;
  if (list.scrollHeight - list.scrollTop - list.clientHeight < 120) void extendDetailQueue();
}

const detailQueueDrag = shallowRef<{ from: number; to: number; tracks: Track[] } | null>(null);
let stopDetailQueueDrag: (() => void) | undefined;
let suppressDetailQueueToggle = false;

async function moveDetailQueueItem(from: number, to: number, sourceId = nativePlaybackSourceId.value) {
  if (from === to || repeatMode.value === 2 || !displayedQueue.value[to]) return;
  if (nativeQueue.value && !remoteOutputPeer.value) {
    if (!sourceId) return;
    try {
      await invoke('playback_queue_move', { sourceId, from, to, expected: displayedQueue.value.map(track => track.id) });
      await refreshNativeQueue();
    } catch (error) {
      console.error('Could not reorder upcoming tracks', error);
    }
  } else {
    const [track] = queue.value.splice(from, 1);
    if (track) queue.value.splice(to, 0, track);
  }
}

function startDetailQueueDrag(event: PointerEvent, from: number) {
  const track = displayedQueue.value[from];
  if (detailQueueDrag.value || !event.isPrimary || event.button !== 0 || !track || displayedQueue.value.length < 2) return;
  const handle = event.currentTarget as HTMLElement;
  const details = handle.closest<HTMLElement>('.detail-queue');
  const list = details?.querySelector<HTMLElement>('.detail-queue-list');
  const firstRow = details?.querySelector('.detail-queue-toggle');
  if (!detailQueueOpen.value || !details || !list || !firstRow) return;
  stopDetailQueueDrag?.();
  const pointer = event.pointerId;
  const tracks = displayedQueue.value.slice();
  const origin = tracks.map(track => track.id);
  const sourceId = nativePlaybackSourceId.value;
  const output = remoteOutputPeer.value;
  const startX = event.clientX;
  const startY = event.clientY;
  const capture = details;
  let y = startY;
  let dragging = false;
  let to = from;
  let frame = 0;
  handle.setPointerCapture(pointer);

  function locate() {
    const bounds = list!.getBoundingClientRect();
    const hit = document.elementFromPoint(bounds.left + bounds.width / 2, Math.max(bounds.top + 1, Math.min(y, bounds.bottom - 1)));
    const row = hit?.closest<HTMLElement>('[data-queue-index]');
    const first = firstRow!.getBoundingClientRect();
    const index = y >= first.top && y < first.bottom ? 0
      : row && row.parentElement === list ? Number(row.dataset.queueIndex) : to;
    to = index;
    if (detailQueueDrag.value?.to !== to) detailQueueDrag.value = { from, to, tracks };
  }
  function scroll() {
    const bounds = list!.getBoundingClientRect();
    const edge = Math.min(42, bounds.height / 3);
    const delta = y < bounds.top + edge ? y - bounds.top - edge : Math.max(0, y - bounds.bottom + edge);
    if (delta) {
      list!.scrollTop += Math.max(-16, Math.min(16, delta / 4));
      locate();
    }
    frame = requestAnimationFrame(scroll);
  }
  function move(e: PointerEvent) {
    if (e.pointerId !== pointer) return;
    y = e.clientY;
    if (!dragging) {
      if (Math.hypot(e.clientX - startX, y - startY) < 6) return;
      dragging = true;
      capture.setPointerCapture(pointer);
      if (from === 0) suppressDetailQueueToggle = true;
      frame = requestAnimationFrame(scroll);
    }
    locate();
  }
  function end(e: PointerEvent) {
    if (e.pointerId !== pointer || (dragging && e.type === 'lostpointercapture' && e.target !== capture)) return;
    if (e.type === 'pointerup') move(e);
    const preview = detailQueueDrag.value;
    cleanup();
    if (preview && from !== to && e.type === 'pointerup' && sourceId === nativePlaybackSourceId.value && output === remoteOutputPeer.value
        && origin.every((id, i) => displayedQueue.value[i]?.id === id)) {
      detailQueueDrag.value = preview;
      void moveDetailQueueItem(from, to, sourceId).finally(() => {
        if (detailQueueDrag.value === preview) detailQueueDrag.value = null;
      });
    }
  }
  function cleanup() {
    cancelAnimationFrame(frame);
    capture.removeEventListener('pointermove', move);
    capture.removeEventListener('pointerup', end);
    capture.removeEventListener('pointercancel', end);
    capture.removeEventListener('lostpointercapture', end);
    if (capture.hasPointerCapture(pointer)) capture.releasePointerCapture(pointer);
    if (handle.hasPointerCapture(pointer)) handle.releasePointerCapture(pointer);
    detailQueueDrag.value = null;
    stopDetailQueueDrag = undefined;
  }
  stopDetailQueueDrag = cleanup;
  capture.addEventListener('pointermove', move);
  capture.addEventListener('pointerup', end);
  capture.addEventListener('pointercancel', end);
  capture.addEventListener('lostpointercapture', end);
}

watch(showDetail, (open) => { if (!open) setDetailQueueOpen(false); });
onUnmounted(() => stopDetailQueueDrag?.());

const detailQueueOrder = computed(() => {
  const drag = detailQueueDrag.value;
  if (!drag) return displayedQueue.value;
  const ordered = drag.tracks.slice();
  ordered.splice(drag.to, 0, ...ordered.splice(drag.from, 1));
  return ordered;
});
const detailQueueNext = computed(() => detailQueueOrder.value[0]);
const detailQueueRows = computed(() => repeatMode.value === 2 ? [] : detailQueueOrder.value.slice(1));

function savePlaybackContext() {
  if (playbackRestoring.value || !remoteOutputPeer.value || !nativePlaybackSourceId.value || !nowPlaying.value || !libraryDataDir.value) return;
  const source = sourceList(queueSource.value);
  // Preview playback is recovered from the native source; its temporary queue is not persisted.
  if (source.some(track => track.id <= 0) || source.length > 5000) return;
  const peer = remoteOutputPeer.value;
  const snapshot: SavedPlaybackContext = {
    version: 1, libraryDir: libraryDataDir.value, sourceId: nativePlaybackSourceId.value,
    trackId: nowPlaying.value.id, source: queueSource.value,
    sourceIds: source.map(track => track.id), queueIds: queue.value.filter(track => track.id > 0).map(track => track.id),
    sourceIndex: queueSourceIndex.value, pagedSource: queuedPagedSource.value,
    shuffled: isShuffled.value, repeat: repeatMode.value,
    shuffleSeenIds: isShuffled.value ? source.map(track => track.id).filter(id => shuffleSeen.has(id)) : undefined,
    remotePeer: peer ? { name: peer.name, host: peer.host, port: peer.port, addresses: peer.addresses } : null,
  };
  try { sessionStorage.setItem(PLAYBACK_SESSION_KEY, JSON.stringify(snapshot)); } catch { /* Playback still works if session storage is unavailable. */ }
}

watch([isShuffled, repeatMode], () => {
  if (playbackRestoring.value || applyingNativeQueue) return;
  if (nativeQueue.value && !remoteOutputPeer.value) {
    void actOnNativeQueue({ kind: 'options', shuffled: isShuffled.value, repeat: repeatMode.value }).catch(console.error);
  } else resetUpcomingQueue();
}, { flush: 'sync' });

watch([nowPlaying, nativePlaybackSourceId, queue, queueSource, queueSourceIndex, queuedPagedSource,
  queueLibraryTracks, queuePlaylistTracks, queuePluginTracks, recentTracks, isShuffled, repeatMode, remoteOutputPeer], () => {
  clearTimeout(playbackContextSaveTimer);
  if (!playbackRestoring.value) playbackContextSaveTimer = setTimeout(savePlaybackContext, 80);
}, { deep: true });

async function restorePlaybackSession() {
  const sequence = playbackTransitionSequence;
  let context: SavedPlaybackContext | null = null;
  try { context = readPlaybackContext(sessionStorage.getItem(PLAYBACK_SESSION_KEY)); } catch { /* Native state remains authoritative. */ }
  try {
    const ids = context ? [...new Set([context.trackId, ...context.sourceIds, ...context.queueIds])].filter(id => id > 0).slice(0, 5000) : [];
    const session = await invoke<NativePlaybackSession>('playback_session', { trackIds: ids });
    if (playbackRestoreDisposed || sequence !== playbackTransitionSequence) return;
    libraryDataDir.value = session.library_dir;
    nativePlaybackSourceId.value = session.playback.source_id ?? null;
    nativeVideoAvailable.value = !!session.playback.video_available;
    volume.value = Math.round(session.volume * 100);
    if (context?.remotePeer && context.libraryDir === session.library_dir) {
      try {
        const remote = await invoke<RemoteDeviceStatus>('remote_playback_status', remotePeerArgs(context.remotePeer));
        if (playbackRestoreDisposed || sequence !== playbackTransitionSequence) return;
        remoteOutputPeer.value = context.remotePeer;
        const playback = remote.playback;
        const cachedTrack = session.tracks.find(track => track.file_hash === playback?.hash);
        if (playback && playback.state !== 'stopped') {
          session.track = cachedTrack ?? { ...pluginTrack({ pluginId: 'core.remote', resourceId: playback.hash || '', title: playback.title || 'Current track', artist: playback.artist || '', album: playback.album || '', durationSeconds: playback.duration || 0, coverHash: null }), id: 0, plugin_source: undefined, file_hash: playback.hash || null };
          session.source = { path: session.track.path, follow_growing: false, resource: null };
          session.playback = { playing: playback.state === 'playing', finished: playback.state === 'ended',
            position: playback.position ?? 0, duration: playback.duration ?? 0,
            source_id: `remote:${context.remotePeer.name}:${playback.hash ?? ''}` };
          nativePlaybackSourceId.value = session.playback.source_id!;
          if (playback.volume != null) volume.value = Math.round(playback.volume * 100);
        } else { session.source = null; }
      } catch { deviceMenuError.value = 'Could not reconnect to the remote player. Using local output.'; }
    }
    if (!remoteOutputPeer.value && applyNativeQueue(session)) return;
    if (!session.source || !session.playback.source_id) {
      isPlaying.value = false;
      currentTime.value = 0;
      duration.value = 0;
      return;
    }
    let track = session.track;
    if (!track) {
      const resource = session.source.resource;
      const basename = session.source.path.replace(/\\/g, '/').split('/').pop() || 'Current track';
      track = resource ? pluginTrack(resource) : { ...pluginTrack({ pluginId: 'core.file', resourceId: session.source.path, title: basename, artist: '', album: '', durationSeconds: session.playback.duration, coverHash: null }), id: 0, path: session.source.path, plugin_source: undefined };
    }
    nowPlaying.value = track;
    duration.value = Math.floor(session.playback.duration || track.duration_secs || 0);
    isPlaying.value = session.playback.playing;
    currentTime.value = Math.floor(session.playback.position);
    reconcileProgress(session.playback.position, session.playback.playing);
    const restoresQueue = matchesPlaybackContext(context, session.library_dir, session.playback.source_id, track.id);
    if (context && restoresQueue) {
      const tracks = new Map(session.tracks.map(track => [track.id, track]));
      tracks.set(track.id, track);
      const restore = (ids: number[]) => ids.map(id => tracks.get(id)).filter((track): track is Track => !!track);
      const source = restore(context.sourceIds);
      queueSource.value = context.source;
      queueLibraryTracks.value = context.source === 'library' ? source : [];
      queuePlaylistTracks.value = context.source === 'playlist' ? source : [];
      queuePluginTracks.value = context.source === 'plugin' ? source : [];
      if (context.source === 'recent') recentTracks.value = source;
      queue.value = restore(context.queueIds).filter(item => showDuplicateTracks.value || !item.is_duplicate);
      queueSourceIndex.value = Math.max(-1, source.findIndex(track => track.id === context!.sourceIds[context!.sourceIndex]));
      const paged = context.pagedSource as QueuedPagedSource | null;
      // Paged source rules are reloaded from saved playlists, rather than trusting cached definitions.
      if (paged?.kind === 'smart-playlist') {
        if (!smartPlaylists.value.length) await loadSmartPlaylists();
        if (playbackRestoreDisposed || sequence !== playbackTransitionSequence) return;
        const playlist = smartPlaylists.value.find(playlist => playlist.id === paged.playlist?.id);
        queuedPagedSource.value = playlist ? { ...paged, playlist } : null;
      } else if (paged?.kind === 'library' && typeof paged.query === 'string' && typeof paged.includeDuplicates === 'boolean' && typeof paged.hasMore === 'boolean') {
        queuedPagedSource.value = paged;
      } else if (paged?.kind === 'regular-playlist' && Number.isSafeInteger(paged.playlistId) && typeof paged.name === 'string' && typeof paged.includeDuplicates === 'boolean' && typeof paged.hasMore === 'boolean') {
        queuedPagedSource.value = paged;
      } else { queuedPagedSource.value = null; }
      if (context.source === 'library' && !queuedPagedSource.value) queuedPagedSource.value = { kind: 'library', query: '', includeDuplicates: showDuplicateTracks.value, hasMore: false };
      isShuffled.value = context.shuffled;
      repeatMode.value = context.repeat;
      shuffleSeen.clear();
      for (const id of context.shuffleSeenIds ?? [track.id, ...context.queueIds]) shuffleSeen.add(id);
      refillQueue();
    } else if (track.plugin_source) {
      queueSource.value = 'plugin'; queuePluginTracks.value = [track]; queue.value = [];
      queueSourceIndex.value = 0; queuedPagedSource.value = null;
    }
    // Read transport state again after loading metadata; do not restart or seek the decoder.
    const status = await refreshPlaybackState();
    if (playbackRestoreDisposed || sequence !== playbackTransitionSequence) return;
    if (status.playing) startTicker();
    syncAndroid();
    if (status.finished && restoresQueue) {
      playbackRestoring.value = false;
      await handleFinishedPlayback(sequence);
    }
  } catch (error) { console.error('Failed to restore playback session', error); }
  finally { playbackRestoring.value = false; }
}

function trackForHash(hash?: string | null) {
  if (!hash) return null;
  return tracksByHash.value[hash] ?? null;
}

async function playTrackLocally(track: Track, autoplay: boolean, position = 0) {
  remoteControlled.value = false; // local action takes control back
  if (track.plugin_source) {
    const source = track.plugin_source;
    if (!source.sourceToken) {
      const recovered = await invoke<{ sourceToken: string; generation: number }>('plugin_current_source', { pluginId: source.resource.pluginId, resourceId: source.resource.resourceId });
      source.sourceToken = recovered.sourceToken; source.generation = recovered.generation;
    }
    await invoke('plugin_play_source', { pluginId: source.resource.pluginId, generation: source.generation, sourceToken: source.sourceToken });
  } else if (track.id <= 0) {
    await invoke('playback_play', { path: track.path });
  } else {
    await invoke('playback_play_track', { id: track.id });
  }
  if (position > 0) {
    await invoke('playback_seek', { position });
  }
  if (!autoplay) {
    await invoke('playback_pause');
  }
}

async function playTrackRemotely(track: Track, autoplay: boolean, position = 0, peer = remoteOutputPeer.value) {
  if (!peer) throw new Error('No remote player selected');
  if (!track.file_hash) throw new Error('Track is not indexed yet and cannot be transferred');
  await invoke('remote_playback_transfer', {
    ...remotePeerArgs(peer),
    hash: track.file_hash,
    position,
    autoplay,
  });
}

async function playTrackOnCurrentOutput(track: Track, autoplay: boolean, position = 0) {
  if (track.plugin_source) {
    if (remoteOutputPeer.value) {
      try {
        await invoke('remote_playback_pause', remotePeerArgs(remoteOutputPeer.value));
      } catch (_) {}
      remoteOutputPeer.value = null;
    }
    await playTrackLocally(track, autoplay, position);
    return;
  }

  if (remoteOutputPeer.value) {
    await playTrackRemotely(track, autoplay, position, remoteOutputPeer.value);
  } else {
    await playTrackLocally(track, autoplay, position);
  }
}

function recordPlayIfTracked(track: Track) {
  const isActualRecentQueue = queueSource.value === 'recent' && filterDuplicateTracks(recentTracks.value).length > 0;
  if (track.id <= 0 || isActualRecentQueue) return;
  track.play_count++;
  invoke('record_play', { id: track.id }).then(() => loadRecent());
}

async function pauseCurrentOutput() {
  if (remoteOutputPeer.value) {
    await invoke('remote_playback_pause', remotePeerArgs(remoteOutputPeer.value));
  } else {
    await invoke('playback_pause');
  }
}

async function resumeCurrentOutput() {
  if (remoteOutputPeer.value) {
    await invoke('remote_playback_resume', remotePeerArgs(remoteOutputPeer.value));
  } else {
    await invoke('playback_resume');
  }
}

async function stopCurrentOutput() {
  if (remoteOutputPeer.value) {
    await invoke('remote_playback_stop', remotePeerArgs(remoteOutputPeer.value));
  } else {
    await invoke('playback_stop');
  }
}

async function seekCurrentOutput(position: number) {
  if (playbackRestoring.value && playbackRestorePromise) await playbackRestorePromise;
  if (remoteOutputPeer.value) {
    await invoke('remote_playback_seek', { ...remotePeerArgs(remoteOutputPeer.value), position });
  } else {
    await invoke('playback_seek', { position });
  }
}

function applyRemotePlaybackStatus(status: RemoteDeviceStatus): PlaybackStatus {
  const playback = status.playback;
  nativePlaybackSourceId.value = remoteOutputPeer.value && playback?.hash
    ? `remote:${remoteOutputPeer.value.name}:${playback.hash}` : null;
  if (status.device_name && remoteOutputPeer.value) {
    peerDeviceNames.value = { ...peerDeviceNames.value, [remoteOutputPeer.value.name]: status.device_name };
  }
  const remoteTrack = trackForHash(playback?.hash) ?? nowPlaying.value;
  if (remoteTrack && playback?.hash && nowPlaying.value?.id !== remoteTrack.id) {
    nowPlaying.value = remoteTrack;
  }
  isPlaying.value = playback?.state === 'playing';
  if (seekPreviewPos.value === null) currentTime.value = Math.floor(playback?.position ?? 0);
  reconcileProgress(playback?.position ?? 0, isPlaying.value);
  if ((playback?.duration ?? 0) > 0) {
    duration.value = Math.floor(playback?.duration ?? 0);
  }
  if (playback?.volume != null) {
    volume.value = Math.round(playback.volume * 100);
  }
  if (playback?.beat_seq != null && playback.beat_seq !== lastRemoteBeatSeq) {
    lastRemoteBeatSeq = playback.beat_seq;
    if (playback.state === 'playing') {
      startBeatAnimation(0);
    }
  }
  return {
    playing: isPlaying.value,
    finished: playback?.state === 'ended',
    position: playback?.position ?? 0,
    duration: playback?.duration ?? 0,
  };
}

async function capturePlaybackSnapshot() {
  if (playbackRestoring.value && playbackRestorePromise) await playbackRestorePromise;
  if (remoteOutputPeer.value || isPlaying.value) {
    try {
      await refreshPlaybackState();
    } catch (_) {
      // Keep the current UI snapshot if the active output cannot be refreshed.
    }
  }
  return {
    track: nowPlaying.value,
    position: currentTime.value,
    playing: isPlaying.value,
  };
}

async function refreshPlaybackState() {
  const sequence = playbackTransitionSequence;
  const seekSequence = seekRequestSequence;
  const output = remoteOutputPeer.value;
  const request = ++playbackStatusRequest;
  const stale = () => sequence !== playbackTransitionSequence || seekSequence !== seekRequestSequence
    || output !== remoteOutputPeer.value || request < appliedPlaybackStatusRequest;
  const snapshot = (): PlaybackStatus => ({ playing: isPlaying.value, finished: false, position: currentTime.value, duration: duration.value });
  if (remoteOutputPeer.value) {
    const st = await invoke<RemoteDeviceStatus>('remote_playback_status', remotePeerArgs(remoteOutputPeer.value));
    if (stale()) return snapshot();
    appliedPlaybackStatusRequest = request;
    return applyRemotePlaybackStatus(st);
  }
  const st = await invoke<PlaybackStatus>('playback_status');
  if (stale()) return snapshot();
  appliedPlaybackStatusRequest = request;
  nativePlaybackSourceId.value = st.source_id ?? null;
  nativeVideoAvailable.value = !!st.video_available;
  const currentTrack = nowPlaying.value;
  const metadataDuration = Math.floor(currentTrack?.duration_secs ?? 0);
  const reportedDuration = st.duration > 0 ? Math.floor(st.duration) : 0;
  isPlaying.value = st.playing;
  if (seekPreviewPos.value === null) currentTime.value = Math.floor(st.position);
  nativeSampleRate.value = st.source_sample_rate ?? nativeSampleRate.value;
  if (currentTrack?.plugin_source) {
    duration.value = Math.max(duration.value, metadataDuration, reportedDuration, currentTime.value);
  } else if (reportedDuration > 0) {
    duration.value = reportedDuration;
  }
  reconcileProgress(st.position, st.playing);
  return st;
}

let playbackStatusRequest = 0;
let appliedPlaybackStatusRequest = 0;

let ticker: ReturnType<typeof setInterval> | null = null;
let androidSyncCounter = 0;
let playbackTransitionSequence = 0;
let handlingFinishedPlayback = false;

function bumpPlaybackTransitionSequence() {
  playbackTransitionSequence += 1;
  return playbackTransitionSequence;
}

function stopTicker() {
  if (ticker) { clearInterval(ticker); ticker = null; }
}

async function handleFinishedPlayback(expectedSequence = playbackTransitionSequence) {
  if (nativeQueue.value && !remoteOutputPeer.value) return;
  if (playbackRestoring.value || remoteControlled.value || seekPreviewPos.value !== null) return; // queue advancement is owned by the controlling device
  if (expectedSequence !== playbackTransitionSequence || handlingFinishedPlayback) return;
  handlingFinishedPlayback = true;
  try {
    if (repeatMode.value === 2) {
      if (nowPlaying.value) {
        bumpPlaybackTransitionSequence();
        await playTrackOnCurrentOutput(nowPlaying.value, true, 0);
        startTicker();
        syncAndroid();
      }
    } else {
      await playNext();
    }
  } finally {
    handlingFinishedPlayback = false;
  }
}

// Non-queued previews still use playback-finished; native queues advance in Rust.

function startTicker() {
  stopTicker();
  androidSyncCounter = 0;
  ticker = setInterval(async () => {
    try {
      const transitionSequence = playbackTransitionSequence;
      const st = await refreshPlaybackState();
      // sync Android notification progress ~every 4 ticks (≈1 s)
      if (!nativeQueue.value || remoteOutputPeer.value) {
        if (++androidSyncCounter >= 4) { androidSyncCounter = 0; syncAndroid(); }
      }
      if (st.finished) {
        await handleFinishedPlayback(transitionSequence);
      }
    } catch (_) { /* ignore polling errors */ }
  }, 250);
}

async function togglePlay() {
  if (playbackRestoring.value && playbackRestorePromise) await playbackRestorePromise;
  if (remoteOutputPeer.value && !nowPlaying.value) {
    await refreshPlaybackState();
  }
  if (!nowPlaying.value) {
    if (remoteOutputPeer.value) {
      if (isPlaying.value) {
        await pauseCurrentOutput();
        stopTicker();
      } else {
        await resumeCurrentOutput();
        startTicker();
      }
      await refreshPlaybackState();
      syncAndroid();
      return;
    }
    if (libraryTracks.value.length) {
      queueLibraryTracks.value = [...libraryFlatList.value];
      queuedPagedSource.value = {
        kind: 'library',
        query: libraryLoadedQuery.value,
        includeDuplicates: showDuplicateTracks.value,
        hasMore: libraryHasMore.value,
      };
      await playTrackFrom('library', 0);
    }
    return;
  }
  if (nativeQueue.value && !remoteOutputPeer.value && !nativePlaybackSourceId.value) {
    await actOnNativeQueue({ kind: 'restart' });
    return;
  }
  if (isPlaying.value) {
    await pauseCurrentOutput();
    stopTicker();
  } else {
    await resumeCurrentOutput();
    startTicker();
  }
  await refreshPlaybackState();
  syncAndroid();
}

async function reconcileMediaControl() {
  if (playbackRestoring.value && playbackRestorePromise) await playbackRestorePromise;
  const status = await refreshPlaybackState();
  if (status.playing || status.finished) {
    if (!ticker) startTicker();
  } else {
    stopTicker();
  }
  syncAndroid();
}

async function setPlayingFromMediaControl(playing: boolean) {
  if (playbackRestoring.value && playbackRestorePromise) await playbackRestorePromise;
  if (playing) await resumeCurrentOutput();
  else await pauseCurrentOutput();
  await reconcileMediaControl();
}

const savingFooterPreview = ref(false);
const footerPreviewAction = computed(() => {
  const track = nowPlaying.value;
  if (!track || track.id > 0) return;
  return pluginPreviewLikes.value.find(action => action.pluginId === track.plugin_source?.resource.pluginId);
});
async function toggleFooterLike() {
  const track = nowPlaying.value;
  if (!track || savingFooterPreview.value) return;
  if (track.id > 0) return toggleLike(track);
  const source = track.plugin_source;
  const action = footerPreviewAction.value;
  if (!source || !action) return;
  savingFooterPreview.value = true;
  try {
    const { pluginId, resourceId } = source.resource;
    const { sourceToken } = source.sourceToken ? source : await invoke<{ sourceToken: string }>('plugin_current_source', { pluginId, resourceId });
    const imported = await pluginHost.call(pluginId, 'action', { action: action.id, payload: { sourceToken, resourceId } }) as Track | null;
    if (!imported || !Number.isSafeInteger(imported.id) || imported.id <= 0) throw new Error('Plugin did not return a saved track');
    adoptPluginTrack(pluginId, resourceId, imported);
    if (!imported.is_liked) await toggleLike(imported);
  } catch (error) {
    alert(`Could not like preview.\n${String(error)}`);
  } finally {
    savingFooterPreview.value = false;
  }
}

async function toggleLike(track: Track, e?: Event) {
  e?.stopPropagation();
  if (track.id <= 0 || pendingLikes.value.has(track.id)) return;
  pendingLikes.value.add(track.id);
  try {
    const liked = await invoke<boolean>('toggle_like', { id: track.id });
    track.is_liked = liked;
    // The same track can have separate objects after a library refresh or in another view.
    const lists = [
      libraryTracks.value, recentTracks.value, localSearchTracks.value,
      queueLibraryTracks.value, queuePlaylistTracks.value, queuePluginTracks.value, queue.value,
      playlistView.value?.tracks ?? [], smartViewTracks.value, editingSPTracks.value,
      ...Object.values(homePinnedRegularTracks.value), historyEntries.value.map(entry => entry.track),
    ];
    for (const list of lists) for (const item of list) {
      if (item.id === track.id) item.is_liked = liked;
    }
    if (nowPlaying.value?.id === track.id) nowPlaying.value.is_liked = liked;
  } catch (error) {
    console.error('Failed to toggle like', error);
  } finally {
    pendingLikes.value.delete(track.id);
  }
}

async function seek(position: number, expectedSequence = playbackTransitionSequence) {
  if (playbackRestoring.value && playbackRestorePromise) await playbackRestorePromise;
  if (!nowPlaying.value || duration.value <= 0 || !Number.isFinite(position) || expectedSequence !== playbackTransitionSequence) return;
  const request = ++seekRequestSequence;
  const pos = Math.max(0, Math.min(duration.value, position));
  const wasPlaying = isPlaying.value;
  let finished = false;
  seekPreviewPos.value = pos;
  currentTime.value = Math.round(pos);
  try {
    await seekCurrentOutput(pos);
    if (request !== seekRequestSequence || expectedSequence !== playbackTransitionSequence) return;
    const status = await refreshPlaybackState();
    if (request !== seekRequestSequence || expectedSequence !== playbackTransitionSequence) return;
    currentTime.value = Math.floor(status.position);
    if (status.playing) startTicker(); else stopTicker();
    finished = status.finished && wasPlaying;
    syncAndroid();
  } catch (error) {
    if (request === seekRequestSequence) {
      seekPreviewPos.value = null;
      deviceMenuError.value = 'Could not seek. Please try again.';
      await refreshPlaybackState().catch(() => {});
    }
    console.error('Failed to seek', error);
  } finally {
    if (request === seekRequestSequence) seekPreviewPos.value = null;
  }
  if (finished && expectedSequence === playbackTransitionSequence) await handleFinishedPlayback(expectedSequence);
}

let volumeChangeSequence = 0;
let pendingVolumeChange: { value: number; previous: number; sequence: number; peer: ReturnType<typeof remotePeerArgs> | null } | null = null;
let volumeChangeRunning = false;
async function flushVolumeChanges() {
  volumeChangeRunning = true;
  try {
    while (pendingVolumeChange) {
      const change = pendingVolumeChange;
      pendingVolumeChange = null;
      try {
        if (change.peer) await invoke('remote_playback_volume', { ...change.peer, value: change.value / 100 });
        else await invoke('playback_set_volume', { value: change.value / 100 });
      } catch (error) {
        if (change.sequence === volumeChangeSequence) volume.value = change.previous;
        deviceMenuError.value = 'Could not change playback volume. Please try again.';
        console.error('Failed to change playback volume', error);
      }
    }
  } finally { volumeChangeRunning = false; }
}
async function applyVolume(value: number) {
  if (playbackRestoring.value && playbackRestorePromise) await playbackRestorePromise;
  const previous = volume.value;
  const next = Math.round(Math.max(0, Math.min(100, value)));
  if (previous > 0) rememberAudibleVolume(previous);
  if (next > 0) rememberAudibleVolume(next);
  volume.value = next;
  pendingVolumeChange = { value: next, previous, sequence: ++volumeChangeSequence,
    peer: remoteOutputPeer.value ? remotePeerArgs(remoteOutputPeer.value) : null };
  if (!volumeChangeRunning) await flushVolumeChanges();
}

async function toggleMute() {
  if (playbackRestoring.value && playbackRestorePromise) await playbackRestorePromise;
  await applyVolume(volume.value > 0 ? 0 : volumeBeforeMute.value);
}

async function refreshOutputDevices() {
  if (audioLoading.value) return;
  audioLoading.value = true;
  deviceMenuError.value = '';
  try {
    const res = await invoke<DeviceList>('get_output_devices');
    outputDevices.value = res.devices;
    currentDevice.value = res.current;
    currentSampleRate.value = res.current_sample_rate;
    const status = await invoke<PlaybackStatus>('playback_status');
    nativeSampleRate.value = status.source_sample_rate ?? null;
  } catch {
    deviceMenuError.value = 'Could not load audio outputs. Please try again.';
  } finally { audioLoading.value = false; }
}
async function toggleDeviceMenu() {
  const willOpen = !showDeviceMenu.value;
  if (willOpen) {
    showQueueMenu.value = false;
    showUserMenu.value = false;
    await refreshOutputDevices();
  }
  showDeviceMenu.value = willOpen;
}

function toggleQueueMenu() {
  const willOpen = !showQueueMenu.value;
  if (willOpen) {
    showDeviceMenu.value = false;
    showUserMenu.value = false;
  }
  showQueueMenu.value = !showQueueMenu.value;
}

async function applyLocalOutput(name: string | null, sampleRate: number | null, keepOpen = false) {
  if (audioBusy.value) return;
  audioBusy.value = true;
  deviceMenuError.value = '';
  try {
    const previousRemotePeer = remoteOutputPeer.value;
    const snapshot = previousRemotePeer ? await capturePlaybackSnapshot() : null;
    await invoke('set_output_device', { name, sampleRate });
    selectedOutputDevice.value = name;
    if (previousRemotePeer && snapshot) {
      const tracks = sourceList(queueSource.value);
      const index = tracks.findIndex(track => track.id === snapshot.track?.id);
      if (snapshot.track && snapshot.track.id > 0 && !snapshot.track.plugin_source) {
        if (snapshot.playing) await invoke('remote_playback_pause', remotePeerArgs(previousRemotePeer));
        remoteOutputPeer.value = null;
        await startNativeQueue(queueSource.value, index < 0 ? [snapshot.track] : tracks, Math.max(0, index), snapshot.playing, snapshot.position);
        await refreshOutputDevices();
        if (!keepOpen) showDeviceMenu.value = false;
        return;
      }
      if (snapshot.track) await playTrackLocally(snapshot.track, false, snapshot.position);
      if (snapshot.playing) await invoke('remote_playback_pause', remotePeerArgs(previousRemotePeer));
      remoteOutputPeer.value = null;
      if (snapshot.playing && snapshot.track) await invoke('playback_resume');
      const state = await refreshPlaybackState();
      if (state.playing) startTicker(); else stopTicker();
      syncAndroid();
    }
    await refreshOutputDevices();
    if (!keepOpen) showDeviceMenu.value = false;
  } catch {
    deviceMenuError.value = 'Could not switch audio output. Please try again.';
  } finally { audioBusy.value = false; }
}
async function pickLocalDevice(name: string, sampleRate?: number | null, keepOpen = false) {
  const nextName = name === currentDevice.value && sampleRate === undefined && !remoteOutputPeer.value ? null : name;
  await applyLocalOutput(nextName, sampleRate ?? null, keepOpen);
}
async function pickLocalSampleRate(device: AudioDevice, sampleRate: number | null) {
  await applyLocalOutput(device.name, sampleRate, true);
}
function selectSettingsOutput(name: string) {
  void applyLocalOutput(name || null, null, true);
}
function selectSettingsSampleRate(sampleRate: number | null) {
  void applyLocalOutput(selectedOutputDevice.value, sampleRate, true);
}

async function pickRemoteDevice(peer: Peer) {
  deviceMenuError.value = '';
  try {
    if (isRemoteOutputPeer(peer)) {
      showDeviceMenu.value = false;
      return;
    }
    const previousRemotePeer = remoteOutputPeer.value;
    const snapshot = await capturePlaybackSnapshot();
    if (snapshot.track) {
      await playTrackRemotely(snapshot.track, false, snapshot.position, peer);
    }
    if (snapshot.playing) {
      if (previousRemotePeer) {
        await invoke('remote_playback_pause', remotePeerArgs(previousRemotePeer));
      } else {
        await invoke('playback_pause');
      }
      if (snapshot.track) {
        await invoke('remote_playback_resume', remotePeerArgs(peer));
      }
    }
    remoteOutputPeer.value = peer;
    resetUpcomingQueue();
    const st = await refreshPlaybackState();
    if (st.playing) startTicker(); else stopTicker();
    syncAndroid();
    showDeviceMenu.value = false;
  } catch (e: any) {
    deviceMenuError.value = String(e ?? 'Failed to switch to remote player');
  }
}

function onDocClick(e: MouseEvent) {
  if (!(e.target as HTMLElement).closest(".user-menu-wrapper")) {
    showUserMenu.value = false;
  }
  if (!(e.target as HTMLElement).closest(".device-menu-wrapper")) {
    showDeviceMenu.value = false;
  }
  if (!(e.target as HTMLElement).closest(".queue-menu-wrapper")) {
    showQueueMenu.value = false;
  }
  if (!(e.target as HTMLElement).closest(".track-context-menu-wrapper")) {
    trackContextMenu.value = null;
  }
  if (!(e.target as HTMLElement).closest(".home-pinned-context-menu-wrapper")) {
    homePinnedContextMenu.value = null;
  }
  if (!(e.target as HTMLElement).closest(".add-to-playlist-menu-wrapper")) {
    addToPlaylistMenu.value = null;
  }
}

function onKeyDown(e: KeyboardEvent) {
  if (showDetail.value && canShowPlaybackVideo.value && e.key === 'Tab') {
    detailVideoKeyboard.value = true;
  }
  if (e.defaultPrevented) return;
  const target = e.target as HTMLElement | null;
  if (target && (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA' || target.closest('select, button, a, [role=switch], [role=slider]') || target.isContentEditable)) {
    return; // Don't trigger if typing
  }

  if (e.code === 'Space') {
    e.preventDefault();
    togglePlay();
  } else if (e.code === 'ArrowLeft') {
    e.preventDefault();
    playPrev();
  } else if (e.code === 'ArrowRight') {
    e.preventDefault();
    playNext();
  }
}

function countUniqueArtists(tracks: Track[]) {
  return new Set(
    tracks
      .map((track) => track.artist?.trim())
      .filter((artist): artist is string => !!artist)
  ).size;
}

function countUniqueAlbums(tracks: Track[]) {
  return new Set(
    tracks
      .filter((track) => !!track.album?.trim())
      .map((track) => `${track.artist?.trim() ?? ''}\u0000${track.album?.trim()}`)
  ).size;
}

const filteredTracks = computed(() => {
  // Filtering is performed by SQLite before the page crosses the Tauri bridge.
  return libraryTracks.value;
});

const searchResults = computed(() => {
  return localSearchTracks.value;
});

const visibleRecentTracks = computed(() => filterDuplicateTracks(recentTracks.value));

const searchRecentTracks = computed(() => {
  if (visibleRecentTracks.value.length) return visibleRecentTracks.value.slice(0, 10);
  return filterDuplicateTracks(libraryTracks.value).slice(0, 10);
});

const searchArtistCount = computed(() => countUniqueArtists(searchResults.value));
const searchAlbumCount = computed(() => countUniqueAlbums(searchResults.value));

const localSearchPageLabel = computed(() => {
  if (localSearchTotal.value === 0 || localSearchTracks.value.length === 0) return '0 tracks';
  const first = localSearchOffset.value + 1;
  const last = localSearchOffset.value + localSearchTracks.value.length;
  return `${first}–${last} of ${localSearchTotal.value}`;
});
const libraryPageLoading = computed(() => libraryLoading.value || localSearchLoading.value);

const groupedByArtist = computed(() => {
  const map = new Map<string, Track[]>();
  for (const t of filteredTracks.value) {
    const key = t.artist || ''; // '' = unknown artist
    if (!map.has(key)) map.set(key, []);
    map.get(key)!.push(t);
  }
  return map;
});

// Flat ordered list matching sourceList('library') – used to get correct indices for playTrackFrom
const libraryFlatList = computed<Track[]>(() => {
  const flat: Track[] = [];
  for (const [, tracks] of groupedByArtist.value) flat.push(...tracks);
  return flat.length ? flat : libraryTracks.value;
});

let libraryFilterTimer: ReturnType<typeof setTimeout> | null = null;
let localSearchTimer: ReturnType<typeof setTimeout> | null = null;
let libraryPageRequest = 0;
let localSearchRequest = 0;

watch(libraryQuery, () => {
  if (libraryFilterTimer) clearTimeout(libraryFilterTimer);
  libraryFilterTimer = setTimeout(() => {
    void loadLibraryPage({ offset: 0, limit: LIBRARY_TRACK_PAGE_SIZE });
  }, 250);
});

async function loadLibrary() {
  return loadLibraryPage({
    offset: 0,
    limit: activeNav.value === 'library' ? LIBRARY_TRACK_PAGE_SIZE : HOME_TRACK_PAGE_SIZE,
  });
}

async function loadLibraryPage({
  offset = 0,
  limit = LIBRARY_TRACK_PAGE_SIZE,
  append = false,
}: { offset?: number; limit?: number; append?: boolean } = {}) {
  const request = ++libraryPageRequest;
  const query = append
    ? libraryLoadedQuery.value
    : (activeNav.value === 'library' ? libraryQuery.value.trim() : '');
  if (append) libraryLoadingMore.value = true;
  else libraryLoading.value = true;
  try {
    const page = await invoke<TrackPage>('get_tracks_page', {
      query: query || null,
      limit,
      offset,
      includeDuplicates: showDuplicateTracks.value,
    });
    if (request !== libraryPageRequest) return;
    libraryTracks.value = append
      ? [...libraryTracks.value, ...page.tracks]
      : page.tracks;
    libraryTotal.value = page.total;
    if (!append) {
      libraryOffset.value = page.offset;
      libraryLoadedQuery.value = query;
    }
    libraryHasMore.value = page.has_more;
    libraryPageSize.value = limit;
  } catch (e) {
    if (request === libraryPageRequest) console.error('Failed to load library:', e);
  } finally {
    if (request === libraryPageRequest) {
      libraryLoading.value = false;
      libraryLoadingMore.value = false;
    }
  }
}

async function loadLocalSearchPage(offset = 0) {
  const query = searchQuery.value.trim();
  if (!query) {
    localSearchTracks.value = [];
    localSearchTotal.value = 0;
    localSearchOffset.value = 0;
    localSearchHasMore.value = false;
    return;
  }

  const request = ++localSearchRequest;
  localSearchLoading.value = true;
  try {
    const page = await invoke<TrackPage>('get_tracks_page', {
      query,
      limit: LIBRARY_TRACK_PAGE_SIZE,
      offset,
      includeDuplicates: showDuplicateTracks.value,
    });
    // Ignore a response for a query the user has already replaced.
    if (request !== localSearchRequest || query !== searchQuery.value.trim()) return;
    localSearchTracks.value = page.tracks;
    localSearchTotal.value = page.total;
    localSearchOffset.value = page.offset;
    localSearchHasMore.value = page.has_more;
  } catch (error) {
    console.error('Failed to search local library:', error);
  } finally {
    if (request === localSearchRequest && query === searchQuery.value.trim()) localSearchLoading.value = false;
  }
}

function loadMoreLibraryTracks() {
  if (!libraryHasMore.value || libraryLoading.value || libraryLoadingMore.value) return;
  void loadLibraryPage({
    offset: libraryOffset.value + libraryTracks.value.length,
    limit: libraryPageSize.value,
    append: true,
  });
}

function previousLocalSearchPage() {
  void loadLocalSearchPage(Math.max(0, localSearchOffset.value - LIBRARY_TRACK_PAGE_SIZE));
}

function nextLocalSearchPage() {
  if (localSearchHasMore.value) void loadLocalSearchPage(localSearchOffset.value + localSearchTracks.value.length);
}

function scheduleInitialAppDataLoad() {
  void loadAppData('mount');
  // Update checks stay off the initial data-loading path.
  setTimeout(async () => {
    if (!autoUpdateChecks.value) return;
    await checkAboutUpdates();
    if (hasAvailableUpdate.value) updatePromptOpen.value = true;
  }, 3000);
}

function onWindowFocus() {
  void loadAppData('resume');
}

function onDocumentVisibilityChange() {
  spectrumDocumentVisible.value = document.visibilityState === 'visible';
  if (document.visibilityState === 'visible') {
    if (nowPlaying.value) void reconcileMediaControl().catch(console.warn);
    void loadAppData('resume');
  }
}

async function loadAppData(reason: 'mount' | 'resume' | 'sync' = 'mount') {
  const shouldLoadLibrary = reason !== 'resume' || libraryTracks.value.length === 0;
  await Promise.allSettled([
    shouldLoadLibrary ? loadLibrary() : Promise.resolve(),
    loadRecent(),
    reason === 'mount' && isTauri() ? loadStartupPlaylists() : Promise.all([loadPlaylists(), loadSmartPlaylists()]),
  ]);
}

async function loadStartupPlaylists() {
  playlistStartup.value = 'loading';
  const results = await Promise.allSettled([
    loadPlaylists().finally(() => { pendingPlaylistLists.value = false; }),
    loadSmartPlaylists().finally(() => { pendingFlexiblePlaylists.value = false; }),
  ]);
  playlistStartup.value = results.every(result => result.status === 'fulfilled' && result.value) ? 'done' : 'failed';
}

async function loadRecent() {
  try {
    recentTracks.value = await invoke<Track[]>('get_recent_tracks', { limit: 12 });
  } catch (_) {}
}

async function loadHistory() {
  historyLoading.value = true;
  try {
    historyEntries.value = await invoke<PlayHistoryEntry[]>('get_play_history');
  } catch (_) {} finally {
    historyLoading.value = false;
  }
}

async function loadAbout(force = false) {
  if (aboutLoading.value || (aboutInfo.value && !force)) return;

  aboutLoading.value = true;
  aboutError.value = '';
  try {
    aboutInfo.value = await invoke<AboutInfo>('about_info');
    if (aboutInfo.value.platform === 'android') await refreshAndroidUpdateStatus();
  } catch (error) {
    aboutError.value = String(error ?? 'Failed to load About data');
  } finally {
    aboutLoading.value = false;
  }
}

async function checkAboutUpdates() {
  await loadAbout();
  aboutCheckingUpdates.value = true;
  aboutUpdateError.value = '';
  aboutUpdateDone.value = '';
  aboutDesktopUpdateReady.value = false;
  aboutDesktopUpdateDownloaded.value = false;
  lastUpdateCheckAt = Date.now();

  try {
    if (supportsTauriUpdater.value) {
      if (pendingDesktopUpdate) {
        await pendingDesktopUpdate.close();
        pendingDesktopUpdate = null;
      }

      const update = await check({ timeout: 10_000 });
      pendingDesktopUpdate = update;
      aboutDesktopUpdateReady.value = update !== null;

      const currentVersion = aboutInfo.value?.current_version ?? update?.currentVersion ?? '';
      const repo = aboutInfo.value?.release_repo;
      aboutUpdateStatus.value = update
        ? {
            current_version: update.currentVersion,
            latest_version: update.version,
            has_update: true,
            release_url: repo
              ? `https://github.com/${repo}/releases/tag/v${update.version}`
              : null,
            release_notes: update.body ?? null,
            asset_url: null,
            checked_repo: repo ?? null,
            message: `Update available: ${update.version}`,
          }
        : {
            current_version: currentVersion,
            latest_version: currentVersion,
            has_update: false,
            release_url: null,
            release_notes: null,
            asset_url: null,
            checked_repo: repo ?? null,
            message: 'You already have the latest release.',
          };
    } else {
      aboutUpdateStatus.value = await invoke<AboutUpdateStatus>('about_check_updates');
    }
  } catch (error) {
    if (pendingDesktopUpdate) {
      await pendingDesktopUpdate.close().catch(() => {});
      pendingDesktopUpdate = null;
    }
    aboutUpdateStatus.value = null;
    aboutUpdateError.value = String(error ?? 'Failed to check updates');
  } finally {
    aboutCheckingUpdates.value = false;
  }
}

function markActivity() {
  lastActivityAt = Date.now();
}

async function autoDownloadUpdate() {
  const update = pendingDesktopUpdate;
  if (!update || aboutDesktopUpdateDownloaded.value || autoDownloading || aboutUpdating.value) return;
  if (isPlaying.value || Date.now() - lastActivityAt < UPDATE_IDLE_MS) return;
  autoDownloading = true;
  try {
    await update.download(undefined, { timeout: 5 * 60_000 });
    if (pendingDesktopUpdate === update) {
      aboutDesktopUpdateDownloaded.value = true;
      aboutUpdateDone.value = `Version ${update.version} is downloaded. Press Update now to restart and install it.`;
    }
  } catch (error) {
    console.error('Background update download failed:', error);
  } finally {
    autoDownloading = false;
  }
}

function backgroundUpdateTick() {
  if (!autoUpdateChecks.value || !supportsTauriUpdater.value) return;
  if (!pendingDesktopUpdate && !aboutCheckingUpdates.value && Date.now() - lastUpdateCheckAt >= UPDATE_RECHECK_MS) {
    void checkAboutUpdates();
  }
  void autoDownloadUpdate();
}

async function updateFromPrompt() {
  await doAboutUpdate();
  if (!aboutUpdateError.value) updatePromptOpen.value = false;
}

async function openAboutDownloadLink() {
  const url = aboutUpdateStatus.value?.release_url;
  if (!url) return;

  try {
    await openUrl(url);
  } catch (error) {
    console.error('Failed to open update link:', error);
  }
}

async function doAboutUpdate() {
  if (aboutUpdating.value || aboutUpdateStarting) return;
  if (supportsTauriUpdater.value) {
    const update = pendingDesktopUpdate;
    if (!update) {
      aboutUpdateError.value = 'Update metadata expired. Check for updates again.';
      return;
    }

    if (autoDownloading) {
      aboutUpdateError.value = 'The update is downloading in the background. Try again in a moment.';
      return;
    }

    aboutUpdating.value = true;
    aboutUpdateDone.value = '';
    aboutUpdateError.value = '';
    aboutUpdateProgress.value = 0;
    let downloaded = 0;
    let total: number | undefined;

    try {
      if (aboutDesktopUpdateDownloaded.value) {
        await update.install();
      } else await update.downloadAndInstall((event) => {
        if (event.event === 'Started') {
          total = event.data.contentLength;
          aboutUpdateProgress.value = 0;
        } else if (event.event === 'Progress') {
          downloaded += event.data.chunkLength;
          aboutUpdateProgress.value = total
            ? Math.min(100, Math.round((downloaded / total) * 100))
            : null;
        } else {
          aboutUpdateProgress.value = 100;
        }
      }, { timeout: 5 * 60_000 });

      pendingDesktopUpdate = null;
      aboutDesktopUpdateReady.value = false;
      aboutDesktopUpdateDownloaded.value = false;
      aboutUpdateDone.value = 'Update installed. Restarting…';
      await relaunch();
    } catch (error) {
      aboutUpdateError.value = String(error ?? 'Update failed');
    } finally {
      aboutUpdating.value = false;
      aboutUpdateProgress.value = null;
    }
    return;
  }

  const assetUrl = aboutUpdateStatus.value?.asset_url;
  if (!assetUrl) {
    await openAboutDownloadLink();
    return;
  }
  if (aboutInfo.value?.platform === 'android') {
    aboutUpdateStarting = true;
    try {
      await refreshAndroidUpdateStatus();
      if (aboutUpdating.value) return;
      aboutUpdating.value = true;
      aboutUpdateError.value = '';
      aboutUpdateDone.value = '';
      await invoke<string>('about_do_update', { assetUrl });
    } catch (error) {
      aboutUpdateError.value = String(error ?? 'Update failed');
      aboutUpdating.value = false;
    } finally {
      aboutUpdateStarting = false;
      await refreshAndroidUpdateStatus();
    }
    return;
  }
  aboutUpdating.value = true;
  aboutUpdateDone.value = '';
  aboutUpdateError.value = '';
  aboutUpdateProgress.value = null;
  const unlisten = await listen<{ downloaded: number; total: number | null; percent: number | null }>(
    'about-update-progress',
    (event) => { aboutUpdateProgress.value = event.payload.percent ?? null; }
  );
  try {
    const path = await invoke<string>('about_do_update', { assetUrl });
    aboutUpdateDone.value = path;
  } catch (error) {
    aboutUpdateError.value = String(error ?? 'Update failed');
  } finally {
    unlisten();
    aboutUpdating.value = false;
    aboutUpdateProgress.value = null;
  }
}

function formatHistoryDate(ts: number): string {
  const d = new Date(ts * 1000);
  const now = new Date();
  const isToday = d.toDateString() === now.toDateString();
  const yesterday = new Date(now); yesterday.setDate(now.getDate() - 1);
  const isYesterday = d.toDateString() === yesterday.toDateString();
  const time = d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
  if (isToday) return `Today, ${time}`;
  if (isYesterday) return `Yesterday, ${time}`;
  return d.toLocaleDateString([], { day: 'numeric', month: 'short' }) + ', ' + time;
}

provideTrackActions({
  isCurrent: isCurrentTrack,
  isNext: isNextTrack,
  toggleLike: (track) => void toggleLike(track),
  identify: (track) => void identifySingle(track),
  edit: openEditor,
  openAddToPlaylist: openAddToPlaylistMenuAt,
  openMenu: openTrackContextMenuAt,
  openArtist,
  openAlbum,
});


function openEditor(track: Track) {
  editForm.value = {
    title: track.title || '',
    artist: track.artist || '',
    album: track.album || '',
    album_artist: track.album_artist || '',
    track_number: track.track_number,
    disc_number: track.disc_number,
    year: track.year,
    genre: track.genre || '',
    tags: track.tags || '',
    play_count: track.play_count,
    is_liked: track.is_liked,
    date_added: trackDateInputValue(track.date_added),
    rarity: track.rarity || '',
  };
  editingTrack.value = track;
}

async function saveTrack() {
  const activeTrack = editingTrack.value;
  if (!activeTrack) return;
  const activePlaylistId = playlistView.value?.id ?? null;
  const savedTrack = await invoke<Track>('update_track', {
    id: activeTrack.id,
    title: editForm.value.title || null,
    artist: editForm.value.artist || null,
    album: editForm.value.album || null,
    albumArtist: editForm.value.album_artist.trim(),
    trackNumber: normalizeOptionalInteger(editForm.value.track_number),
    discNumber: normalizeOptionalInteger(editForm.value.disc_number),
    year: normalizeOptionalInteger(editForm.value.year),
    genre: editForm.value.genre.trim() || null,
    tags: normalizeTrackTagsInput(editForm.value.tags),
    playCount: normalizeNonNegativeInteger(editForm.value.play_count),
    isLiked: editForm.value.is_liked,
    dateAdded: parseTrackDateInput(editForm.value.date_added),
    rarity: editForm.value.rarity.trim() || null,
  });
  editingTrack.value = null;
  await followEditedTrackFromAlbumPage(activeTrack, savedTrack);
  libraryVersion.value++; // so an open artist/album page reloads too
  await loadLibrary();
  await loadRecent();
  if (activePlaylistId !== null && playlistView.value?.id === activePlaylistId) {
    await loadPlaylistPage(activePlaylistId, playlistView.value.name);
  }
  if (nowPlaying.value?.id === activeTrack.id) {
    nowPlaying.value = savedTrack;

  }
}

async function openSettingsFolder() {
  settingsActionError.value = '';
  try {
    await ensureLibraryDataDir();
    await openDataDir();
  } catch { settingsActionError.value = 'Could not open the music folder. Please try again.'; }
}
// Editing a track on an album page can move it to another album (a new album
// name or album artist).
// The page stays while its album still has tracks; once it's empty, it
// follows the edited track instead of showing nothing.
async function followEditedTrackFromAlbumPage(before: Track, after: Track) {
  if (activeNav.value !== 'album') return;
  const oldAlbum = before.album ?? '';
  const oldArtist = before.album_artist_or_artist ?? '';
  const newAlbum = after.album ?? '';
  const newArtist = after.album_artist_or_artist ?? '';
  if (oldAlbum !== navTarget.value || oldArtist !== navTargetArtist.value) return;
  if ((oldAlbum === newAlbum && oldArtist === newArtist) || !newAlbum) return;
  if (await countAlbumTracks(oldAlbum, oldArtist, showDuplicateTracks.value) > 0) return;
  replaceAlbumNavEntry(newAlbum, newArtist);
}

// Leaving the album artist field empty means the track artist.
const albumArtistPlaceholder = computed(() => editForm.value.artist || 'Same as artist');

let pendingImportPlaylistId: number | null = null;
const addSongsOpen = ref(false);
const addSongsQuery = ref('');
const addSongsResults = ref<Track[]>([]);
const addSongsSelected = ref<number[]>([]);
const addSongsBusy = ref(false);

async function loadAddSongs() {
  const page = await invoke<TrackPage>('get_tracks_page', {
    query: addSongsQuery.value.trim() || null,
    limit: 100,
    offset: 0,
    includeDuplicates: showDuplicateTracks.value,
  });
  addSongsResults.value = page.tracks;
}

function openAddSongs() {
  addSongsQuery.value = '';
  addSongsSelected.value = [];
  addSongsOpen.value = true;
  void loadAddSongs();
}

watch(addSongsQuery, () => { if (addSongsOpen.value) void loadAddSongs(); });

async function saveAddSongs() {
  const view = playlistView.value;
  if (!view) return;
  addSongsBusy.value = true;
  try {
    const existing = new Set(view.tracks.map(t => t.id));
    for (const trackId of addSongsSelected.value) {
      if (!existing.has(trackId)) await invoke('add_track_to_playlist', { playlistId: view.id, trackId });
    }
    await loadPlaylists();
    await loadPlaylistPage(view.id, view.name);
    addSongsOpen.value = false;
  } catch (error) {
    console.error('Failed to add songs to playlist:', error);
  } finally {
    addSongsBusy.value = false;
  }
}

function uploadFilesToPlaylist(playlistId: number) {
  uploadFiles();
  pendingImportPlaylistId = playlistId;
}

async function uploadFiles() {
  pendingImportPlaylistId = null;
  const bridge = (window as any).AndroidBridge;
  if (bridge?.pickAudioFiles) {
    bridge.pickAudioFiles();
    return;
  }
  const picked = await openFileDialog({
    multiple: true,
    filters: [{ name: 'Music', extensions: ['mp3', 'flac', 'ogg', 'opus', 'aac', 'm4a', 'wav', 'wv', 'ape', 'cue'] }],
  });
  if (picked?.length) await importPickedPaths(picked);
}

async function importPickedPaths(paths: string[]) {
  const playlistId = pendingImportPlaylistId;
  pendingImportPlaylistId = null;
  try {
    const result = await invoke<{ imported: number; skipped: number; importedTrackIds: number[] }>('import_dropped_files', { paths });
    if (playlistId !== null) {
      for (const trackId of result.importedTrackIds) {
        await invoke('add_track_to_playlist', { playlistId, trackId });
      }
      await loadPlaylists();
      if (playlistView.value?.id === playlistId) await loadPlaylistPage(playlistId, playlistView.value.name);
    }
  } catch (error) {
    console.error('Failed to import picked files:', error);
  } finally {
    (window as any).AndroidBridge?.clearPickedFiles?.();
  }
}

async function openDataDir() {
  const path = await invoke<string>('get_data_dir');
  // On Android, use the native JavascriptInterface bridge that calls
  // Intent(ACTION_VIEW).setDataAndType(safUri, "vnd.android.document/directory")
  const sdcardPrefixes = ['/sdcard/', '/storage/emulated/0/'];
  const matched = sdcardPrefixes.find(p => path.startsWith(p));
  if (matched && (window as any).AndroidBridge) {
    const relative = path.slice(matched.length);
    (window as any).AndroidBridge.openFolder(relative);
    return;
  }
  // Desktop fallback
  try {
    await invoke('reveal_track_in_folder', {
      path,
      absolute: true,
    });
  } catch (_) {
    try { await navigator.clipboard.writeText(path); } catch (_2) {}
    alert(`Data folder:\n${path}`);
  }
}

async function doReindex() {
  if (libraryScanBusy.value) return;
  libraryScanBusy.value = true;
  settingsActionError.value = '';
  indexRunning.value = true;
  indexDone.value = false;
  indexCurrent.value = 0;
  indexTotal.value = 0;
  try { await invoke('reindex'); }
  catch {
    indexRunning.value = false;
    libraryScanBusy.value = false;
    settingsActionError.value = 'Could not start the library scan. Please try again.';
  }
}
async function identifyFromSettings() {
  settingsActionError.value = '';
  settingsActionMessage.value = '';
  try { await startIdentify(); }
  catch { settingsActionError.value = 'Could not load library tracks for identification.'; }
}

async function startIdentify() {
  if (identifyPreparing.value || (identifyRunning.value && !identifyDone.value)) return;
  identifyPreparing.value = true;
  let tracks: Track[];
  try { tracks = await invoke<Track[]>('get_all_tracks'); }
  finally { identifyPreparing.value = false; }
  const ids = tracks.filter(t => !t.manually_edited).map(t => t.id);
  if (!ids.length) {
    settingsActionMessage.value = 'There are no tracks to identify. Manually edited tracks are kept as they are.';
    return;
  }
  identifyResults.value = [];
  identifyCurrent.value = 0;
  identifyTotal.value = ids.length;
  identifyRunning.value = true;
  identifyMinimized.value = false;
  identifyDone.value = false;
  identifyPhase.value = 'Preparing…';
  identifyStage.value = 'preparing';
  try {
    await invoke('identify_tracks', { ids });
  } catch (e: any) {
    identifyDone.value = true;
    identifyPhase.value = 'Could not start';
    identifyStage.value = 'error';
    identifyResults.value.push({
      track_id: 0,
      track_name: null,
      status: 'error',
      message: String(e ?? 'Failed to start identify'),
    });
  }
}

async function identifySingle(track: Track) {
  if (identifyPreparing.value || (identifyRunning.value && !identifyDone.value)) return;
  identifyResults.value = [];
  identifyCurrent.value = 0;
  identifyTotal.value = 1;
  identifyRunning.value = true;
  identifyMinimized.value = false;
  identifyDone.value = false;
  identifyPhase.value = 'Preparing…';
  identifyStage.value = 'preparing';
  try {
    await invoke('identify_tracks', { ids: [track.id] });
  } catch (e: any) {
    identifyDone.value = true;
    identifyPhase.value = 'Could not start';
    identifyStage.value = 'error';
    identifyResults.value.push({
      track_id: track.id,
      track_name: track.title || track.path,
      status: 'error',
      message: String(e ?? 'Failed to start identify'),
    });
  }
}

function applyIdentifiedTrack(track: Track) {
  const patch = (item: Track): Track => item.id === track.id ? { ...item, ...track } : item;
  for (const list of [libraryTracks, recentTracks, localSearchTracks, queue, queueLibraryTracks, queuePlaylistTracks, queuePluginTracks, smartViewTracks]) {
    list.value = list.value.map(patch);
  }
  if (playlistView.value) playlistView.value = { ...playlistView.value, tracks: playlistView.value.tracks.map(patch) };
  homePinnedRegularTracks.value = Object.fromEntries(Object.entries(homePinnedRegularTracks.value).map(([id, tracks]) => [id, tracks.map(patch)]));
  historyEntries.value = historyEntries.value.map(entry => ({ ...entry, track: patch(entry.track) }));
  if (trackContextMenu.value) trackContextMenu.value = { ...trackContextMenu.value, track: patch(trackContextMenu.value.track) };
  if (editingTrack.value?.id === track.id) {
    for (const field of ['title', 'artist', 'album'] as const) {
      if (editForm.value[field] === (editingTrack.value[field] || '')) editForm.value[field] = track[field] || '';
    }
    editingTrack.value = patch(editingTrack.value);
  }
  if (nowPlaying.value?.id === track.id) {
    nowPlaying.value = patch(nowPlaying.value);
    syncAndroid();
  }
}

function handleIdentifyProgress(progress: IdentifyProgress) {
  identifyCurrent.value = progress.current;
  identifyTotal.value = progress.total;
  identifyStage.value = progress.status;
  const phases: Record<string, string> = {
    fingerprinting: 'Analyzing audio…', looking_up: 'Searching AcoustID…', fetching_cover: 'Fetching artwork…', saving: 'Applying metadata…',
    found: 'Metadata applied', not_found: 'No match', error: 'Failed', done: 'Completed',
  };
  identifyPhase.value = phases[progress.status] || 'Processing…';
  if (progress.status === 'done') { identifyDone.value = true; return; }
  if (!['found', 'not_found', 'error'].includes(progress.status)) return;
  if (progress.status === 'found' && progress.track) applyIdentifiedTrack(progress.track);
  const result: IdentifyItem = { track_id: progress.track_id, track_name: progress.track_name, status: progress.status, message: progress.message, segmentIndex: progress.current > 0 ? progress.current - 1 : undefined };
  const index = identifyResults.value.findIndex(item => item.track_id === result.track_id);
  if (index < 0) identifyResults.value.push(result);
  else identifyResults.value[index] = result;
  void nextTick(() => { if (identifyLogRef.value) identifyLogRef.value.scrollTop = identifyLogRef.value.scrollHeight; });
}

function identifyStatusIcon(status: string): AppIconName {
  if (status === 'found') return 'success';
  if (status === 'not_found') return 'identify-not-found';
  if (status === 'error') return 'error';
  if (status === 'fingerprinting') return 'audio-fingerprint';
  if (status === 'looking_up') return 'search';
  if (status === 'done') return 'done';
  return 'info';
}

watch(activeNav, (nav) => {
  if (nav === 'settings/playback') void refreshOutputDevices();
  if (isSettingsNav.value) {
    settingsActionError.value = '';
    settingsActionMessage.value = '';
    void ensureLibraryDataDir().catch(() => { settingsActionError.value = 'Could not load the music folder. Open it to try again.'; });
    nextTick(() => { if (contentRef.value) contentRef.value.scrollTop = 0; });
  }
  if (nav === 'about' || nav === 'settings/about') {
    void loadAbout();
  }
  if (nav === 'library' && libraryPageSize.value !== LIBRARY_TRACK_PAGE_SIZE) {
    void loadLibraryPage({ offset: 0, limit: LIBRARY_TRACK_PAGE_SIZE });
  }
});

const pluginHost = createPluginHost({
  snapshot: () => ({ title: nowPlaying.value?.title || 'Unknown track', artist: nowPlaying.value?.artist || '', album: nowPlaying.value?.album || '', position: currentTime.value, duration: duration.value, playing: isPlaying.value, resource: nowPlaying.value?.plugin_source?.resource || null }),
  async transport(action, position) {
    if (action === 'pause') { await pauseCurrentOutput(); isPlaying.value = false; stopTicker(); }
    else if (action === 'resume') { await resumeCurrentOutput(); await refreshPlaybackState(); if (isPlaying.value) startTicker(); }
    else if (action === 'stop') { bumpPlaybackTransitionSequence(); await stopCurrentOutput(); isPlaying.value = false; stopTicker(); }
    else { await seekCurrentOutput(position!); await refreshPlaybackState(); }
    syncAndroid();
  },
  async playSource(plugin, source) {
    if (!source?.resource || source.resource.pluginId !== plugin.manifest.id || typeof source.sourceToken !== 'string') throw new Error('Invalid plugin source');
    if (remoteOutputPeer.value) { await invoke('remote_playback_pause', remotePeerArgs(remoteOutputPeer.value)).catch(() => {}); remoteOutputPeer.value = null; }
    bumpPlaybackTransitionSequence();
    const track = pluginTrack(source.resource, source.sourceToken, plugin.generation);
    await playTrackLocally(track, true); nowPlaying.value = track; duration.value = track.duration_secs || 0; currentTime.value = 0;
    nativeQueue.value = null;
    queueSource.value = 'plugin'; queuePluginTracks.value = [track]; queueSourceIndex.value = 0; queue.value = []; queuedPagedSource.value = null;
    resetUpcomingQueue();
    isPlaying.value = true; await refreshPlaybackState(); startTicker(); syncAndroid();
  },
  async adopt(pluginId, resourceId, track) {
    if (!track || !Number.isSafeInteger(track.id) || track.id <= 0) throw new Error('Invalid imported track');
    adoptPluginTrack(pluginId, resourceId, track);
    await loadLibrary(); await loadRecent(); syncAndroid();
  },
  navigate(route, context = {}) { pluginPageContext.value = context; activeNav.value = route; pushNavHistory({ nav: route, target: '', targetArtist: '', pluginContext: context }); showMobileNav.value = false; },
  openSharedSearch(pluginId, providerId, query) {
    const provider = pluginSearchProviders.value.find(p => p.pluginId === pluginId && p.id === providerId);
    if (!provider) return;
    searchQuery.value = query;
    selectedSearchSource.value = provider.key;
    if (activeNav.value !== 'search') pushNavHistory({ nav: 'search', target: '', targetArtist: '' });
    activeNav.value = 'search';
    showMobileNav.value = false;
    sharedSearchRequest.value = { key: provider.key };
  },
});
function adoptPluginTrack(pluginId: string, resourceId: string, track: Track) {
  const replace = (item: Track) => item.plugin_source?.resource.pluginId === pluginId && item.plugin_source.resource.resourceId === resourceId ? track : item;
  for (const item of queuePluginTracks.value) {
    if (item !== track && replace(item) === track && shuffleSeen.delete(item.id)) shuffleSeen.add(track.id);
  }
  if (nowPlaying.value) nowPlaying.value = replace(nowPlaying.value);
  queuePluginTracks.value = queuePluginTracks.value.map(replace);
  queue.value = queue.value.map(replace);
  syncAndroid();
}
providePluginHost(pluginHost);
const pluginPages = pluginHost.contributions('page');
const pluginMenuPages = computed(() => pluginPages.value.filter(page => page.showInMenu !== false));
const pluginSearchProviders = pluginHost.contributions('search');
const selectedSearchSource = ref<string | null>(null);
const sharedSearchRequest = ref<{ key: string }>();
const activeSearchSource = computed(() => pluginSearchProviders.value.find(provider => provider.key === selectedSearchSource.value)?.key ?? null);
watch(activeSearchSource, (key) => { if (key === null) selectedSearchSource.value = null; });

function navigateSearchTabs(event: KeyboardEvent) {
  const tabs = Array.from((event.currentTarget as HTMLElement).querySelectorAll<HTMLButtonElement>('[role="tab"]'));
  const index = tabs.indexOf(event.target as HTMLButtonElement);
  if (index < 0) return;
  const next = event.key === 'Home' ? 0 : event.key === 'End' ? tabs.length - 1
    : event.key === 'ArrowRight' ? (index + 1) % tabs.length
    : event.key === 'ArrowLeft' ? (index + tabs.length - 1) % tabs.length : -1;
  if (next < 0) return;
  event.preventDefault();
  tabs[next]?.click();
  tabs[next]?.focus();
}
const pluginTrackActions = pluginHost.contributions('track-action');
const pluginWidgets = pluginHost.contributions('player-widget');
const pluginPreviewLikes = pluginHost.contributions('preview-like');
const pluginDownloads = computed(() => pluginHost.plugins.value.flatMap(plugin => {
  const progress = pluginHost.downloadProgress.value[plugin.manifest.id];
  return plugin.enabled && progress?.generation === plugin.generation ? [{ manifest: plugin.manifest, progress }] : [];
}));
const activePluginPage = computed(() => pluginPages.value.find(page => activeNav.value === `plugins/${page.pluginId}/${page.id}`));
const activeNativePage = computed(() => {
  const page = activePluginPage.value;
  return page?.nativePage ? { key: page.key, pluginId: page.pluginId, ...page.nativePage } : undefined;
});
const nativePageSlot = ref<HTMLElement>();
const nativePageError = ref('');
const nativePageSubmitting = ref(false);
watch([activeNativePage, nativePageSlot], ([page, slot], _, onCleanup) => {
  nativePageError.value = '';
  nativePageSubmitting.value = false;
  if (!page || !slot) return;
  let frame = 0;
  let previous = '';
  let stopped = false;
  const call = (action: string, payload?: Record<string, number>) => pluginHost.call(page.pluginId, 'action', { action, payload });
  const sync = async () => {
    const rect = slot.getBoundingClientRect();
    const scale = devicePixelRatio;
    const payload = { x: Math.round(rect.left * scale), y: Math.round(rect.top * scale), width: Math.round(rect.width * scale), height: Math.round(rect.height * scale) };
    const visible = !showMobileNav.value && payload.width > 0 && payload.height > 0;
    const key = visible ? JSON.stringify(payload) : 'hidden';
    try {
      if (previous !== key) {
        previous = key;
        await call(visible ? page.positionAction : page.hideAction, visible ? payload : undefined);
      }
    } catch (error) { if (!stopped) nativePageError.value = String(error); }
    if (!stopped) frame = requestAnimationFrame(sync);
  };
  frame = requestAnimationFrame(sync);
  onCleanup(() => {
    stopped = true;
    cancelAnimationFrame(frame);
    void call(page.closeAction).catch(() => {});
  });
}, { flush: 'post' });
async function submitNativePage() {
  const page = activeNativePage.value;
  const slot = nativePageSlot.value;
  if (!page || !slot || nativePageSubmitting.value) return;
  const stillActive = () => activeNativePage.value === page && nativePageSlot.value === slot;
  nativePageSubmitting.value = true;
  nativePageError.value = '';
  try {
    const result = await pluginHost.call(page.pluginId, 'action', { action: page.submitAction });
    if (!stillActive()) return;
    const settingsId = (result as { settingsId?: unknown } | null)?.settingsId;
    if (settingsId === undefined) return;
    const destination = pluginHost.contributions('settings').value.find(c => c.pluginId === page.pluginId && c.id === settingsId);
    if (!destination) throw new Error('Plugin returned an unregistered settings page');
    openSettings(`plugin:${destination.key}`);
  } catch (error) {
    if (stillActive()) nativePageError.value = String(error);
  } finally {
    if (stillActive()) nativePageSubmitting.value = false;
  }
}
async function runPluginTrackAction(action: UiContribution) {
  const track = trackContextMenu.value?.track; trackContextMenu.value = null;
  if (!track) return;
  try { await pluginHost.call(action.pluginId, 'action', { action: action.id, payload: { track } }); }
  catch (e) { pluginHost.errors.value = { ...pluginHost.errors.value, [action.pluginId]: String(e) }; }
}
watch([pluginHost.running, activeNav], () => { if (activeNav.value.startsWith('plugins/') && !activePluginPage.value) activeNav.value = 'home'; if (activeNav.value.startsWith('settings/plugin:') && !pluginHost.contributions('settings').value.some(c => activeNav.value === `settings/plugin:${c.key}`)) openSettings('plugins'); });

const pageTitle = computed(() => {
  if (isSettingsNav.value || activeNav.value === 'about') return 'Settings';
  switch (activeNav.value) {
    case 'home': return 'Home';
    case 'library': return 'Your Library';
    case 'search': return 'Search';
    case 'history': return 'Play History';
    case 'playlists':
      return playlistTab.value === 'regular'
        ? playlistView.value?.name || 'Playlists'
        : editingSP.value?.name || smartView.value?.name || 'Flexible Playlists';
    case 'dedup': return 'Duplicates';
    case 'discovery': return 'Devices on Network';
    default: return activePluginPage.value?.label;
  }
});
const pageSubtitle = computed(() => undefined);

const pluginStartup = ref<'loading' | 'done' | 'failed' | null>(isTauri() ? 'loading' : null);
const startupPlugin = ref<string | null>(null);
const playlistStartup = ref<'loading' | 'done' | 'failed' | null>(null);
const pendingPlaylistLists = ref(true);
const pendingFlexiblePlaylists = ref(true);
const playlistLoadingLabel = computed(() => pendingPlaylistLists.value && pendingFlexiblePlaylists.value
  ? 'Loading playlists'
  : pendingFlexiblePlaylists.value ? 'Loading flexible playlists' : 'Loading regular playlists');

onMounted(() => {
  if (pluginStartup.value === 'loading') {
    const updates = new Channel<{ status: 'loading'; plugin: string | null } | { status: 'done' | 'failed' }>();
    updates.onmessage = update => {
      startupPlugin.value = update.status === 'loading' ? update.plugin : null;
      pluginStartup.value = update.status;
    };
    void invoke('watch_plugin_startup', { updates }).catch(() => {
      pluginStartup.value = 'failed';
    });
  }
  void loadAbout();
  document.addEventListener('click', onDocClick);
  document.addEventListener('keydown', onKeyDown);
  for (const name of ['pointerdown', 'pointermove', 'keydown', 'wheel']) window.addEventListener(name, markActivity, { passive: true });
  updateTimer = setInterval(backgroundUpdateTick, 60_000);
  window.addEventListener('focus', onWindowFocus);
  window.addEventListener('pagehide', savePlaybackContext);
  playbackRestorePromise = restorePlaybackSession();
  document.addEventListener('visibilitychange', onDocumentVisibilityChange);
  invoke<DeviceSettings>('get_device_settings')
    .then((cfg) => {
      if (cfg?.emoji) deviceEmoji.value = cfg.emoji;
      syncEnabled.value = !!cfg?.sync_enabled;
    })
    .catch(() => {});
  ensureLibraryDataDir().catch(() => {});
  void getCurrentWebviewWindow()
    .onDragDropEvent((event) => {
      const payload = event.payload;
      fileDragActive.value = payload.type === 'enter' || payload.type === 'over';
      if (payload.type !== 'drop' || payload.paths.length === 0) return;
      void invoke('import_dropped_files', { paths: payload.paths }).catch((error) => {
        console.error('Failed to import dropped files:', error);
      });
    })
    .then((unlisten) => {
      unlistenDragDrop = unlisten;
    })
    .catch((error) => {
      console.error('Failed to register drag-drop listener:', error);
    });
  // Listen for app coming back to foreground (Android)
  listen('tauri://resumed', async () => {
    void loadAppData('resume');
    if (nativeQueue.value && !remoteOutputPeer.value) await refreshNativeQueue();
    const transitionSequence = playbackTransitionSequence;
    const st = await refreshPlaybackState();
    if (st.finished) {
      await handleFinishedPlayback(transitionSequence);
      return;
    }
    if (st.playing && !ticker) {
      startTicker();
    }
  });

  listen('playback-queue-changed', () => void refreshNativeQueue().catch(console.error));

  // Rust emits this when decode thread reaches EOF — works even when JS timers are throttled (Android background)
  listen('playback-finished', async () => {
    await handleFinishedPlayback(playbackTransitionSequence);
  });

  // Another device took control of this one: mirror its playback state in the UI
  listen<PeerPlayback | null>('remote-playback', (e) => {
    const p = e.payload;
    if (!p || p.state === 'stopped') {
      remoteControlled.value = false;
      isPlaying.value = false;
      stopTicker();
      return;
    }
    remoteControlled.value = true;
    const track = trackForHash(p.hash);
    if (track && nowPlaying.value?.id !== track.id) {
      nowPlaying.value = track;
    }
    isPlaying.value = p.state === 'playing';
    currentTime.value = Math.floor(p.position ?? 0);
    if ((p.duration ?? 0) > 0) {
      duration.value = Math.floor(p.duration ?? 0);
    }
    if (p.volume != null) {
      volume.value = Math.round(p.volume * 100);
    }
    if (p.state === 'playing') {
      startTicker();
    } else {
      stopTicker();
    }
  });

  listen('waveform-ready', () => { void refreshTrackWaveform(); })
    .then(() => { void refreshTrackWaveform(); });
  listen('library-changed', () => {
    libraryVersion.value++;
    void refreshTrackWaveform();
    void loadAppData('sync');
  })
    // Do the first fetch only after this subscription is active. Otherwise a
    // short initial indexing run can finish between the fetch and subscription,
    // leaving Home with a stale empty snapshot until the user navigates.
    .then(() => scheduleInitialAppDataLoad())
    .catch(() => scheduleInitialAppDataLoad());
  listen<number>('beat', (e) => {
    const lag = Math.max(0, Date.now() - e.payload);
    startBeatAnimation(lag);
  });
  listen<Peer[]>('discovery-peers', (e) => {
    const prev = new Set(peers.value.map(p => p.host));
    peers.value = e.payload;
    if (syncEnabled.value) {
      for (const peer of e.payload) {
        if (!prev.has(peer.host)) {
          invoke('sync_with_peer', { peerHost: peer.host, peerName: peer.name, peerAddresses: peer.addresses, peerPort: peer.port }).catch(() => {});
        }
      }
    }
  });
  const syncSessions: Record<string, LogSession> = {};

  listen<SyncProgress>('sync-progress', (e) => {
    const p = e.payload;
    syncProgress.value = { ...syncProgress.value, [p.peer]: p };
    if (p.device_name) peerDeviceNames.value = { ...peerDeviceNames.value, [p.peer]: p.device_name! };

    // Create a session entry on first event for this peer
    if (!syncSessions[p.peer]) {
      const session: LogSession = {
        id: crypto.randomUUID(), kind: 'sync',
        device: p.device_name || p.peer, emoji: p.device_emoji || undefined,
        addedCount: 0, filesAdded: 0, files: [],
        startedAt: Date.now(), status: 'running',
      };
      syncSessions[p.peer] = session;
      indexLog.value.push(session);
    }
    const session = syncSessions[p.peer];

    // Update device label once we get it
    if (p.device_name) { session.device = p.device_name; session.emoji = p.device_emoji || undefined; }
    session.phase = p.phase;
    session.total = p.total;
    session.currentMessage = syncStatusText(p);
    if (p.phase === 'reindex') {
      suppressLocalIndexLogUntil = Date.now() + 30_000;
    }

    if (p.phase === 'download') {
      const previousDone = session.filesAdded;
      session.filesAdded = p.done;
      if (p.message && p.done > previousDone && session.files[session.files.length - 1] !== p.message) {
        addSessionFile(session, p.message);
      }
      indexLog.value = [...indexLog.value]; // trigger reactivity
    } else if (p.phase === 'done') {
      const addedCount = parseSyncAddedCount(p.message);
      session.filesAdded = addedCount ?? (p.message?.includes('Library metadata synced') ? 0 : session.files.length);
      session.addedCount = session.filesAdded;
      if (session.filesAdded === 0) session.files = [];
      session.currentMessage = p.message || 'Sync complete';
      session.status = 'done';
      session.finishedAt = Date.now();
      suppressLocalIndexLogUntil = 0;
      indexLog.value = [...indexLog.value];
      delete syncSessions[p.peer];
      void loadAppData('sync');
      loadHistory();
    } else if (p.phase === 'error') {
      session.status = 'error';
      session.errorMsg = p.message || 'Connection failed';
      session.currentMessage = session.errorMsg;
      session.finishedAt = Date.now();
      suppressLocalIndexLogUntil = 0;
      indexLog.value = [...indexLog.value];
      delete syncSessions[p.peer];
    } else {
      indexLog.value = [...indexLog.value];
    }
    nextTick(() => { if (indexLogRef.value) indexLogRef.value.scrollTop = indexLogRef.value.scrollHeight; });
  });

  (window as any)._onAndroidFilesPicked = importPickedPaths;
  // Android media controls: _mediaControl is called by the native notification buttons
  (window as any)._mediaControl = async (action: string) => {
    if (action === 'refresh') { await reconcileMediaControl(); }
    else if (action === 'toggle') { await setPlayingFromMediaControl(!(await refreshPlaybackState()).playing); }
    else if (action === 'play' || action === 'pause') { await setPlayingFromMediaControl(action === 'play'); }
    else if (action === 'next')  { await playNext(); }
    else if (action === 'prev')  { await playPrev(); }
    else if (action.startsWith('seek:')) {
      const pos = parseFloat(action.slice(5));
      if (!isNaN(pos)) {
        currentTime.value = Math.round(pos);
        await seekCurrentOutput(pos);
        syncAndroid();
      }
    }
  };
  let localSession: LogSession | null = null;

  listen<{current: number; total: number; status: string; added: number; track_name?: string | null}>('index-progress', (e) => {
    const p = e.payload;
    const suppressLocalLog = Date.now() < suppressLocalIndexLogUntil;
    const ensureLocalSession = () => {
      if (suppressLocalLog) return;
      if (!localSession) {
        localSession = { id: crypto.randomUUID(), kind: 'local', addedCount: 0, filesAdded: 0, files: [], startedAt: Date.now(), status: 'running' };
        indexLog.value.push(localSession);
      }
    };
    if (p.status === 'indexing' || p.status === 'scanning') {
      libraryScanBusy.value = true;
      ensureLocalSession();
      indexCurrent.value = p.current;
      indexTotal.value = p.total;
      indexRunning.value = true;
      indexDone.value = false;
      if (indexDismissTimer) { clearTimeout(indexDismissTimer); indexDismissTimer = null; }
    } else if (p.status === 'analyzing') {
      analysisCurrent.value = p.current;
      analysisTotal.value = p.total;
      analysisRunning.value = true;
    } else if (p.status === 'analyzed') {
      analysisRunning.value = false;
    } else if (p.status === 'added') {
      ensureLocalSession();
      if (localSession) {
        localSession.addedCount++;
        localSession.filesAdded++;
        addSessionFile(localSession, p.track_name);
        indexLog.value = [...indexLog.value];
      }
    } else if (p.status === 'done') {
      libraryScanBusy.value = false;
      indexAdded.value = p.added;
      indexDone.value = true;
      indexRunning.value = true;
      ensureLocalSession();
      if (localSession) {
        localSession.addedCount = p.added;
        localSession.filesAdded = p.added;
        localSession.status = 'done';
        localSession.finishedAt = Date.now();
        indexLog.value = [...indexLog.value];
        localSession = null;
      }
      // Keep Home current even if a platform delivers progress but misses the
      // separate library-changed event during app startup.
      void loadAppData('sync');
    }
    nextTick(() => { if (indexLogRef.value) indexLogRef.value.scrollTop = indexLogRef.value.scrollHeight; });
  });
  listen<IdentifyProgress>('identify-progress', event => handleIdentifyProgress(event.payload));
});
onUnmounted(() => {
  aboutUpdateDisposed = true;
  if (aboutUpdatePollTimer) clearTimeout(aboutUpdatePollTimer);
  playbackRestoreDisposed = true;
  cancelSeekGesture();
  document.documentElement.classList.remove('player-reduced-motion', 'player-no-rarity-motion');
  document.removeEventListener('click', onDocClick);
  document.removeEventListener('keydown', onKeyDown);
  for (const name of ['pointerdown', 'pointermove', 'keydown', 'wheel']) window.removeEventListener(name, markActivity);
  if (updateTimer) clearInterval(updateTimer);
  savePlaybackContext();
  clearTimeout(playbackContextSaveTimer);
  window.removeEventListener('pagehide', savePlaybackContext);
  window.removeEventListener('focus', onWindowFocus);
  document.removeEventListener('visibilitychange', onDocumentVisibilityChange);
  delete (window as any)._playbackFinished;
  delete (window as any)._onAndroidFilesPicked;
  clearTrackLongPress();
  clearHomePinnedLongPress();
  if (libraryFilterTimer) clearTimeout(libraryFilterTimer);
  if (localSearchTimer) clearTimeout(localSearchTimer);
  if (unlistenDragDrop) unlistenDragDrop();
  if (beatRafId !== null) cancelAnimationFrame(beatRafId);
  for (const timeoutId of scheduledBeatTimeoutIds) {
    clearTimeout(timeoutId);
  }
  scheduledBeatTimeoutIds.clear();
  if (_mouseRafId) cancelAnimationFrame(_mouseRafId);
  cancelAnimationFrame(cardSpringRaf);
  stopAmbient();
  stopSpectrumPolling();
  stopTicker();
  if (pendingDesktopUpdate) {
    void pendingDesktopUpdate.close();
    pendingDesktopUpdate = null;
  }
});
</script>

<template>
  <div class="app">
    <div v-if="fileDragActive" class="file-drop-overlay" role="status" aria-live="polite">
      <div class="file-drop-message"><AppIcon name="folder" :size="40" /><strong>Drop music files or folders</strong><span>Copy to your library · Originals stay in place</span></div>
    </div>
    <Transition name="nav-overlay">
      <div v-if="showMobileNav" class="mobile-nav-overlay" @click="showMobileNav = false" />
    </Transition>
    <AppSidebar
      :plugin-pages="pluginMenuPages" @navigate-plugin="activeNav = $event"
      :active-nav="activeNav"
      :playlist-tab="playlistTab"
      :open="showMobileNav"
      :sync-active="syncActive"
      :peers-count="peers.length"
      :update-available="hasAvailableUpdate"
      @close="showMobileNav = false"
      @navigate-home="activeNav = 'home'; showMobileNav = false"
      @navigate-search="activeNav = 'search'; showMobileNav = false"
      @navigate-library="activeNav = 'library'; showMobileNav = false"
      @navigate-playlists="activeNav = 'playlists'; playlistView = null; playlistTab = 'regular'; showMobileNav = false"
      @navigate-smart-playlists="activeNav = 'playlists'; playlistTab = 'smart'; playlistView = null; editingSP = null; smartView = null; showMobileNav = false"
      @navigate-discovery="activeNav = 'discovery'; showMobileNav = false"
      @navigate-settings="openSettings()"
    />

    <!-- Main -->
    <main class="main">
      <AppTopbar
        :title="pageTitle"
        :subtitle="pageSubtitle"
        :can-nav-back="canNavBack"
        :can-nav-forward="canNavForward"
        :search-expanded="activeNav === 'search' && headerSearchExpanded"
        @open-menu="showMobileNav = true"
        @nav-back="navBack"
        @nav-forward="navForward"
      >
        <template v-if="activeNav === 'search'" #actions>
          <div class="header-search" :class="{ 'is-expanded': headerSearchExpanded }">
            <button ref="headerSearchToggle" type="button" class="control-button header-search-toggle" aria-label="Open search" @click="expandHeaderSearch"><AppIcon name="search" :size="20" /></button>
            <input v-model="searchQuery" class="library-search header-search-input" type="search" aria-label="Search tracks, artists, albums, genres" placeholder="Search…" autocomplete="off" autocorrect="off" autocapitalize="none" :spellcheck="false" @input="handleSearchInput" @blur="headerSearchExpanded = false" @keydown.esc="dismissHeaderSearch" />
          </div>
        </template>
        <template v-else-if="activeNav === 'home' || (isSettingsNav && settingsSection === 'debug')" #actions>
          <button v-if="activeNav === 'home'" class="control-button control-button-compact import-files-action" @click="uploadFiles"><AppIcon name="folder" /> Add files</button>
          <div v-else id="debug-sql-header-actions" />
        </template>
        <template v-else-if="isSettingsNav && settingsSection === 'cache'" #actions>
          <div id="cache-header-actions" />
        </template>
        <template v-else-if="activeNativePage" #actions>
          <button v-if="activeNativePage" class="control-button control-button-compact" :disabled="nativePageSubmitting" @click="submitNativePage">{{ activeNativePage.submitLabel }}</button>
        </template>
        <template v-if="activeNav === 'playlists' && playlistTab === 'smart' && editingSP" #title>
          <input v-model="editingSP.name" class="page-title-input" aria-label="Playlist name" placeholder="Playlist name" @input="saveSP()" @click.stop />
        </template>
      </AppTopbar>

      <div ref="contentRef" class="content" @scroll.passive="maybeLoadMoreResults">
        <!-- Home view -->
        <template v-if="activeNav === 'home'">
          <section>
            <div class="section-head">
              <h2>{{ !libraryLoading && libraryTotal === 0 ? 'Get started' : 'Recently played' }}</h2>
              <a class="show-all" href="#" @click.prevent="activeNav = 'history'; loadHistory()">Show all</a>
            </div>
            <div v-if="libraryLoading" class="library-empty">Loading…</div>
            <div
              v-else-if="visibleRecentTracks.length === 0 && libraryTotal === 0"
              class="card-list recent-onboarding-list"
              v-horizontal-scroll
            >
              <button type="button" class="card onboarding-music-card" @click="startOnboardingSync">
                <div class="cover onboarding-action-cover onboarding-sync-cover">
                  <AppIcon name="network" />
                  <span class="hover-play">
                    <span class="green-circle onboarding-card-go"><AppIcon name="go" :size="22" /></span>
                  </span>
                </div>
                <div class="card-title">Sync</div>
                <div class="card-artist">From another device</div>
              </button>

              <button type="button" class="card onboarding-music-card" @click="uploadFiles">
                <div class="cover onboarding-action-cover onboarding-upload-cover">
                  <AppIcon name="folder" />
                  <span class="hover-play">
                    <span class="green-circle onboarding-card-go"><AppIcon name="go" :size="22" /></span>
                  </span>
                </div>
                <div class="card-title">Upload</div>
                <div class="card-artist">Pick files from your device</div>
              </button>

              <div class="recent-onboarding-guide" aria-hidden="true">
                <img class="recent-onboarding-zippy" src="/zippi-sprites/zippi-introduce.webp" alt="" />
              </div>
            </div>
            <div v-else class="card-list" v-horizontal-scroll>
              <div v-for="(track, idx) in (visibleRecentTracks.length ? visibleRecentTracks : filterDuplicateTracks(libraryTracks).slice(0, 12))" :key="track.id + '-' + idx"
                class="card" :class="rarityClass(track.rarity)" :style="rarityVars(track.rarity)"
                @click="playRecentCard(idx)"
                @contextmenu.prevent="openTrackContextMenu($event, track)"
                @touchstart.passive="startTrackRowLongPress($event, track)"
                @touchmove.passive="moveTrackRowLongPress"
                @touchend="endTrackRowLongPress"
                @touchcancel="endTrackRowLongPress">
                <CoverImage class="cover" :src="coverUrl(track.cover_hash, 'medium')" :placeholder="placeholderCoverColors(track.file_hash)">
                  <div class="hover-play">
                    <button class="green-circle" type="button" @click.stop="toggleRecentCardPlayback(idx, track.id)">
                      <AppIcon name="play" v-if="!isTrackPlaying(track.id)" :size="18" />
                      <AppIcon name="pause" v-else :size="18" />
                    </button>
                  </div>
                </CoverImage>
                <div class="card-title">{{ track.title || track.path }}</div>
                <div class="card-artist"><ArtistLink :artist="track.artist" @open="openArtist" /></div>
              </div>
            </div>
          </section>

          <section v-if="hasHomePlaylistCandidates">
            <div class="section-head">
              <h2>Pinned Playlists</h2>
              <a
                class="show-all"
                href="#"
                @click.prevent="activeNav = 'playlists'; playlistTab = 'regular'; playlistView = null; smartView = null; editingSP = null"
              >Show all</a>
            </div>
            <div v-if="homePinnedItems.length === 0" class="library-empty">Pin playlists from Playlists or Flexible Playlists to keep them here.</div>
            <div v-else class="card-list" v-horizontal-scroll>
              <div
                v-for="item in homePinnedItems"
                :key="item.key"
                class="card"
                @click="openHomePinnedCard(item)"
                @contextmenu.prevent="openHomePinnedContextMenu($event, item)"
                @touchstart.passive="startHomePinnedCardLongPress($event, item)"
                @touchmove.passive="moveHomePinnedCardLongPress"
                @touchend="endHomePinnedCardLongPress"
                @touchcancel="endHomePinnedCardLongPress"
              >
                <CoverImage class="cover" :src="homePinnedCoverUrl(item)" :placeholder="placeholderCoverColors(item.key)" v-slot="{ loaded }">
                  <div class="hover-play">
                    <button v-if="item.trackCount" class="green-circle" type="button" @click.stop="playHomePinnedCard(item)">
                      <AppIcon name="play" :size="18" />
                    </button>
                  </div>
                  <span class="pinned-cover-icon" :class="{ 'pinned-cover-badge': loaded }" role="img" :aria-label="item.kind === 'regular' ? 'Playlist' : 'Flexible playlist'">
                    <AppIcon :name="item.kind === 'regular' ? 'playlist' : 'smart-playlist'" :size="loaded ? 16 : 30" />
                  </span>
                </CoverImage>
                <div class="card-title">{{ item.name }}</div>
                <div class="card-artist">{{ item.subtitle }}</div>
              </div>
            </div>
          </section>

          <section v-for="item in homePinnedSections" :key="`${item.key}:preview`">
            <div class="section-head">
              <h2>{{ item.name }}</h2>
              <a class="show-all" href="#" @click.prevent="openHomePinnedItem(item)">Show all</a>
            </div>
            <div v-if="item.previewTracks.length === 0" class="library-empty">No tracks in this playlist yet.</div>
            <div v-else class="track-list">
              <TrackRow
                v-for="(track, idx) in item.previewTracks"
                :key="`${item.key}:${track.id}`"
                :track="track"
                show-genre
                @play="playHomePinnedItem(item, idx)"
              />
            </div>
            <div v-if="item.tracks.length > item.previewTracks.length" class="library-empty home-playlist-more">… and {{ item.tracks.length - item.previewTracks.length }} more</div>
          </section>

          <section v-if="libraryTotal > 0">
            <div class="section-head">
              <h2>Made For You</h2>
              <a class="show-all" href="#">Show all</a>
            </div>
            <div class="card-list" v-horizontal-scroll>
              <div v-for="item in madeForYou" :key="item.id" class="card">
                <div class="cover" :style="`background: linear-gradient(135deg, ${item.colors[0]}, ${item.colors[1]})`">
                  <div class="hover-play">
                    <button class="green-circle">
                      <AppIcon name="play" :size="18" />
                    </button>
                  </div>
                </div>
                <div class="card-title">{{ item.title }}</div>
                <div class="card-artist"><ArtistLink :artist="item.artist" @open="openArtist" /></div>
              </div>
            </div>
          </section>
        </template>

        <!-- Library view -->
        <template v-else-if="activeNav === 'library'">
          <section>
            <div class="library-header page-toolbar">
              <input
                v-model="libraryQuery"
                class="library-search"
                type="text"
                placeholder="Filter tracks..."
              />
              <button class="control-button control-button-compact import-files-action" @click="uploadFiles"><AppIcon name="folder" /> Add files</button>
            </div>

            <div v-if="libraryLoading" class="library-empty">Loading…</div>
            <div v-else-if="filteredTracks.length === 0" class="library-empty">
              No tracks found. Add music to the data directory and it will appear here.
            </div>

            <div v-else class="track-groups">
              <div v-for="[artist, tracks] in groupedByArtist" :key="artist" class="track-group">
                <div class="group-artist">
                  <a v-if="hasArtistPage(artist)" class="group-artist-link" href="#" @click.prevent="openArtist(artist)">{{ artist }}</a>
                  <template v-else>{{ artistLabel(artist) }}</template>
                </div>
                <TrackRow
                  v-for="track in tracks"
                  :key="track.id"
                  :track="track"
                  show-number
                  :show-artist="false"
                  @play="playLibraryTrack(libraryFlatList.indexOf(track))"
                />
              </div>
            </div>

            <div v-if="libraryLoadingMore" class="library-empty library-load-more"><div class="identify-mini-spinner" /></div>
          </section>
        </template>

        <!-- Search view -->
        <template v-else-if="activeNav === 'search'">
          <section>
            <div class="search-source-tabs" role="tablist" aria-label="Search sources" @keydown="navigateSearchTabs">
              <button id="search-tab-local" type="button" class="control-button" role="tab" aria-controls="search-panel-local" :aria-selected="activeSearchSource === null" :tabindex="activeSearchSource === null ? 0 : -1" @click="selectedSearchSource = null">Local Library</button>
              <button v-for="(provider, index) in pluginSearchProviders" :id="`search-tab-plugin-${index}`" :key="provider.key" type="button" class="control-button" role="tab" :aria-controls="`search-panel-plugin-${index}`" :aria-selected="activeSearchSource === provider.key" :tabindex="activeSearchSource === provider.key ? 0 : -1" @click="selectedSearchSource = provider.key">{{ provider.label }}</button>
            </div>
            <div v-if="searchQuery.trim()" class="search-current-query">
              <span>Query: <strong>{{ searchQuery.trim() }}</strong></span>
              <button type="button" class="control-button control-button-compact" aria-label="Clear search query" @click="clearSearchQuery">Clear</button>
            </div>
            <div v-show="activeSearchSource === null" id="search-panel-local" role="tabpanel" aria-labelledby="search-tab-local" tabindex="0">
            <div v-if="libraryLoading" class="library-empty">Loading...</div>

            <template v-else>
              <template v-if="!searchQuery.trim()">
                <div v-if="searchRecentTracks.length" class="section-head search-section-head">
                  <h2>Start From Recent</h2>
                </div>

                <div v-if="searchRecentTracks.length" class="track-list">
                  <TrackRow
                    v-for="(track, idx) in searchRecentTracks"
                    :key="track.id"
                    :track="track"
                    show-year
                    show-genre
                    @play="playPlaylistTrack(searchRecentTracks, idx)"
                  />
                </div>
              </template>

              <template v-else>
                <div class="search-summary">
                  <span><strong>{{ localSearchTotal }}</strong> local tracks</span>
                  <span><strong>{{ searchArtistCount }}</strong> artists on this page</span>
                  <span><strong>{{ searchAlbumCount }}</strong> albums on this page</span>
                </div>


                <div v-if="localSearchLoading" class="library-empty search-inline-empty">Searching local library…</div>

                <div v-else-if="searchResults.length === 0" class="library-empty search-inline-empty">
                  Nothing in your library for "{{ searchQuery }}".
                </div>

                <div v-else class="track-list">
                  <TrackRow
                    v-for="(track, idx) in searchResults"
                    :key="track.id"
                    :track="track"
                    show-year
                    show-genre
                    @play="playPlaylistTrack(searchResults, idx)"
                  />
                </div>
                <div v-if="searchResults.length" class="library-page-controls library-page-controls-bottom">
                  <span>{{ localSearchPageLabel }}</span>
                  <div>
                    <button class="icon-btn text-action-btn" :disabled="localSearchOffset === 0" @click="previousLocalSearchPage"><AppIcon name="page-previous" /> Previous</button>
                    <button class="icon-btn text-action-btn" :disabled="!localSearchHasMore" @click="nextLocalSearchPage">Next <AppIcon name="page-next" /></button>
                  </div>
                </div>
              </template>

            </template>
            </div>
            <div v-for="(provider, index) in pluginSearchProviders" v-show="activeSearchSource === provider.key" :id="`search-panel-plugin-${index}`" :key="provider.key" role="tabpanel" :aria-labelledby="`search-tab-plugin-${index}`" tabindex="0">
              <PluginSearch :contribution="provider" :query="searchQuery" :shared-request="sharedSearchRequest?.key === provider.key ? sharedSearchRequest : undefined" @shared-search-started="sharedSearchRequest = undefined" />
            </div>
          </section>
        </template>

        <div v-else-if="activeNativePage" :key="activeNativePage.key" style="display: flex; flex-direction: column; height: 100%">
          <p v-if="nativePageError" role="alert">{{ nativePageError }}</p>
          <div ref="nativePageSlot" style="flex: 1; min-height: 0" />
        </div>
        <template v-else-if="activePluginPage">
          <PluginPanel :key="activePluginPage.key" :plugin-id="activePluginPage.pluginId" :view-id="activePluginPage.id" :context="pluginPageContext" />
        </template>

        <!-- History view -->
        <template v-else-if="activeNav === 'history'">
          <section>
            <div class="library-header">
              <div style="display:flex; align-items:center; gap:var(--space-3);">
                <button class="icon-btn text-action-btn" style="padding:var(--space-1);" @click="activeNav = 'home'">
                  <AppIcon name="back" :size="20" /> Home
                </button>
              </div>
            </div>
            <div v-if="historyLoading" class="library-empty">Loading...</div>
            <div v-else-if="historyEntries.length === 0" class="library-empty">No history yet.</div>
            <div v-else class="history-list">
              <TrackRow
                v-for="(entry, idx) in historyEntries"
                :key="idx"
                :track="entry.track"
                @play="playLibraryTrack(libraryFlatList.findIndex(t => t.id === entry.track.id))"
              >
                <template #extra>
                  <span class="history-time">{{ formatHistoryDate(entry.played_at) }}</span>
                </template>
              </TrackRow>
            </div>
          </section>
        </template>

        <!-- Playlists view -->
        <template v-else-if="activeNav === 'playlists'">
          <section>
            <!-- ── Regular playlists ─────────────────────────────────────── -->
            <template v-if="playlistTab === 'regular'">
              <!-- Playlist detail -->
              <template v-if="playlistView">
                <div class="library-header" style="justify-content:flex-end; flex-wrap:wrap;">
                  <button class="control-button playlist-action" @click="openAddSongs"><AppIcon name="add-to-playlist" /> Add songs</button>
                  <button class="control-button playlist-action" @click="uploadFilesToPlaylist(playlistView.id)"><AppIcon name="folder" /> Import files to this playlist</button>
                  <button v-if="playlistView.tracks.length" class="control-button control-button-primary playlist-action" @click="playRegularPlaylistTrack(0)"><AppIcon name="play" /> Play</button>
                </div>
                <div v-if="playlistView.tracks.length === 0" class="library-empty">No tracks yet. Right-click any track to add.</div>
                <div v-else class="track-list">
                  <TrackRow
                    v-for="(track, idx) in playlistView.tracks"
                    :key="track.id"
                    :track="track"
                    :playlist-id="playlistView.id"
                    @play="playRegularPlaylistTrack(idx)"
                  >
                    <template #extra>
                      <button class="icon-btn track-inline-action" title="Remove from playlist" @click.stop="removeTrackFromPlaylist(playlistView!.id, track.id)">
                        <AppIcon name="remove" />
                      </button>
                    </template>
                  </TrackRow>
                </div>
                <div v-if="playlistView.loadingMore" class="library-empty library-load-more"><div class="identify-mini-spinner" /></div>
              </template>
              <!-- Playlist list -->
              <template v-else>
                <div class="library-header page-toolbar">
                  <button class="control-button playlist-action" :aria-expanded="showNewPlaylistInput" @click="showNewPlaylistInput = !showNewPlaylistInput"><AppIcon name="add-to-playlist" /> New</button>
                </div>
                <div v-if="showNewPlaylistInput" style="display:flex; gap:var(--space-2); padding: 0 0 var(--space-4);">
                  <input
                    v-model="newPlaylistName"
                    class="library-search"
                    placeholder="Playlist name..."
                    style="flex:1;"
                    @keydown.enter="createPlaylist"
                    @keydown.esc="showNewPlaylistInput = false"
                  />
                  <button class="control-button control-button-primary playlist-action" @click="createPlaylist">Create</button>
                </div>
                <div v-if="playlists.length === 0" class="library-empty">No playlists yet.</div>
                <div v-else class="track-list">
                  <div v-for="pl in playlists" :key="pl.id" class="track-row" style="cursor:pointer;" @click="openPlaylist(pl)">
                    <PlaylistArtwork class="track-cover-sm" kind="regular" />
                    <div class="track-info">
                      <span class="track-title">{{ pl.name }}</span>
                      <span class="track-album">{{ pl.track_count }} track{{ pl.track_count !== 1 ? 's' : '' }}</span>
                    </div>
                    <button class="icon-btn" :class="{ green: pl.pinned }" style="margin-right:var(--space-1);" :title="pl.pinned ? 'Unpin from Home' : 'Pin to Home'" @click.stop="togglePlaylistPinned(pl)">
                      <AppIcon name="pin" :size="15" />
                    </button>
                    <button class="icon-btn" style="margin-right:var(--space-2);" title="Delete playlist" @click.stop="deletePlaylist(pl.id)">
                      <AppIcon name="delete" :size="16" />
                    </button>
                  </div>
                </div>
              </template>
            </template>

            <!-- ── Smart playlists ─────────────────────────────────────────── -->
            <template v-else>
              <!-- Editing a smart playlist -->
              <template v-if="editingSP">
                <div class="library-header" style="justify-content:flex-end;">
                  <span class="smart-track-count">{{ editingSPTotal }} tracks</span>
                </div>

                <!-- Match mode -->
                <div class="sp-match-row">
                  Match
                  <button :class="['sp-match-btn', editingSP.match === 'all' && 'active']" @click="editingSP.match = 'all'; saveSP()">ALL</button>
                  <button :class="['sp-match-btn', editingSP.match === 'any' && 'active']" @click="editingSP.match = 'any'; saveSP()">ANY</button>
                  of the following rules:
                </div>

                <!-- Rules -->
                <div class="sp-rules">
                  <div v-for="rule in editingSP.rules" :key="rule.id" class="sp-rule-row">
                    <AppSelect :model-value="rule.field" @update:model-value="rule.field = $event; onSPRuleFieldChange(rule)">
                      <option value="any">Any field</option>
                      <option value="title">Title</option>
                      <option value="artist">Artist</option>
                      <option value="album">Album</option>
                      <option value="album_artist_or_artist">Album artist</option>
                      <option value="genre">Genre</option>
                      <option value="tags">Tags</option>
                      <option value="rarity">Rarity</option>
                      <option value="path">Path</option>
                      <option value="extension">Extension</option>
                      <option value="disc_number">Disc #</option>
                      <option value="track_number">Track #</option>
                      <option value="duration_secs">Duration</option>
                      <option value="year">Year</option>
                      <option value="play_count">Play count</option>
                      <option value="is_liked">Is liked</option>
                      <option value="date_added">Date added</option>
                      <option value="sort">Sort by</option>
                    </AppSelect>

                    <template v-if="spFieldType(rule.field) === 'text'">
                      <span class="sp-op-label">contains</span>
                      <input class="library-search sp-text-input" v-model="rule.value" placeholder="search…" @input="saveSP()" />
                    </template>
                    <template v-else-if="spFieldType(rule.field) === 'number'">
                      <AppSelect :model-value="rule.op" @update:model-value="rule.op = $event; saveSP()">
                        <option value="gte">≥</option>
                        <option value="lte">≤</option>
                        <option value="eq">=</option>
                      </AppSelect>
                      <input class="library-search sp-num-input" type="number" min="0" v-model="rule.value" @input="saveSP()" />
                    </template>
                    <template v-else-if="spFieldType(rule.field) === 'bool'">
                      <button :class="['sp-match-btn', rule.op === 'is_true' && 'active']" @click="rule.op = 'is_true'; saveSP()">Yes</button>
                      <button :class="['sp-match-btn', rule.op === 'is_false' && 'active']" @click="rule.op = 'is_false'; saveSP()">No</button>
                    </template>
                    <template v-else-if="spFieldType(rule.field) === 'date'">
                      <AppSelect :model-value="rule.op" @update:model-value="rule.op = $event; saveSP()">
                        <option value="gte">after</option>
                        <option value="lte">before</option>
                        <option value="eq">on</option>
                      </AppSelect>
                      <input class="library-search sp-text-input" type="date" v-model="rule.value" @change="saveSP()" />
                    </template>
                    <template v-else-if="spFieldType(rule.field) === 'sort'">
                      <span class="sp-op-label">by</span>
                      <AppSelect :model-value="normalizeSPSortField(rule.value)" @update:model-value="rule.value = normalizeSPSortField($event); saveSP()">
                        <option v-for="option in SP_SORT_FIELD_OPTIONS" :key="option.value" :value="option.value">{{ option.label }}</option>
                      </AppSelect>
                      <AppSelect :model-value="normalizeSPSortOp(rule.op)" @update:model-value="rule.op = normalizeSPSortOp($event); saveSP()">
                        <option value="sort_asc">ASC</option>
                        <option value="sort_desc">DESC</option>
                      </AppSelect>
                    </template>
                    <template v-else>
                      <div class="sp-multiselect">
                        <label v-for="v in spUniqueValues(rule.field)" :key="v" class="sp-chip" :class="{ selected: spIsSelected(rule, v) }" @click="spToggleValue(rule, v)">{{ v }}</label>
                        <span v-if="spUniqueValues(rule.field).length === 0" class="smart-empty-values">No values in library</span>
                      </div>
                    </template>

                    <button class="icon-btn" style="margin-left:auto; flex-shrink:0;" @click="removeSPRule(rule.id)" title="Remove rule">
                      <AppIcon name="remove" :size="14" />
                    </button>
                  </div>
                  <button class="sp-add-rule-btn" @click="addSPRule()">+ Add rule</button>
                </div>

                <!-- Preview -->
                <div class="sp-preview-header">Preview ({{ editingSPTotal }} tracks)</div>
                <div v-if="editingSP.rules.length === 0" class="library-empty">Add rules above to filter your library.</div>
                <div v-else-if="editingSPLoading" class="library-empty">Updating preview…</div>
                <div v-else-if="editingSPTotal === 0" class="library-empty">No tracks match the current rules.</div>
                <div v-else class="track-list sp-preview">
                  <TrackRow
                    v-for="track in editingSPTracks"
                    :key="track.id"
                    :track="track"
                    show-year
                    show-genre
                    @play="playLibraryTrack(libraryFlatList.findIndex(t => t.id === track.id))"
                  />
                  <div v-if="editingSPTotal > editingSPTracks.length" class="library-empty" style="padding:var(--space-3) 0;">… and {{ editingSPTotal - editingSPTracks.length }} more</div>
                </div>
              </template>

              <!-- Viewing a smart playlist (read-only) -->
              <template v-else-if="smartView">
                <div class="library-header" style="justify-content:flex-end;">
                  <div style="display:flex;gap:var(--space-2);">
                    <button class="control-button playlist-action" @click="editingSP = { ...smartView! }; smartView = null"><AppIcon name="edit" /> Edit</button>
                    <button v-if="smartViewTracks.length" class="control-button control-button-primary playlist-action" @click="playSmartPlaylistTrack(0)"><AppIcon name="play" /> Play</button>
                  </div>
                </div>
                <div v-if="smartViewLoading" class="library-empty">Loading playlist…</div>
                <div v-else-if="smartViewTotal === 0" class="library-empty">No tracks match this smart playlist.</div>
                <div v-else class="track-list">
                  <TrackRow
                    v-for="(track, idx) in smartViewTracks"
                    :key="track.id"
                    :track="track"
                    show-year
                    show-genre
                    @play="playSmartPlaylistTrack(idx)"
                  />
                  <div v-if="smartViewLoadingMore" class="library-load-more"><span class="identify-mini-spinner" aria-label="Loading more tracks" /></div>
                </div>
              </template>

              <!-- Smart playlist list -->
              <template v-else>
                <div class="library-header page-toolbar">
                  <button class="control-button playlist-action" :aria-expanded="showNewSPInput" @click="showNewSPInput = !showNewSPInput"><AppIcon name="add-to-playlist" /> New</button>
                </div>
                <div v-if="showNewSPInput" style="display:flex; gap:var(--space-2); padding: 0 0 var(--space-4);">
                  <input v-model="newSPName" class="library-search" placeholder="Smart playlist name…" style="flex:1;" @keydown.enter="createSmartPlaylist" @keydown.esc="showNewSPInput = false" />
                  <button class="control-button control-button-primary playlist-action" @click="createSmartPlaylist">Create</button>
                </div>
                <div v-if="smartPlaylists.length === 0" class="library-empty">No flexible playlists yet.</div>
                <div v-else class="track-list">
                  <div v-for="sp in smartPlaylists" :key="sp.id" class="track-row" style="cursor:pointer;" @click="smartView = sp">
                    <PlaylistArtwork class="track-cover-sm" kind="smart" />
                    <div class="track-info">
                      <span class="track-title">{{ sp.name }}</span>
                      <span class="track-album">{{ sp.rules.length }} rule{{ sp.rules.length !== 1 ? 's' : '' }} · {{ smartPlaylistPreviews[sp.id]?.total ?? 0 }} tracks</span>
                    </div>
                    <button class="icon-btn" :class="{ green: sp.pinned }" style="margin-right:var(--space-1);" :title="sp.pinned ? 'Unpin from Home' : 'Pin to Home'" @click.stop="toggleSmartPlaylistPinned(sp)">
                      <AppIcon name="pin" :size="15" />
                    </button>
                    <button class="icon-btn" style="margin-right:var(--space-1);" title="Edit" @click.stop="editingSP = { ...sp }; smartView = null">
                      <AppIcon name="edit" :size="14" />
                    </button>
                    <button class="icon-btn" style="margin-right:var(--space-2);" title="Delete" @click.stop="deleteSmartPlaylist(sp.id)">
                      <AppIcon name="delete" :size="14" />
                    </button>
                  </div>
                </div>
              </template>
            </template>
          </section>
        </template>

        <!-- Duplicates view -->
        <template v-else-if="activeNav === 'dedup'">
          <section>
            <div class="library-header page-toolbar">
              <div class="dedup-toolbar">
                <button
                  class="dedup-filter-btn"
                  :class="{ active: dedupFilter === 'all' }"
                  @click="dedupFilter = 'all'"
                >All groups</button>
                <button
                  class="dedup-filter-btn"
                  :class="{ active: dedupFilter === 'unresolved' }"
                  @click="dedupFilter = 'unresolved'"
                >Unresolved</button>
                <button class="control-button dedup-rescan-btn" @click="openDedup()" :disabled="dedupLoading" :aria-busy="dedupLoading">
                  <AppIcon name="refresh" :size="14" />
                  Rescan
                </button>
              </div>
            </div>

            <div v-if="dedupLoading" class="library-empty">Scanning library…</div>

            <div v-else-if="dedupError" class="settings-error dedup-error">{{ dedupError }}</div>

            <template v-else-if="dedupGroups.length === 0">
              <p class="search-empty-copy dedup-clean-copy">
                <AppIcon name="success" :size="20" class="success-icon" />
                No duplicates found. Your library looks clean!
              </p>
            </template>

            <template v-else>
              <div class="dedup-summary">
                Found <strong>{{ dedupGroups.length }}</strong> potential duplicate group{{ dedupGroups.length === 1 ? '' : 's' }}.
                Click a track to toggle it between Keep and Duplicate, then click Apply.
              </div>

              <div v-for="{ g, i } in dedupFilteredGroups" :key="i" class="dedup-group">
                <div class="dedup-group-header">
                  <div class="dedup-group-title">
                    Group {{ i + 1 }}
                    <span class="dedup-track-count">{{ g.tracks.length }} tracks</span>
                  </div>
                  <div class="dedup-reasons">
                    <span v-for="r in g.reasons" :key="r" class="dedup-reason-tag">{{ r }}</span>
                  </div>
                </div>

                <div class="dedup-group-tracks">
                  <div
                    v-for="track in g.tracks"
                    :key="track.id"
                    class="track-row dedup-track-row"
                    :class="[
                      rarityClass(track.rarity),
                      { 'dedup-keep': !dedupIsMarkedDuplicate(i, track.id), 'dedup-remove': dedupIsMarkedDuplicate(i, track.id), 'dedup-already-marked': track.is_duplicate }
                    ]"
                    :style="rarityVars(track.rarity)"
                    @click="dedupToggleTrack(i, track.id)"
                  >
                    <CoverImage class="track-cover-sm" :src="coverUrl(track.cover_hash, 'small')" :placeholder="placeholderCoverColors(track.file_hash)" />
                    <div class="track-info">
                      <div class="track-title-row">
                        <span class="track-title">{{ track.title || track.path }}</span>
                        <span v-if="!dedupIsMarkedDuplicate(i, track.id)" class="dedup-keep-badge">Keep</span>
                        <span v-else class="dedup-remove-badge">Duplicate</span>
                      </div>
                      <span class="track-album">
                        <ArtistLink :artist="track.artist" @open="openArtist" /><template v-if="track.album">, {{ track.album }}</template>
                      </span>
                      <span class="dedup-track-meta">
                        <span>{{ track.path }}</span>
                        <span v-if="track.play_count > 0"><AppIcon name="play-count" :size="12" /> {{ track.play_count }}</span>
                        <span v-if="track.manually_edited" class="dedup-edited-tag">edited</span>
                        <span v-if="track.is_duplicate" class="dedup-flagged-tag">flagged</span>
                      </span>
                    </div>
                    <div class="dedup-keep-radio">
                      <div class="dedup-radio-dot" :class="{ active: !dedupIsMarkedDuplicate(i, track.id) }"></div>
                    </div>
                  </div>
                </div>
              </div>

              <div class="dedup-actions">
                <button
                  v-if="dedupHasPersistedFlags"
                  class="control-button"
                  style="margin-right: auto;"
                  @click="invoke('unmark_duplicates', { ids: dedupGroups.flatMap(g => g.tracks.filter(t => t.is_duplicate).map(t => t.id)) }).then(() => openDedup()).then(() => loadLibrary())"
                >
                  Unmark all
                </button>
                <button class="control-button control-button-primary" @click="dedupConfirmOpen = true" :disabled="dedupApplying">
                  Mark as duplicates ({{ dedupMarkedTotal }})
                </button>
              </div>
            </template>
          </section>
        </template>

        <!-- Discovery view -->
        <template v-else-if="activeNav === 'discovery'">
          <section>
            <div class="library-header discovery-header page-toolbar">
              <div class="discovery-toolbar">
                <button class="sync-toggle" @click="openDeviceSettings"><span class="device-emoji">{{ deviceEmoji }}</span> Settings</button>
                <button
                  class="sync-toggle"
                  :class="{ active: syncEnabled }"
                  @click="toggleSync"
                  :title="syncEnabled ? 'Sync on — click to disable' : 'Sync off — click to enable'"
                >
                  <AppIcon name="sync" :size="14" />
                  Sync
                </button>
              </div>
            </div>
            <div class="search-summary discovery-summary">
              <span><strong>{{ peers.length }}</strong> devices</span>
              <span><strong>{{ syncEnabled ? 'On' : 'Off' }}</strong> sync</span>
              <span><strong>mDNS</strong> auto discovery</span>
            </div>
            <div v-if="!peers.length" class="library-empty discovery-empty">
              <span>No other instances found.</span>
              <span class="discovery-help-text">Make sure devices are on the same Wi-Fi network.</span>
            </div>
            <div v-else class="track-list discovery-list">
              <div v-for="peer in peers" :key="peer.host" class="track-row discovery-row">
                <div class="track-cover-sm peer-icon">{{ peer.device_emoji || syncProgress[peer.name]?.device_emoji || '🎵' }}</div>
                <div class="track-info discovery-info">
                  <div class="track-title-row">
                    <span class="track-title">{{ peer.device_name || peerDeviceNames[peer.name] || peer.name }}</span>
                    <span v-if="isRemoteOutputPeer(peer)" class="track-playback-badge next discovery-output-pill">Output</span>
                    <span class="discovery-status-pill" :class="peerPlaybackClass(peer)">
                      <span class="peer-playback-icon" aria-hidden="true">
                        <AppIcon name="play" v-if="peer.playback?.state === 'playing'" :size="14" />
                        <AppIcon name="pause" v-else-if="peer.playback?.state === 'paused'" :size="14" />
                        <AppIcon name="stop" v-else :size="14" />
                      </span>
                      {{ peerPlaybackLabel(peer) }}
                    </span>
                  </div>
                  <span class="track-album discovery-meta">
                    {{ peerNowPlayingText(peer) || 'No active playback' }} · {{ peer.host }}:{{ peer.port }}
                  </span>
                  <template v-if="syncProgress[peer.name]">
                    <div class="discovery-sync-block">
                      <div class="sync-status-row">
                        <span class="sync-status" :class="'sync-' + syncProgress[peer.name].phase">
                          {{ syncStatusText(syncProgress[peer.name]) }}
                        </span>
                        <span v-if="syncCountText(syncProgress[peer.name])" class="sync-count">
                          {{ syncCountText(syncProgress[peer.name]) }}
                        </span>
                      </div>
                      <div class="sync-bar-wrap" v-if="['download','reindex','merging'].includes(syncProgress[peer.name].phase)">
                        <div class="sync-bar" :style="{ width: syncItemPercent(syncProgress[peer.name]) + '%' }" />
                        <div class="sync-bar-overall" :style="{ width: syncOverallPercent(syncProgress[peer.name]) + '%' }" />
                      </div>
                    </div>
                  </template>
                </div>
                <button
                  v-if="syncEnabled"
                  class="sync-now-btn discovery-sync-btn"
                  @click="syncPeer(peer)"
                  :disabled="['index','download','reindex','merging'].includes(syncProgress[peer.name]?.phase ?? '')"
                  :aria-busy="['index','download','reindex','merging'].includes(syncProgress[peer.name]?.phase ?? '')"
                  title="Sync now"
                >
                  <AppIcon name="sync" :size="16" />
                </button>
              </div>
            </div>
          </section>
        </template>

        <template v-else-if="isSettingsNav || activeNav === 'about'">
          <SettingsView
            v-model:show-duplicate-tracks="showDuplicateTracks"
            :section="activeNav === 'about' ? 'about' : settingsSection"
            :data-dir="displayedLibraryDataDir"
            :index-busy="libraryScanBusy"
            :index-current="indexCurrent" :index-total="indexTotal" :index-done="indexDone" :index-added="indexAdded"
            :identify-busy="identifyPreparing || (identifyRunning && !identifyDone)" :action-error="settingsActionError" :action-message="settingsActionMessage"
            :output-devices="outputDevices" :current-device="currentDevice" :selected-device="selectedOutputDevice"
            :current-sample-rate="currentSampleRate" :native-sample-rate="nativeSampleRate"
            :audio-loading="audioLoading" :audio-busy="audioBusy" :audio-error="deviceMenuError"
            :remote-output-label="remoteOutputPeer ? peerLabel(remoteOutputPeer) : ''"
            :sync-enabled="syncEnabled" :sync-busy="syncBusy" :sync-error="syncError" :sync-active="syncActive" :peers-count="peers.length"
            :update-available="hasAvailableUpdate"
            :cover-url="currentCoverUrl" :cover-colors="currentTrack.colors"
            @navigate="openSettings" @open-folder="openSettingsFolder" @upload-files="uploadFiles" @reindex="doReindex" @identify="identifyFromSettings"
            @duplicates="activeNav = 'dedup'; openDedup()" @devices="activeNav = 'discovery'"
            @refresh-audio="refreshOutputDevices" @select-output="selectSettingsOutput" @select-sample-rate="selectSettingsSampleRate"
            @toggle-sync="toggleSync" @device-saved="onDeviceSettingsSaved"
          >
            <template #appearance-track>
              <div v-for="(rarity, index) in ['Epic', 'Legendary', 'Mythic']" :key="rarity" class="track-row appearance-track-preview" :class="rarityClass(rarity)" :style="rarityVars(rarity)" role="listitem" :aria-label="`${rarity} track appearance preview`">
                <div class="track-cover-sm" :style="currentCoverUrl
                  ? { backgroundImage: `url(${currentCoverUrl})`, backgroundSize: 'cover', backgroundPosition: 'center' }
                  : { background: `linear-gradient(135deg, ${currentTrack.colors[0]}, ${currentTrack.colors[1]})` }" />
                <span class="track-num">{{ index + 1 }}</span>
                <div class="track-info">
                  <div class="track-title-row"><span class="track-title">Preview track {{ index + 1 }}</span></div>
                  <span class="track-album">{{ nowPlaying?.album || 'Your music library' }}</span>
                </div>
                <span class="track-dur">{{ formatDuration(213 + index * 24) }}</span>
              </div>
            </template>
            <template #about>
              <AboutPanel :info="aboutInfo" :loading="aboutLoading" :error="aboutError" :status="aboutUpdateStatus"
                :checking="aboutCheckingUpdates" :updating="aboutUpdating" :progress="aboutUpdateProgress"
                :desktop-ready="aboutDesktopUpdateReady" :update-error="aboutUpdateError" :update-done="aboutUpdateDone"
                :android-update="aboutAndroidUpdate" :auto-check="autoUpdateChecks" @update:auto-check="autoUpdateChecks = $event" @cancel-update="cancelAboutUpdate"
                @check="checkAboutUpdates" @update="doAboutUpdate" @open-release="openAboutDownloadLink"
                @open-repository="openUrl('https://github.com/' + (aboutInfo?.release_repo || 'NoName-Audio/player'))"
                @retry="loadAbout(true)" @open-external="openUrl" />
            </template>
          </SettingsView>
        </template>

        <template v-else-if="activeNav === 'artist'">
          <ArtistView
            :name="navTarget"
            :include-duplicates="showDuplicateTracks"
            :library-version="libraryVersion"
            @play="playPlaylistTrack"
          />
        </template>

        <template v-else-if="activeNav === 'album'">
          <AlbumView
            :name="navTarget"
            :album-artist-or-artist="navTargetArtist"
            :include-duplicates="showDuplicateTracks"
            :library-version="libraryVersion"
            @play="playPlaylistTrack"
          />
        </template>
      </div>
    </main>

    <!-- Context menus -->
    <Teleport to="body">
    <div class="detail-track-popups">
    <ResponsivePopup
      :open="!!trackContextMenu"
      :anchor-x="trackContextMenu?.x ?? null"
      :anchor-y="trackContextMenu?.y ?? null"
      wrapper-class="track-context-menu-wrapper"
      panel-class="playlist-menu track-context-menu"
      @close="trackContextMenu = null"
    >
      <template v-if="trackContextMenu">
        <div class="playlist-menu-header">Track actions</div>
        <button class="playlist-menu-item" @click="toggleLikeFromTrackContext">{{ trackContextMenu.track.is_liked ? 'Unlike' : 'Like' }}</button>
        <button v-if="hasArtistPage(trackContextMenu.track.artist)" class="playlist-menu-item" @click="openArtist(trackContextMenu.track.artist); if (trackContextMenu.fromDetail) showDetail = false; trackContextMenu = null">Go to artist</button>
        <button v-if="trackContextMenu.track.album" class="playlist-menu-item" @click="openAlbum(trackContextMenu.track.album, trackContextMenu.track.album_artist_or_artist ?? ''); if (trackContextMenu.fromDetail) showDetail = false; trackContextMenu = null">Go to album</button>
        <button v-for="action in pluginTrackActions" :key="action.key" class="playlist-menu-item" @click="runPluginTrackAction(action)">{{ action.label }}</button>
        <button v-if="trackContextMenu.track.path && !trackContextMenu.track.plugin_source" class="playlist-menu-item" @click="shareTrackFromTrackContext">Share</button>
        <button class="playlist-menu-item" @click="addTrackToPlaylistFromTrackContext">Add to playlist</button>
        <button class="playlist-menu-item" @click="editTrackFromTrackContext">Edit metadata</button>
        <button v-if="trackContextMenu.fromDetail && canShowPlaybackVideo && trackContextMenu.track.id > 0 && !trackContextMenu.track.plugin_source && trackContextMenu.track.id === nowPlaying?.id" class="playlist-menu-item" :disabled="savingFrameCover" @click="saveVideoFrameCover">Use current frame as cover</button>
        <button class="playlist-menu-item" @click="identifyTrackFromTrackContext">Identify</button>
        <button
          v-if="trackContextMenu.playlistId !== null"
          class="playlist-menu-item danger"
          @click="removeTrackFromPlaylistFromTrackContext"
        >
          Remove from playlist
        </button>
        <button class="playlist-menu-item danger" @click="hideTrackAsDuplicateFromTrackContext">Hide (mark as duplicate)</button>
        <button v-if="trackContextMenu.track.id > 0 && !trackContextMenu.track.plugin_source" class="playlist-menu-item danger" @click="deleteTrackFromContext">Delete from disk…</button>
      </template>
    </ResponsivePopup>
    </div>
    </Teleport>

    <ResponsivePopup
      :open="!!homePinnedContextMenu"
      :anchor-x="homePinnedContextMenu?.x ?? null"
      :anchor-y="homePinnedContextMenu?.y ?? null"
      wrapper-class="home-pinned-context-menu-wrapper"
      panel-class="playlist-menu"
      @close="homePinnedContextMenu = null"
    >
      <template v-if="homePinnedContextMenu">
        <div class="playlist-menu-header">{{ homePinnedContextMenu.item.kind === 'regular' ? 'Playlist actions' : 'Flexible playlist actions' }}</div>
        <button class="playlist-menu-item" @click="openHomePinnedFromContextMenu">Open</button>
        <button v-if="homePinnedContextMenu.item.trackCount > 0" class="playlist-menu-item" @click="playHomePinnedFromContextMenu">Play</button>
        <button v-if="homePinnedContextMenu.item.kind === 'smart'" class="playlist-menu-item" @click="editHomePinnedFromContextMenu">Edit rules</button>
        <button class="playlist-menu-item" @click="unpinHomePinnedFromContextMenu">Unpin from Home</button>
        <button class="playlist-menu-item danger" @click="deleteHomePinnedFromContextMenu">Delete</button>
      </template>
    </ResponsivePopup>

    <Teleport to="body">
    <div class="detail-track-popups">
    <ResponsivePopup
      :open="!!addToPlaylistMenu"
      :anchor-x="addToPlaylistMenu?.x ?? null"
      :anchor-y="addToPlaylistMenu?.y ?? null"
      wrapper-class="add-to-playlist-menu-wrapper"
      panel-class="playlist-menu"
      @close="addToPlaylistMenu = null"
    >
      <template v-if="addToPlaylistMenu">
        <div class="playlist-menu-header">Add to playlist</div>
        <div v-if="playlists.length === 0" class="playlist-menu-empty">No playlists. Create one first.</div>
        <button
          v-for="pl in playlists"
          :key="pl.id"
          class="playlist-menu-item"
          @click="addTrackToPlaylist(pl.id, addToPlaylistMenu!.track.id); addToPlaylistMenu = null"
        >
          {{ pl.name }}
        </button>
      </template>
    </ResponsivePopup>
    </div>
    </Teleport>

    <Transition name="modal">
      <div v-if="updatePromptOpen" class="modal-overlay" @click.self="updatePromptOpen = false">
        <div class="modal update-prompt-modal">
          <div class="modal-header">
            <h3>Update available</h3>
            <button class="icon-btn" @click="updatePromptOpen = false">
              <AppIcon name="close" :size="18" />
            </button>
          </div>
          <div class="modal-body">
            <p class="modal-copy">Version {{ aboutUpdateStatus?.latest_version }} of Player is available. Do you want to update now?</p>
            <label class="check-option"><input v-model="autoUpdateChecks" type="checkbox" :true-value="false" :false-value="true" /> Don't check for updates automatically</label>
            <p v-if="aboutUpdateError" class="error" role="alert">{{ aboutUpdateError }}</p>
          </div>
          <div class="modal-footer">
            <button class="control-button" @click="updatePromptOpen = false">Later</button>
            <button class="control-button control-button-primary" :disabled="aboutUpdating" :aria-busy="aboutUpdating" @click="updateFromPrompt()">
              {{ aboutUpdating ? (aboutUpdateProgress !== null ? `Downloading ${aboutUpdateProgress}%` : 'Downloading…') : 'Update now' }}
            </button>
          </div>
        </div>
      </div>
    </Transition>

    <ResponsivePopup
      :open="addSongsOpen"
      wrapper-class="dedup-confirm-popup-wrapper"
      panel-class="settings-dropdown dedup-confirm-popup"
      centered
      show-actions
      cancel-label="Cancel"
      :save-label="addSongsBusy ? 'Adding…' : 'Add'"
      :save-disabled="addSongsBusy || addSongsSelected.length === 0"
      :save-busy="addSongsBusy"
      @close="addSongsOpen = false"
      @cancel="addSongsOpen = false"
      @save="saveAddSongs()"
    >
      <div class="modal-header">
        <h3>Add songs</h3>
        <button class="icon-btn" @click="addSongsOpen = false">
          <AppIcon name="close" :size="18" />
        </button>
      </div>
      <div class="modal-body">
        <input v-model="addSongsQuery" class="library-search" type="text" placeholder="Search tracks..." />
        <div v-if="addSongsResults.length === 0" class="library-empty">No tracks found.</div>
        <div v-else class="add-songs-list">
          <label v-for="track in addSongsResults" :key="track.id" class="add-songs-row">
            <input v-model="addSongsSelected" type="checkbox" :value="track.id" />
            <span class="track-title">{{ track.title || track.path }}</span>
            <span class="track-album">{{ track.artist }}</span>
          </label>
        </div>
      </div>
    </ResponsivePopup>

    <!-- Dedup confirm modal -->
    <ResponsivePopup
      :open="dedupConfirmOpen"
      wrapper-class="dedup-confirm-popup-wrapper"
      panel-class="settings-dropdown dedup-confirm-popup"
      centered
      show-actions
      cancel-label="Cancel"
      :save-label="dedupApplying ? 'Marking…' : 'Mark as duplicates'"
      :save-disabled="dedupApplying"
      :save-busy="dedupApplying"
      @close="dedupConfirmOpen = false"
      @cancel="dedupConfirmOpen = false"
      @save="applyDedup()"
    >
      <div class="modal-header">
        <h3>Confirm marking</h3>
        <button class="icon-btn" @click="dedupConfirmOpen = false">
          <AppIcon name="close" :size="18" />
        </button>
      </div>
      <div class="modal-body">
        <p class="modal-copy">
          <strong>{{ dedupMarkedTotal }}</strong>
          track(s) will be flagged as duplicates in the database. Files stay on disk. You can unmark them at any time.
        </p>
        <div v-if="dedupError" class="settings-error">{{ dedupError }}</div>
      </div>
    </ResponsivePopup>

    <!-- Edit modal -->
    <Transition name="modal">
      <div v-if="editingTrack" class="modal-overlay" @click.self="editingTrack = null">
        <div class="modal edit-track-modal">
          <div class="modal-header">
            <h3>Edit Track</h3>
            <button class="icon-btn" @click="editingTrack = null">
              <AppIcon name="close" :size="18" />
            </button>
          </div>
          <div class="modal-body edit-track-body">
            <label class="field">
              <span>Title</span>
              <input v-model="editForm.title" />
            </label>
            <label class="field">
              <span>Artist</span>
              <input v-model="editForm.artist" />
            </label>
            <label class="field">
              <span>Album</span>
              <input v-model="editForm.album" />
            </label>
            <label class="field">
              <span>Album artist</span>
              <input v-model="editForm.album_artist" :placeholder="albumArtistPlaceholder" />
            </label>
            <label class="field">
              <span>Track #</span>
              <input v-model.number="editForm.track_number" type="number" min="0" />
            </label>
            <label class="field">
              <span>Disc #</span>
              <input v-model.number="editForm.disc_number" type="number" min="1" />
            </label>
            <label class="field">
              <span>Year</span>
              <input v-model.number="editForm.year" type="number" min="0" />
            </label>
            <label class="field">
              <span>Genre</span>
              <input v-model="editForm.genre" />
            </label>
            <label class="field">
              <span>User tags</span>
              <input v-model="editForm.tags" placeholder="tag one, tag two" />
            </label>
            <label class="field">
              <span>Play count</span>
              <input v-model.number="editForm.play_count" type="number" min="0" />
            </label>
            <label class="field">
              <span>Liked</span>
              <AppSelect v-model="editForm.is_liked" variant="filled">
                <option :value="false">No</option>
                <option :value="true">Yes</option>
              </AppSelect>
            </label>
            <label class="field">
              <span>Date added</span>
              <input v-model="editForm.date_added" type="date" />
            </label>
            <label class="field">
              <span>Rarity</span>
              <AppSelect v-model="editForm.rarity" variant="filled">
                <option value="">Unset</option>
                <option v-for="rarity in TRACK_RARITY_OPTIONS" :key="rarity" :value="rarity">{{ rarity }}</option>
              </AppSelect>
            </label>
            <section class="embedded-track-tags">
              <h3>Embedded file tags</h3>
              <p v-if="embeddedTagsLoading" role="status">Reading file tags…</p>
              <p v-else-if="embeddedTagsError" role="alert">Could not read file tags: {{ embeddedTagsError }}</p>
              <p v-else-if="!embeddedTrackTags.length">No embedded tags found.</p>
              <dl v-else>
                <template v-for="([name, value], index) in embeddedTrackTags" :key="index">
                  <dt>{{ name }}</dt>
                  <dd>{{ value }}</dd>
                </template>
              </dl>
            </section>
          </div>
          <div class="modal-footer">
            <button class="control-button" @click="editingTrack = null">Cancel</button>
            <button class="control-button control-button-primary" @click="saveTrack">Save</button>
          </div>
        </div>
      </div>
    </Transition>

    <!-- Index progress pill (clickable to open log) -->
    <div class="activity-dock" :class="{ 'activity-active': indexRunning || analysisRunning || libraryPageLoading || pluginStartup === 'loading' || playlistStartup === 'loading', 'behind-player-detail': showDetail && nowPlaying }">
      <div id="mobile-plugin-status" class="mobile-plugin-status" />
      <button
        type="button"
        class="identify-mini activity-mini"
        :class="{ 'index-done': indexDone }"
        aria-label="Open activity log"
        @click="indexLogOpen = true"
      >
        <template v-if="libraryPageLoading">
          <div class="identify-mini-spinner" />
        </template>
        <template v-else-if="indexRunning">
          <div v-if="!indexDone" class="identify-mini-spinner" />
          <AppIcon name="success" v-else :size="16" class="success-icon" />
          <span v-if="!indexDone">{{ indexCurrent }}/{{ indexTotal }}</span>
          <span v-else>+{{ indexAdded }}</span>
        </template>
        <template v-else-if="analysisRunning">
          <div class="identify-mini-spinner" />
          <span>{{ analysisCurrent }}/{{ analysisTotal }}</span>
        </template>
        <template v-else-if="pluginStartup === 'loading' || playlistStartup === 'loading'">
          <div class="identify-mini-spinner" />
          <span v-if="pluginStartup === 'loading'" class="activity-plugin-label" :title="startupPlugin ? `Loading ${startupPlugin}` : undefined">{{ startupPlugin ? `Loading ${startupPlugin}` : 'Loading plugins' }}</span>
          <span v-if="playlistStartup === 'loading'">{{ playlistLoadingLabel }}</span>
        </template>
        <template v-else>
          <AppIcon name="activity" :size="15" />
        </template>
        <span v-if="!indexRunning && !analysisRunning && ((pluginStartup !== 'loading' && playlistStartup !== 'loading') || libraryPageLoading)" class="activity-mini-label">Activity</span>
      </button>
    </div>

    <!-- Identify progress mini indicator (top-right when minimized) -->
    <div class="status-pills">
      <!-- Identify progress pill -->
      <div v-if="identifyRunning && identifyMinimized" class="identify-mini" @click="identifyMinimized = false">
        <div v-if="!identifyDone" class="identify-mini-spinner" />
        <span>{{ identifyCurrent }}/{{ identifyTotal }}</span>
        <span v-if="identifyDone" class="identify-mini-done"><AppIcon name="done" /></span>
      </div>
    </div>

    <!-- Identify progress modal -->
    <Transition name="modal">
      <div v-if="identifyRunning && !identifyMinimized" class="modal-overlay" @click.self="identifyMinimized = true">
        <div class="modal identify-modal">
          <div class="modal-header">
            <h3>Identifying tracks <span class="powered-by">powered by <a href="https://acoustid.org" target="_blank">AcoustID</a></span></h3>
            <div style="display:flex;gap:var(--space-2)">
              <button class="icon-btn" title="Minimize" @click="identifyMinimized = true">
                <AppIcon name="minimize" :size="18" />
              </button>
              <button v-if="identifyDone" class="icon-btn" title="Close" @click="identifyRunning = false">
                <AppIcon name="close" :size="18" />
              </button>
            </div>
          </div>
          <div class="modal-body">
            <IdentifyProgressBar class="identify-progress" :total="identifyTotal" :completed="identifyCurrent" :failed="identifyFailedSegments" :stage="identifyStage" />
            <div class="identify-status"><span class="identify-count">{{ identifyCurrent }} / {{ identifyTotal }}</span><span class="identify-phase" role="status">{{ identifyPhase }}</span></div>
            <div v-if="identifyResults.length" class="identify-results" ref="identifyLogRef" role="log" aria-label="Identification results">
              <div v-for="(item, idx) in identifyResults" :key="idx"
                class="identify-result-item" :class="'ir-' + item.status">
                <span class="ir-icon"><AppIcon :name="identifyStatusIcon(item.status)" :size="16" /></span>
                <div class="ir-copy"><span class="ir-name" v-if="item.track_name">{{ item.track_name }}</span><span class="ir-text">{{ item.message || item.status.replace('_', ' ') }}</span></div>
              </div>
            </div>
          </div>
        </div>
      </div>
    </Transition>

    <!-- Index & Sync log modal -->
    <Transition name="modal">
      <div v-if="indexLogOpen" class="modal-overlay" @click.self="indexLogOpen = false; indexRunning = false">
        <div class="modal identify-modal">
          <div class="modal-header">
            <h3>Activity <span class="powered-by">library, sync &amp; plugins</span></h3>
            <button class="icon-btn" title="Close" @click="indexLogOpen = false; indexRunning = false">
              <AppIcon name="close" :size="18" />
            </button>
          </div>
          <div class="modal-body">
            <!-- Active local indexing progress bar -->
            <div v-if="indexRunning && !indexDone" class="log-progress-wrap">
              <div class="log-progress-bar" :style="`width:${indexTotal > 0 ? (indexCurrent / indexTotal * 100) : 0}%`" />
              <span class="log-progress-label">Scanning {{ indexCurrent }}/{{ indexTotal }}</span>
            </div>

            <div class="index-results" ref="indexLogRef">
              <div v-if="pluginStartup" class="log-session">
                <div class="ls-header">
                  <span class="ls-source">Installed plugins</span>
                  <span v-if="pluginStartup === 'loading'" class="ls-badge" role="status"><span class="ls-spinner" />Loading and validating…</span>
                  <span v-else-if="pluginStartup === 'done'" class="ls-badge ls-badge-done" role="status">Ready</span>
                  <span v-else class="ls-badge" role="status">Could not load plugins</span>
                </div>
                <div v-if="pluginStartup === 'loading' && startupPlugin" style="overflow-wrap: anywhere" aria-live="polite">{{ startupPlugin }}</div>
              </div>
              <div v-if="playlistStartup" class="log-session">
                <div class="ls-header">
                  <span class="ls-source">Playlists</span>
                  <span v-if="playlistStartup === 'loading'" class="ls-badge" role="status"><span class="ls-spinner" />{{ playlistLoadingLabel }}…</span>
                  <span v-else-if="playlistStartup === 'done'" class="ls-badge ls-badge-done" role="status">Ready</span>
                  <span v-else class="ls-badge" role="status">Could not load all playlists</span>
                </div>
              </div>
              <div v-if="!indexLog.length && !pluginStartup && !playlistStartup" class="index-empty">No activity yet</div>
              <div v-for="session in [...indexLog].reverse()" :key="session.id" class="log-session" :class="`ls-${session.status} ls-${session.kind}`">
                <!-- Icon + source label -->
                <div class="ls-header">
                  <span class="ls-kind">
                    {{ session.kind === 'local' ? 'Local' : 'Sync' }}
                  </span>
                  <span class="ls-source">
                    <template v-if="session.kind === 'local'">Local library</template>
                    <template v-else>{{ session.device || 'Unknown device' }}</template>
                  </span>
                  <span class="ls-badge" v-if="session.status === 'running'">
                    <span class="ls-spinner" />
                    <template v-if="session.kind === 'sync' && session.currentMessage">{{ session.currentMessage }}</template>
                    <template v-else-if="session.kind === 'sync' && session.filesAdded > 0">{{ session.filesAdded }} files</template>
                    <template v-else>scanning…</template>
                  </span>
                  <span class="ls-badge ls-badge-done" v-else-if="session.status === 'done'">
                    <AppIcon name="done" :size="12" />
                    <template v-if="session.filesAdded > 0">+{{ session.filesAdded }} files</template>
                    <template v-else>up to date</template>
                  </span>
                  <span class="ls-badge ls-badge-err" v-else>
                    <AppIcon name="error" :size="12" />
                    error
                  </span>
                  <span class="ls-time">{{ new Date(session.finishedAt || session.startedAt).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' }) }}</span>
                </div>
                <!-- Error detail -->
                <div v-if="session.status === 'error' && session.errorMsg" class="ls-error-msg">{{ session.errorMsg }}</div>
                <div v-else-if="session.kind === 'sync' && session.status !== 'running' && session.currentMessage" class="ls-current-msg">
                  {{ session.currentMessage }}
                </div>
                <!-- File list -->
                <div v-if="session.files.length" class="ls-files">
                  <div v-for="(f, i) in session.files" :key="i" class="ls-file-item">
                    <span class="ls-file-icon" />{{ f }}
                  </div>
                </div>
              </div>
            </div>
          </div>
        </div>
      </div>
    </Transition>
    <div class="mobile-seek-wrap" :class="{ active: mobileSeekActive }">
      <div
        class="mobile-seek-hit"
        role="slider" :tabindex="nowPlaying && duration > 0 ? 0 : -1" aria-label="Playback position" :aria-disabled="!nowPlaying || duration <= 0" :aria-valuemin="0" :aria-valuemax="duration" :aria-valuenow="currentTime" :aria-valuetext="`${formatTime(currentTime)} of ${formatTime(duration)}`"
        @keydown="seekKeydown"
        @pointerdown="mobileSeekHoldStart"
        @pointermove="mobileSeekHoldMove"
        @pointerup="mobileSeekHoldEnd"
        @pointercancel="mobileSeekHoldEnd"
        @lostpointercapture="mobileSeekHoldEnd"
      >
        <SeekSpectrum :waveform="trackWaveform" :progress="displayProgressPercent" :disabled="!nowPlaying || duration <= 0" />
      </div>
    </div>
    <PlayerBar
      :reduce-motion="reducedMotion"
      :spectrum-levels="spectrumLevels"
      :spectrum-active="appearance.footerSpectrum && spectrumActive"
      :is-liked="nowPlaying?.is_liked ?? false"
      :like-pending="savingFooterPreview || (!!nowPlaying && pendingLikes.has(nowPlaying.id))"
      :can-like-preview="!!footerPreviewAction"
      @toggle-like="toggleFooterLike"
      v-model:is-shuffled="isShuffled"
      v-model:repeat-mode="repeatMode"
      v-model:show-queue-menu="showQueueMenu"
      v-model:show-device-menu="showDeviceMenu"
      :now-playing="nowPlaying"
      :current-track="currentTrack"
      :beat-scale="beatScale"
      :is-playing="isPlaying"
      :current-time="currentTime"
      :duration="duration"
      :display-progress-percent="displayProgressPercent"
      :waveform="trackWaveform"
      :seeking="mobileSeekActive"
      :queue-source="queueSource"
      :queue="displayedQueue.slice(0, 5)"
      :output-devices="outputDevices"
      :remote-output-peer="remoteOutputPeer"
      :current-device="currentDevice"
      :current-sample-rate="currentSampleRate"
      :remote-output-devices="remoteOutputDevices"
      :device-menu-error="deviceMenuError"
      :volume="volume"
      :native-sample-rate-label="nativeSampleRateLabel()"
      :peer-label="peerLabel"
      :is-remote-output-peer="isRemoteOutputPeer"
      @open-detail="showDetail = true"
      @open-artist="openPlayerArtist"
      @play-prev="playPrev"
      @play-next="playNext"
      @toggle-play="togglePlay"
      @seek="seek"
      @seek-start="mobileSeekHoldStart"
      @seek-move="mobileSeekHoldMove"
      @seek-end="mobileSeekHoldEnd"
      @toggle-queue-menu="toggleQueueMenu"
      @toggle-device-menu="toggleDeviceMenu"
      @open-playback-settings="openSettings('playback')"
      @jump-to-queue-item="jumpToQueueItem"
      @pick-local-device="pickLocalDevice"
      @pick-local-sample-rate="pickLocalSampleRate"
      @pick-remote-device="pickRemoteDevice"
      @set-volume="applyVolume"
      @toggle-mute="toggleMute"
    >
      <template #video-background><div v-if="canShowPlaybackVideo" ref="footerVideoTarget" class="footer-video-background" aria-hidden="true" /></template>
      <template #plugin-status>
        <PluginPanel v-for="widget in pluginWidgets.filter(w => w.slot === 'player.status')" :key="widget.key" class="player-plugin-status" :plugin-id="widget.pluginId" :view-id="widget.id" />
        <PluginStatus v-for="{ manifest, progress } in pluginDownloads" :key="manifest.id" :manifest="manifest" :node="{ type: 'status', label: `${manifest.name} downloads`, tone: 'active', children: [{ type: 'results' }] }">
          <PluginTree :node="{ type: 'results', items: [{ id: manifest.id, title: progress.title, progress: progress.percent }] }" :fields="{}" :busy="false" />
        </PluginStatus>
      </template>
      <template #plugin-actions><PluginPanel v-for="widget in pluginWidgets.filter(w => w.slot === 'player.actions')" :key="widget.key" :plugin-id="widget.pluginId" :view-id="widget.id" /></template>
    </PlayerBar>
    <Teleport v-if="canShowPlaybackVideo && nativePlaybackSourceId && playbackVideoTarget" :to="playbackVideoTarget">
      <PlaybackVideo ref="playbackVideo" :key="nativePlaybackSourceId" :source-id="nativePlaybackSourceId" @audio-only="unavailableVideoSource = $event" />
    </Teleport>
  </div>

  <!-- Player detail overlay — teleported to body to escape footer stacking context -->
  <Teleport to="body">
    <Transition name="detail">
      <div v-if="showDetail && nowPlaying" class="player-detail" :class="{ 'video-detail': canShowPlaybackVideo }" @click.self="dismissPlayerDetailBackdrop">
          <div v-if="!canShowPlaybackVideo" class="detail-backdrop" aria-hidden="true">
            <CoverImage class="detail-backdrop-image" :src="currentCoverUrl" :placeholder="currentTrack.colors" />
            <div class="detail-backdrop-wash" :style="detailBackdropWashStyle" />
          </div>
          <div class="detail-sheet"
            :class="{ 'has-video': canShowPlaybackVideo, 'show-video-controls': detailVideoControls || detailVideoMouseHover, 'video-keyboard-controls': detailVideoKeyboard }"
            @contextmenu="openDetailTrackMenu"
            @pointermove="moveDetailVideoPointer"
            @pointerleave="detailVideoMouseHover = false"
            @pointerdown="detailVideoKeyboard = false"
            @keydown="detailVideoKeyboard = true"
            @pointerdown.self="startDetailSwipe"
            @pointerup="endDetailSwipe"
            @lostpointercapture="detailSwipeStart = null"
            @wheel.self.passive="wheelDetailSwipe"
          >
            <div v-if="canShowPlaybackVideo" ref="detailVideoTarget" class="detail-video-background" aria-hidden="true" />
            <!-- drag handle -->
            <button v-if="canShowPlaybackVideo" type="button" class="icon-btn detail-video-close" aria-label="Close Now Playing" @click="showDetail = false">
              <AppIcon name="close" :size="22" />
            </button>
            <div v-else class="detail-handle" @click="showDetail = false" />
            <!-- cover 3D card -->
            <div v-if="!canShowPlaybackVideo" class="detail-cover-wrap"
              :style="{
                transform: `scale(${beatScale})`,
                transformOrigin: 'center center',
                willChange: 'transform',
              }"
              @mousemove="onCardMouseMove"
              @mouseenter="onCardMouseEnter"
              @mouseleave="onCardMouseLeave"
              @mousedown="onCardMouseDown"
              @mouseup="onCardMouseUp"
              @touchstart.passive="onCardTouchStart"
              @touchmove.prevent="onCardTouchMove"
              @touchend="onCardTouchEnd"
            >
              <div class="detail-aura-field" :style="detailAuraStyle" aria-hidden="true" />
              <div class="detail-art-stage">
                <WebGLAlbumRenderer
                  :cover-url="coverUrl(nowPlaying.cover_hash, 'medium')"
                  v-if="appearance.album3d && !reducedMotion"
                  :colors="currentTrack.colors"
                  :rarity-color="currentRarityColor"
                  :beat-scale="beatScale"
                  :is-playing="isPlaying"
                  :tilt-x="cardRotX"
                  :tilt-y="cardRotY"
                  :offset-x="cardTX"
                  :offset-y="cardTY"
                  :dragging="cardDragging"
                />
                <CoverImage v-else class="detail-static-cover" :src="currentCoverUrl" :placeholder="currentTrack.colors" />
                <div v-if="!reducedMotion" class="detail-spectrum-ring" :class="{ playing: isPlaying }" :style="detailSpectrumStyle" aria-hidden="true">
                  <div
                    v-for="segment in spectrumSegments"
                    :key="segment.index"
                    class="detail-spectrum-spoke"
                    :style="spectrumSpokeStyle(segment)"
                  >
                    <span class="detail-spectrum-bar" :style="spectrumBarStyle(segment)" />
                  </div>
                </div>
              </div>
            </div>
            <!-- track info -->
            <div class="detail-info">
              <div class="detail-track-name">
                <span class="marquee-text">{{ currentTrack.title }}&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;{{ currentTrack.title }}</span>
              </div>
              <div class="detail-track-artist">
                <ArtistLink :artist="nowPlaying.artist" @open="openPlayerArtist">
                  <span class="marquee-text">{{ currentTrack.artist }}&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;{{ currentTrack.artist }}</span>
                </ArtistLink>
              </div>
              <button class="icon-btn" :class="{ green: nowPlaying.is_liked }" @click.stop="toggleLike(nowPlaying!)" style="margin-left:auto;">
                <AppIcon name="liked" v-if="nowPlaying.is_liked" :size="22" />
                <AppIcon name="like" v-else :size="22" />
              </button>
            </div>
            <!-- seek -->
            <div class="detail-seek-wrap">
              <div class="detail-bar"
                role="slider" :tabindex="nowPlaying && duration > 0 ? 0 : -1" aria-label="Playback position" :aria-disabled="!nowPlaying || duration <= 0" :aria-valuemin="0" :aria-valuemax="duration" :aria-valuenow="currentTime" :aria-valuetext="`${formatTime(currentTime)} of ${formatTime(duration)}`"
                @keydown="seekKeydown"
                @pointerdown="mobileSeekHoldStart"
                @pointermove="mobileSeekHoldMove"
                @pointerup="mobileSeekHoldEnd"
                @pointercancel="mobileSeekHoldEnd"
                @lostpointercapture="mobileSeekHoldEnd"
              >
                <SeekSpectrum :waveform="trackWaveform" :progress="displayProgressPercent" :disabled="!nowPlaying || duration <= 0" />
              </div>
              <div class="detail-time-row">
                <span>{{ formatTime(currentTime) }}</span>
                <span>{{ formatTime(duration) }}</span>
              </div>
            </div>
            <!-- controls -->
            <div class="detail-controls">
              <button class="icon-btn" :class="{ green: isShuffled }" @click="isShuffled = !isShuffled">
                <AppIcon name="shuffle" :size="20" />
              </button>
              <button class="icon-btn" @click="playPrev">
                <AppIcon name="previous" :size="32" />
              </button>
              <button class="detail-play-btn" @click="togglePlay">
                <AppIcon name="play" v-if="!isPlaying" :size="28" />
                <AppIcon name="pause" v-else :size="28" />
              </button>
              <button class="icon-btn" @click="playNext">
                <AppIcon name="next" :size="32" />
              </button>
              <button class="icon-btn" :class="{ green: repeatMode > 0 }" @click="repeatMode = (repeatMode + 1) % 3">
                <AppIcon name="repeat" v-if="repeatMode < 2" :size="20" />
                <AppIcon name="repeat-one" v-else :size="20" />
              </button>
            </div>
            <section class="detail-queue" :class="{ 'queue-reduced-motion': reducedMotion, 'queue-open': detailQueueOpen }">
              <button type="button" class="detail-queue-toggle" :class="{ 'has-next': detailQueueNext, 'queue-dragging': detailQueueDrag?.to === 0 }"
                :aria-expanded="detailQueueOpen" aria-controls="detail-queue-panel"
                @pointerdown.capture="suppressDetailQueueToggle = false" @click="toggleDetailQueue">
                <span :key="detailQueueNext?.id ?? 'empty'" class="detail-queue-summary-content" :class="{ 'queue-next-animate': !reducedMotion && !detailQueueDrag }">
                  <CoverImage v-if="detailQueueNext" class="detail-queue-cover detail-queue-preview" :src="coverUrl(detailQueueNext.cover_hash, 'small')" :placeholder="placeholderCoverColors(detailQueueNext.file_hash)" />
                  <AppIcon v-else name="queue" :size="20" />
                  <span class="detail-queue-meta">
                    <span>{{ detailQueueNext ? 'Up next' : 'Queue' }}</span>
                    <strong v-if="detailQueueNext">{{ detailQueueNext.title || detailQueueNext.path }}</strong>
                  </span>
                </span>
                <span class="detail-queue-arrow" :class="{ 'can-drag': detailQueueRows.length }" @pointerdown="startDetailQueueDrag($event, 0)" @contextmenu.stop.prevent>
                  <AppIcon name="dropdown" class="detail-queue-chevron" :size="18" />
                </span>
              </button>
              <div id="detail-queue-panel" class="detail-queue-panel" :inert="!detailQueueOpen">
                <div class="detail-queue-panel-inner">
                  <ol v-if="detailQueueRows.length" class="detail-queue-list" aria-label="Upcoming tracks" @scroll.passive="onDetailQueueScroll">
                    <li v-for="(track, offset) in detailQueueRows" :key="offset" class="detail-queue-row" :data-queue-index="offset + 1"
                      :class="{ 'queue-dragging': detailQueueDrag?.to === offset + 1 }">
                      <button type="button" class="detail-queue-track" @click="jumpToQueueItem(offset + 1)">
                        <span :key="track.id" class="detail-queue-track-content">
                          <CoverImage class="detail-queue-cover" :src="coverUrl(track.cover_hash, 'small')" :placeholder="placeholderCoverColors(track.file_hash)" />
                          <span class="detail-queue-meta">
                            <strong>{{ track.title || track.path }}</strong>
                            <span>{{ track.artist || 'Unknown artist' }}</span>
                          </span>
                          <span class="detail-queue-duration">{{ formatDuration(track.duration_secs) }}</span>
                        </span>
                      </button>
                      <button type="button" class="detail-queue-grip" :aria-label="`Reorder ${track.title || track.path}`"
                        @pointerdown="startDetailQueueDrag($event, offset + 1)" @contextmenu.stop.prevent
                        @keydown.up.stop.prevent="moveDetailQueueItem(offset + 1, offset)" @keydown.down.stop.prevent="moveDetailQueueItem(offset + 1, offset + 2)">
                        <AppIcon name="reorder" :size="20" />
                      </button>
                    </li>
                  </ol>
                  <p v-else-if="!displayedQueue.length" class="detail-queue-empty">Queue is empty</p>
                </div>
              </div>
            </section>
          </div>
      </div>
    </Transition>
  </Teleport>
</template>

<style scoped>
.detail-static-cover { position: absolute; inset: 15%; border-radius: 14px; box-shadow: 0 20px 50px color-mix(in srgb, var(--color-shadow) 40%, transparent); }
.detail-track-popups { position: relative; z-index: 1001; }
.page-title-input { width: 100%; min-width: 0; padding: 0; border: 0; border-radius: 4px; background: transparent; color: inherit; font: inherit; letter-spacing: inherit; }
.page-title-input:focus-visible { outline: 2px solid var(--color-accent); outline-offset: -2px; }

/* ── Layout ── */
.footer-video-background { position: absolute; inset: 0; z-index: -1; overflow: hidden; pointer-events: none; }
.footer-video-background :deep(:is(video, canvas)) { width: 100%; height: 100%; max-height: none; object-fit: cover; opacity: 0.22; }
.footer-video-background :deep(p) { display: none; }
.detail-video-background { position: absolute; inset: 0; z-index: -1; overflow: hidden; border-radius: inherit; pointer-events: none; }
.detail-video-background :deep(:is(video, canvas)) { width: 100%; height: 100%; max-height: none; object-fit: contain; background: transparent; }
.detail-video-background :deep(p) { display: none; }
.player-detail.video-detail { background: #000; backdrop-filter: none; }
.detail-sheet.has-video {
  height: 100dvh;
  box-sizing: border-box;
  padding-top: max(var(--space-3), env(safe-area-inset-top));
  max-height: none;
  max-width: none;
  border: none;
  border-radius: 0;
  background: #000;
  backdrop-filter: none;
  color: #fff;
  touch-action: none;
  display: grid;
  grid-template-columns: minmax(0, 1fr);
  grid-template-rows: 1fr auto auto auto;
  row-gap: var(--space-2);
  padding-bottom: calc(var(--space-3) + env(safe-area-inset-bottom));
}
.has-video .detail-video-close {
  display: grid;
  place-items: center;
  width: 44px;
  height: 44px;
  padding: 0;
  line-height: 1;
  position: absolute;
  z-index: 1;
  top: max(var(--space-3), env(safe-area-inset-top));
  right: max(var(--space-3), env(safe-area-inset-right));
  color: #fff;
  background: rgb(0 0 0 / 55%);
}
.has-video :is(.detail-info, .detail-seek-wrap, .detail-controls) {
  grid-column: 1;
  justify-self: center;
  width: min(100%, 360px);
  min-width: 0;
}
.has-video .detail-info { grid-row: 2; margin-top: auto; }
.has-video .detail-seek-wrap { grid-row: 3; }
.has-video .detail-controls {
  grid-row: 4;
  justify-content: center;
  gap: clamp(0px, 2vw, 8px);
}
.has-video .detail-seek-wrap { gap: var(--space-1); }
.has-video .detail-video-background::after {
  content: '';
  position: absolute;
  inset: 0;
  background: linear-gradient(transparent 20%, rgb(0 0 0 / 85%));
}
.has-video :is(.detail-info, .detail-seek-wrap, .detail-controls),
.has-video .detail-video-background::after {
  opacity: 0;
  transition: opacity 180ms ease;
}
.has-video :is(.detail-info, .detail-seek-wrap, .detail-controls) { pointer-events: none; }
.has-video:is(.video-keyboard-controls:has(:focus-visible), .show-video-controls) :is(.detail-info, .detail-seek-wrap, .detail-controls) { opacity: 1; pointer-events: auto; }
.has-video:is(.video-keyboard-controls:has(:focus-visible), .show-video-controls) .detail-video-background::after { opacity: 1; }
@media (any-hover: hover) {
  .has-video :is(.detail-info, .detail-seek-wrap, .detail-controls) { pointer-events: auto; }
}
.app {
  display: grid;
  grid-template-columns: 220px minmax(0, 1fr);
  grid-template-rows: 1fr 90px;
  height: 100vh;
  color: var(--color-text);
  background: var(--color-bg);
}

.brand {
  display: flex;
  align-items: center;
  gap: var(--space-3);
  padding: 0 var(--space-3);
  margin-bottom: var(--space-4);
  cursor: pointer;
}
.brand-name { font-size: 20px; font-weight: 800; letter-spacing: -0.5px; }

.discovery-header {
  align-items: flex-end;
}
.discovery-toolbar {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  gap: var(--space-3);
  flex-wrap: wrap;
}
.discovery-summary {
  margin: 0 0 var(--space-5);
}
.discovery-empty {
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: var(--space-2);
  padding: var(--space-3) 0 var(--space-6);
}
.discovery-list { display: flex; flex-direction: column; gap: 0; }
.discovery-row {
  align-items: flex-start;
  cursor: default;
  padding-top: var(--space-3);
  padding-bottom: var(--space-3);
}
.peer-icon {
  display: flex;
  align-items: center;
  justify-content: center;
  color: var(--color-text);
  font-size: 18px;
}
.discovery-info {
  gap: var(--space-1);
}
.peer-playback-icon {
  width: 14px;
  height: 14px;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  flex-shrink: 0;
}
.discovery-status-pill {
  display: inline-flex;
  align-items: center;
  gap: var(--space-2);
  padding: var(--space-half) var(--space-2);
  border-radius: 999px;
  font-size: var(--fs-badge);
  font-weight: 700;
  background: color-mix(in srgb, var(--color-text) 8%, transparent);
  color: var(--color-text);
  flex-shrink: 0;
}
.discovery-status-pill.peer-status-playing { background: color-mix(in srgb, var(--color-accent) 16%, transparent); color: var(--color-accent-text); }
.discovery-status-pill.peer-status-paused { background: color-mix(in srgb, var(--color-warning) 16%, transparent); color: var(--color-warning); }
.discovery-status-pill.peer-status-stopped,
.discovery-status-pill.peer-status-ended,
.discovery-status-pill.peer-status-idle { background: color-mix(in srgb, var(--color-text) 6%, transparent); color: var(--color-text-muted); }
.discovery-meta {
  white-space: normal;
}
.discovery-sync-block {
  display: flex;
  flex-direction: column;
  gap: var(--space-1);
  margin-top: var(--space-half);
  max-width: 420px;
}
.sync-status-row {
  display: flex;
  align-items: center;
  gap: var(--space-3);
  min-width: 0;
}
.discovery-output-pill {
  flex-shrink: 0;
}

.sync-toggle {
  display: flex; align-items: center; gap: var(--space-2);
  padding: var(--space-1) var(--space-3); border-radius: 20px; border: 1px solid var(--color-border-strong);
  background: transparent; color: var(--color-text-muted); font-size: var(--fs-control); font-weight: 600;
  cursor: pointer; transition: all 0.15s;
}
.sync-toggle:hover { border-color: var(--color-text); color: var(--color-text); }
.sync-toggle.active { background: var(--color-accent); border-color: var(--color-accent); color: var(--color-on-accent); }

.settings-error { color: var(--color-danger-text); font-size: var(--fs-body-sm); }

/* ── Duplicates view ── */
.dedup-toolbar {
  display: flex; gap: var(--space-2); align-items: center; flex-wrap: wrap;
}
.dedup-filter-btn {
  padding: var(--space-1) var(--space-3); border-radius: 20px; border: 1px solid var(--color-surface-hover);
  background: transparent; color: var(--color-text-muted); cursor: pointer;
  font-size: var(--fs-body-sm); transition: background 0.12s, color 0.12s, border-color 0.12s;
}
.dedup-filter-btn:hover { border-color: var(--color-border-strong); color: var(--color-text); }
.dedup-filter-btn.active { background: var(--color-accent); color: var(--color-on-accent); border-color: var(--color-accent); }
.dedup-rescan-btn {
  display: flex; align-items: center; gap: var(--space-2);
  padding: var(--space-1) var(--space-4); font-size: var(--fs-body-sm);
}
.dedup-summary {
  margin: var(--space-3) 0 var(--space-5); color: var(--color-text-muted); font-size: var(--fs-body-sm);
}
.dedup-clean-copy {
  display: flex; align-items: center; gap: var(--space-2); color: var(--color-text-muted);
}
.dedup-error { margin-top: var(--space-4); }
.dedup-group {
  margin-bottom: var(--space-5); border: 1px solid var(--color-border); border-radius: 8px; overflow: hidden;
}
.dedup-group-header {
  padding: var(--space-3) var(--space-4) var(--space-2); background: var(--color-card);
  display: flex; align-items: flex-start; gap: var(--space-3); flex-wrap: wrap;
}
.dedup-group-title {
  font-size: var(--fs-body-sm); color: var(--color-text); font-weight: 600;
  display: flex; align-items: center; gap: var(--space-2);
}
.dedup-track-count {
  font-size: 11px; color: var(--color-text-muted); font-weight: 400;
}
.dedup-reasons {
  display: flex; gap: var(--space-2); flex-wrap: wrap; margin-left: auto;
}
.dedup-reason-tag {
  padding: var(--space-half) var(--space-2); border-radius: 10px; background: var(--color-surface);
  font-size: 10px; color: var(--color-text-faint); font-family: monospace;
}
.dedup-group-tracks { padding: var(--space-1) 0; }
.dedup-track-row {
  cursor: pointer;
}
.dedup-track-row.dedup-keep {
  background: color-mix(in srgb, var(--color-accent) 8%, transparent);
}
.dedup-track-row.dedup-remove {
  opacity: 0.55;
}
.dedup-track-meta {
  display: flex; gap: var(--space-3); font-size: 11px; color: var(--color-text-faint); margin-top: var(--space-half);
  flex-wrap: wrap;
}
.dedup-edited-tag {
  background: color-mix(in srgb, var(--color-accent) 15%, transparent); color: var(--color-accent); padding: var(--space-half) var(--space-2); border-radius: 4px;
  font-size: 10px;
}
.dedup-already-marked {
  outline: 1px solid color-mix(in srgb, var(--color-warning) 20%, transparent);
  background: color-mix(in srgb, var(--color-warning) 5%, transparent);
}
.dedup-flagged-tag {
  background: color-mix(in srgb, var(--color-warning) 15%, transparent); color: var(--color-warning); padding: var(--space-half) var(--space-2); border-radius: 4px;
  font-size: 10px;
}
.dedup-keep-badge {
  background: var(--color-accent); color: var(--color-on-accent); font-size: 10px; font-weight: 700;
  padding: var(--space-half) var(--space-2); border-radius: 4px; margin-left: var(--space-2);
}
.dedup-remove-badge {
  background: color-mix(in srgb, var(--color-danger) 13%, transparent); color: var(--color-danger-text); font-size: 10px;
  padding: var(--space-half) var(--space-2); border-radius: 4px; margin-left: var(--space-2);
}
.dedup-keep-radio {
  flex-shrink: 0; display: flex; align-items: center; justify-content: center;
  width: 24px; margin-left: var(--space-1);
}
.dedup-radio-dot {
  width: 14px; height: 14px; border-radius: 50%; border: 2px solid var(--color-border-strong);
  transition: border-color 0.12s, background 0.12s;
}
.dedup-radio-dot.active {
  border-color: var(--color-accent); background: var(--color-accent);
}
.dedup-actions {
  margin-top: var(--space-6); margin-bottom: var(--space-3); display: flex; justify-content: flex-end;
}

.sync-now-btn {
  flex-shrink: 0; width: 40px; height: 40px; border-radius: 50%;
  background: var(--color-surface); border: none; color: var(--color-text-muted);
  display: flex; align-items: center; justify-content: center;
  cursor: pointer; transition: background 0.15s, color 0.15s;
}
.sync-now-btn:hover:not(:disabled) { background: var(--color-accent); color: var(--color-on-accent); }
.sync-now-btn:disabled { opacity: 0.4; cursor: default; }
.discovery-sync-btn { margin-left: var(--space-3); }

.sync-bar-wrap {
  position: relative;
  height: 8px;
  background: var(--color-surface);
  border-radius: 4px;
  overflow: hidden;
  margin-top: var(--space-half);
}
.sync-bar {
  height: 5px;
  background: color-mix(in srgb, var(--color-accent) 92%, transparent);
  border-radius: 4px 4px 2px 2px;
  transition: width 0.22s linear;
}
.sync-bar-overall {
  position: absolute;
  left: 0;
  bottom: 0;
  height: 2px;
  background: color-mix(in srgb, var(--color-text) 32%, transparent);
  border-radius: 0 0 4px 4px;
  transition: width 0.3s ease;
}
.sync-status {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: var(--fs-powered-by);
  color: var(--color-text-muted);
}
.sync-count {
  flex-shrink: 0;
  font-size: var(--fs-powered-by);
  color: var(--color-text-faint);
  font-variant-numeric: tabular-nums;
}
.sync-done { color: var(--color-accent); }
.sync-error { color: var(--color-danger-text); }

/* ── Main area ── */
.main {
  grid-row: 1 / 2;
  display: flex;
  flex-direction: column;
  min-width: 0;
  min-height: 0;
  overflow: hidden;
  background: linear-gradient(180deg, var(--color-hero) 0%, color-mix(in oklab, var(--color-hero) 33%, var(--color-bg-elevated)) 30%, var(--color-bg-elevated) 58%);
}


.user-menu-wrapper { position: relative; }
.user-btn {
  display: flex; align-items: center; gap: var(--space-2);
  background: color-mix(in srgb, var(--color-shadow) 50%, transparent);
  border: none; color: var(--color-text);
  padding: var(--space-1) var(--space-3) var(--space-1) var(--space-1);
  border-radius: 20px;
  cursor: pointer; font-size: 13px; font-weight: 700;
}
.user-btn:hover { background: color-mix(in srgb, var(--color-shadow) 80%, transparent); }
.avatar {
  width: 28px; height: 28px; border-radius: 50%;
  background: var(--color-border-strong);
  display: flex; align-items: center; justify-content: center;
  font-size: 13px; font-weight: 700; text-transform: uppercase;
}

.dropdown a {
  display: flex; align-items: center; justify-content: space-between;
  padding: var(--space-3) var(--space-4);
  color: var(--color-text); text-decoration: none; font-size: 14px; cursor: pointer;
}
.dropdown a:hover { background: var(--color-surface-hover); }
.dropdown-sep { height: 1px; background: var(--color-surface-hover); margin: var(--space-1) 0; }

/* ── Content ── */
.content {
  flex: 1; overflow-y: scroll;
  scrollbar-gutter: stable;
  padding: 0 var(--page-padding) var(--section-gap);
}
.content::-webkit-scrollbar { width: 8px; }
.content::-webkit-scrollbar-thumb { background: var(--color-border-strong); border-radius: 4px; }
.content::-webkit-scrollbar-track { background: transparent; }

section { margin-bottom: var(--section-gap); }
/* Footer status panels are controls, not vertically spaced page sections. */
.player-plugin-status { margin: 0; padding: 0; align-self: center; }
.mobile-plugin-status { display: none; }
section h2 { font-size: var(--fs-h2); font-weight: 800; margin-bottom: var(--space-4); }

.section-head {
  display: flex; align-items: center; justify-content: space-between; flex-wrap: wrap; gap: var(--space-3);
  margin-bottom: var(--space-4);
}
.section-head h2 { margin-bottom: 0; }
.section-actions { display: flex; align-items: center; justify-content: flex-end; flex-wrap: wrap; gap: var(--control-gap); }
.history-list {
  display: flex; flex-direction: column; gap: var(--space-half);
}
.show-all {
  font-size: var(--fs-section-link); font-weight: 700;
  text-transform: uppercase; letter-spacing: .08em;
  color: var(--color-text-muted); text-decoration: none;
}
.show-all:hover { color: var(--color-text); text-decoration: underline; }

.grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(150px, 100%), 1fr));
  gap: var(--space-4);
}
.card-list {
  width: 100%;
  display: flex;
  overflow-x: auto;
  scrollbar-width: none;
  gap: var(--space-4);
}

.card {
  background: var(--color-card); border-radius: 6px; padding: var(--panel-padding);
  cursor: pointer; transition: background .18s; position: relative;
  width: 150px;
  flex-shrink: 0;
}
.card:hover { background: var(--color-card-hover) !important; }
.card.rarity-tint { background: var(--rarity-tint); }
.card:hover .hover-play { opacity: 1; transform: translateY(0); }

.recent-onboarding-list {
  align-items: flex-start;
  min-height: 236px;
}
.onboarding-music-card {
  border: 0;
  color: inherit;
  font: inherit;
  text-align: left;
}
.onboarding-music-card:focus-visible {
  outline: 2px solid var(--color-accent);
  outline-offset: -2px;
}
.onboarding-action-cover {
  display: grid;
  place-items: center;
  box-shadow: inset 0 1px 0 color-mix(in srgb, var(--color-text) 14%, transparent);
}
.onboarding-sync-cover {
  background: linear-gradient(145deg, #36c9b4, #176c7c 58%, #222449);
}
.onboarding-upload-cover {
  background: linear-gradient(145deg, #9b6be7, #5a3b9c 56%, #26233f);
}
.onboarding-action-cover > svg {
  width: 56px;
  height: 56px;
  color: rgba(255, 255, 255, 0.94);
  filter: drop-shadow(0 8px 12px color-mix(in srgb, var(--color-shadow) 24%, transparent));
}
.onboarding-card-go {
  color: var(--color-on-accent);
  font-size: 22px;
  font-weight: 800;
}
.recent-onboarding-guide {
  position: relative;
  width: 190px;
  height: 236px;
  flex: 0 0 190px;
  pointer-events: none;
}
.recent-onboarding-zippy {
  position: absolute;
  left: -54px;
  bottom: -42px;
  width: 230px;
  max-width: none;
  filter: drop-shadow(0 18px 24px color-mix(in srgb, var(--color-shadow) 30%, transparent));
  transform-origin: center bottom;
  animation:
    recent-zippy-enter 650ms cubic-bezier(.18, .86, .28, 1.16) both,
    recent-zippy-float 3.6s ease-in-out 650ms infinite;
}
@keyframes recent-zippy-enter {
  from { opacity: 0; transform: translate3d(34px, 24px, 0) rotate(3deg) scale(0.92); }
  to { opacity: 1; transform: translate3d(0, 0, 0) rotate(0) scale(1); }
}
@keyframes recent-zippy-float {
  0%, 100% { transform: translateY(0) rotate(0); }
  50% { transform: translateY(-5px) rotate(-0.7deg); }
}
@media (prefers-reduced-motion: reduce) {
  .recent-onboarding-zippy {
    animation: none;
  }
}
@media (max-width: 620px) {
  .recent-onboarding-list {
    flex-wrap: wrap;
    overflow-x: visible;
  }
  .onboarding-music-card {
    width: calc((100% - 16px) / 2);
    min-width: 0;
  }
  .recent-onboarding-guide {
    width: 100%;
    height: 250px;
    flex: 0 0 100%;
  }
  .recent-onboarding-zippy {
    right: 4%;
    bottom: -38px;
    left: auto;
  }
}

.cover {
  width: 100%; aspect-ratio: 1;
  border-radius: 4px; margin-bottom: var(--space-4);
  position: relative; overflow: hidden;
}

.hover-play {
  position: absolute; bottom: 8px; right: 8px;
  opacity: 0; transform: translateY(6px);
  transition: opacity .2s, transform .2s;
}
.green-circle {
  width: 42px; height: 42px; border-radius: 50%;
  background: var(--color-accent); border: none;
  color: var(--color-on-accent);
  display: flex; align-items: center; justify-content: center;
  cursor: pointer;
  box-shadow: 0 8px 24px color-mix(in srgb, var(--color-shadow) 50%, transparent);
  transition: transform .1s, background .1s;
}
.green-circle:hover { transform: scale(1.06); background: var(--color-accent-hover); }

.card-title {
  font-size: var(--fs-card-title); font-weight: 700;
  white-space: nowrap; overflow: hidden; text-overflow: ellipsis;
  margin-bottom: var(--space-1);
}
.card-artist {
  font-size: var(--fs-card-meta); color: var(--color-text-muted);
  white-space: nowrap; overflow: hidden; text-overflow: ellipsis;
}

.icon-btn {
  background: none; border: none;
  color: var(--color-text-muted); cursor: pointer; padding: var(--space-1);
  min-width: 40px; min-height: 40px; flex-shrink: 0;
  display: flex; align-items: center; justify-content: center;
  position: relative; border-radius: 4px;
  transition: color .1s;
}
.icon-btn:hover { color: var(--color-text); }
.icon-btn.green { color: var(--color-accent); }
.success-icon { color: var(--color-accent); }
.pinned-cover-icon { display: inline-flex; color: color-mix(in srgb, var(--color-text) 88%, transparent); }
.pinned-cover-badge {
  position: absolute;
  top: 8px;
  left: 8px;
  padding: 5px;
  border-radius: var(--radius-pill);
  background: rgb(0 0 0 / 75%);
  color: white;
  pointer-events: none;
}
.icon-btn.green:hover { color: var(--color-accent-hover); }
.icon-btn.dot::after {
  content: '';
  position: absolute; bottom: -3px; left: 50%;
  transform: translateX(-50%);
  width: 4px; height: 4px; border-radius: 50%;
  background: var(--color-accent);
}

/* ── Library view ── */
.library-header {
  display: flex; align-items: center; justify-content: space-between; flex-wrap: wrap;
  margin-bottom: var(--space-4); gap: var(--space-4);
}
.library-header.page-toolbar { justify-content: flex-end; }
.add-songs-list { max-height: 50vh; overflow-y: auto; margin-top: var(--space-3); }
.add-songs-row { display: flex; align-items: center; gap: var(--space-3); padding: var(--space-2) 0; min-height: 44px; cursor: pointer; }
.add-songs-row .track-title { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.library-page-controls {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-3);
  margin: 0 0 var(--space-3);
  color: var(--color-text-muted);
  font-size: 13px;
}
.library-page-controls > div { display: flex; gap: var(--space-2); }
.library-page-controls button { gap: var(--space-2); }
.library-page-controls-bottom { margin: var(--space-5) 0 0; justify-content: center; }
.library-load-more { display: flex; justify-content: center; padding: var(--space-5) 0; }
.library-search {
  background: var(--color-surface); border: none; border-radius: 4px;
  color: var(--color-text); font-size: var(--fs-input); padding: var(--space-2) var(--space-3);
  width: 220px; outline: none;
}
.library-search::placeholder { color: var(--color-text-faint); }
.library-search:focus { outline: 1px solid var(--color-border-strong); }
.header-search .header-search-input { box-sizing: border-box; width: clamp(220px, 48cqi, 420px); height: 40px; }
.header-search-toggle { display: none; width: 40px; padding: 0; align-items: center; justify-content: center; }
@container topbar (width < 480px) {
  .header-search:not(.is-expanded) .header-search-input { display: none; }
  .header-search:not(.is-expanded) .header-search-toggle { display: inline-flex; }
  .header-search.is-expanded, .header-search.is-expanded .header-search-input { width: 100%; }
}
.search-current-query { display: flex; align-items: center; justify-content: space-between; gap: var(--control-gap); margin-bottom: var(--space-2); color: var(--color-text-muted); }
.search-current-query span { min-width: 0; overflow-wrap: anywhere; }
.search-current-query strong { color: var(--color-text); }
.library-empty {
  color: var(--color-text-muted); font-size: var(--fs-empty); padding: var(--space-8) 0;
}
.search-source-tabs {
  display: flex;
  flex-wrap: wrap;
  gap: var(--control-gap);
  padding-block: var(--space-2);
  margin-bottom: var(--space-4);
}
.search-source-tabs .control-button[aria-selected='true'] {
  background: var(--color-accent);
  border-color: var(--color-accent);
  color: var(--color-on-accent);
}

.search-empty-copy {
  color: var(--color-text-muted);
  font-size: var(--fs-body-md);
  margin: 0 0 var(--space-4);
}
.search-section-head {
  margin-top: var(--space-2);
}
.search-inline-empty {
  padding: var(--space-4) 0 var(--space-5);
}
.search-summary {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-4);
  margin: 0 0 var(--space-4);
  color: var(--color-text-muted);
  font-size: var(--fs-body-md);
}
.search-summary strong {
  color: var(--color-text);
  font-weight: 700;
}
.text-action-btn { font-size: var(--fs-button); font-weight: 600; }
.control-button.playlist-action {
  display: inline-flex; align-items: center; justify-content: center; gap: var(--space-2);
  min-height: 40px; white-space: nowrap;
}

.history-time {
  font-size: var(--fs-body-sm);
  color: var(--color-text-muted);
  white-space: nowrap;
}
.smart-track-count {
  font-size: var(--fs-body-sm);
  color: var(--color-text-muted);
}
.smart-empty-values {
  color: var(--color-text-faint);
  font-size: var(--fs-body-sm);
}
.device-emoji {
  font-size: calc(var(--fs-peer-title) + 2px);
  line-height: 1;
}
.discovery-caption {
  color: var(--color-text-muted);
  font-size: var(--fs-body-sm);
}
.discovery-help-text {
  font-size: var(--fs-body-sm);
  color: var(--color-text-faint);
}
/* Playlist menu */
.playlist-menu {
  position: fixed; z-index: 1001;
  background: var(--color-surface); border: 1px solid var(--color-surface-hover); border-radius: 8px;
  min-width: 180px; max-width: 240px;
  box-shadow: 0 8px 24px color-mix(in srgb, var(--color-shadow) 50%, transparent);
  overflow: hidden;
  -webkit-user-select: none;
  user-select: none;
  -webkit-touch-callout: none;
}
.responsive-popup-desktop.playlist-menu,
.responsive-popup-mobile-panel.playlist-menu {
  right: auto;
  padding: 0;
  min-width: 180px;
  max-width: 240px;
  z-index: 1001;
}
.responsive-popup-mobile-panel.playlist-menu {
  max-width: calc(100vw - 24px);
}
.dedup-confirm-popup .modal-header {
  padding: var(--space-4) var(--space-4) var(--space-2);
}
.dedup-confirm-popup .modal-header h3 {
  color: var(--color-text);
}
.dedup-confirm-popup .modal-body {
  padding: var(--space-2) var(--space-4) var(--space-1);
}
.playlist-menu-header {
  font-size: var(--fs-eyebrow); font-weight: 700; text-transform: uppercase;
  letter-spacing: .06em; color: var(--color-text-muted);
  padding: var(--space-3) var(--space-4) var(--space-2);
  border-bottom: 1px solid var(--color-surface-hover);
  -webkit-user-select: none;
  user-select: none;
  -webkit-touch-callout: none;
}
.playlist-menu-empty {
  font-size: var(--fs-body-sm); color: var(--color-text-faint); padding: var(--space-3) var(--space-4);
  -webkit-user-select: none;
  user-select: none;
  -webkit-touch-callout: none;
}
.playlist-menu-item {
  display: block; width: 100%; text-align: left;
  background: none; border: none; color: var(--color-text);
  font-size: var(--fs-button); padding: var(--space-2) var(--space-4); cursor: pointer;
  -webkit-user-select: none;
  user-select: none;
  -webkit-touch-callout: none;
}
.playlist-menu-item:hover { background: var(--color-surface-hover); }
.playlist-menu-item.danger { color: var(--color-danger-text); }
.playlist-menu-item.danger:hover { background: color-mix(in srgb, var(--color-danger) 12%, transparent); }

/* Smart Playlists */
.sp-match-row {
  display: flex; align-items: center; gap: var(--space-2);
  font-size: var(--fs-body-md); color: var(--color-text-muted); padding: 0 0 var(--space-4);
}
.sp-match-btn {
  background: transparent; border: 1px solid var(--color-border-strong); color: var(--color-text-muted);
  border-radius: 20px; padding: var(--space-1) var(--space-3); font-size: var(--fs-body-sm);
  font-weight: 600; cursor: pointer; transition: all .15s;
}
.sp-match-btn.active, .sp-match-btn:hover { background: var(--color-accent); border-color: var(--color-accent); color: var(--color-on-accent); }
.sp-rules { display: flex; flex-direction: column; gap: var(--space-2); margin-bottom: var(--space-5); }
.sp-rule-row {
  display: flex; align-items: center; gap: var(--space-2);
  background: var(--color-card); border-radius: 12px; padding: var(--space-2) var(--space-3);
  flex-wrap: wrap;
}
.sp-op-label { font-size: var(--fs-body-sm); color: var(--color-text-muted); white-space: nowrap; }
.sp-text-input { flex: 1; min-width: 100px; }
.sp-num-input { width: 80px; }
.sp-add-rule-btn {
  background: transparent; border: 1px solid var(--color-border-strong); color: var(--color-text-muted);
  border-radius: 20px; padding: var(--space-1) var(--space-4); font-size: var(--fs-body-sm); font-weight: 600;
  cursor: pointer; transition: all .15s;
  align-self: flex-start;
}
.sp-add-rule-btn:hover { border-color: var(--color-text); color: var(--color-text); }
.sp-multiselect {
  display: flex; flex-wrap: wrap; gap: var(--space-2); align-items: center; flex: 1;
}
.sp-chip {
  background: var(--color-surface); border: 1px solid var(--color-border-strong); color: var(--color-text-muted);
  border-radius: 20px; padding: var(--space-1) var(--space-3); font-size: var(--fs-body-sm);
  cursor: pointer; transition: background .12s, color .12s, border-color .12s;
  user-select: none;
}
.sp-chip.selected { background: var(--color-accent); border-color: var(--color-accent); color: var(--color-on-accent); font-weight: 600; }
.sp-chip:hover:not(.selected) { border-color: var(--color-border-strong); color: var(--color-text); }
.sp-preview-header {
  font-size: var(--fs-eyebrow); font-weight: 700; text-transform: uppercase;
  letter-spacing: .06em; color: var(--color-text-muted);
  padding: 0 0 var(--space-3); border-bottom: 1px solid var(--color-border); margin-bottom: var(--space-2);
}
.sp-preview { opacity: 0.9; }
.track-groups { display: flex; flex-direction: column; gap: var(--space-6); }
.group-artist {
  font-size: var(--fs-group); font-weight: 700; color: var(--color-text-muted);
  text-transform: uppercase; letter-spacing: .04em;
  padding-bottom: var(--space-2); border-bottom: 1px solid var(--color-border);
  margin-bottom: var(--space-1);
}
.group-artist-link { color: inherit; text-decoration: none; }
.group-artist-link:hover { color: var(--color-text); text-decoration: underline; }
.track-row {
  display: flex; align-items: center; gap: var(--space-3);
  padding: var(--space-2) var(--space-2); border-radius: 4px;
  cursor: pointer; user-select: none;
}
.track-row:hover { background: var(--color-card-hover) !important; }
.appearance-track-preview { width: 100%; pointer-events: none; }
.track-row.rarity-tint { background: var(--rarity-tint); }
.track-cover-sm {
  width: 36px; height: 36px; border-radius: 3px; flex-shrink: 0;
}
.track-info { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: var(--space-half); }
.track-title-row {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  min-width: 0;
}
.track-title {
  font-size: var(--fs-track-title); font-weight: 500; color: var(--color-text);
  display: block; flex: 1; min-width: 0;
  white-space: nowrap; overflow: hidden; text-overflow: ellipsis;
}
.track-album {
  font-size: var(--fs-track-meta); color: var(--color-text-muted);
  white-space: nowrap; overflow: hidden; text-overflow: ellipsis;
}
.track-row.track-row-current {
  background: color-mix(in srgb, var(--color-accent) 14%, transparent) !important;
  box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--color-accent) 30%, transparent);
}
.track-row.track-row-next {
  background: color-mix(in srgb, var(--color-accent) 8%, transparent) !important;
}
.track-playback-badge {
  display: inline-flex;
  align-items: center;
  gap: var(--space-1);
  padding: var(--space-half) var(--space-2);
  border-radius: 999px;
  font-size: var(--fs-badge);
  font-weight: 700;
  line-height: 1;
  flex-shrink: 0;
}
.track-playback-badge.current {
  background: var(--color-accent);
  color: var(--color-on-accent);
}
.track-playback-badge.next {
  background: color-mix(in srgb, var(--color-accent) 14%, transparent);
  color: var(--color-accent-text);
  box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--color-accent) 28%, transparent);
}
.track-playback-step {
  font-variant-numeric: tabular-nums;
}
.track-dur {
  font-size: var(--fs-track-side); color: var(--color-text-muted); flex-shrink: 0;
}

/* ── Edit modal ── */
.modal-overlay {
  position: fixed; inset: 0;
  background: color-mix(in srgb, var(--color-shadow) 65%, transparent);
  display: flex; align-items: center; justify-content: center;
  z-index: 500;
}
.modal {
  background: var(--color-surface); border-radius: 8px;
  width: 400px; max-width: 90vw;
  box-shadow: 0 16px 48px color-mix(in srgb, var(--color-shadow) 60%, transparent);
}
.modal-header {
  display: flex; align-items: center; justify-content: space-between;
  padding: var(--panel-padding) var(--panel-padding) var(--control-gap);
}
.modal-header h3 { font-size: var(--fs-modal-title); font-weight: 700; }
.modal-body { padding: var(--control-gap) var(--panel-padding) var(--panel-padding); display: flex; flex-direction: column; gap: var(--space-4); }
.modal-copy { color: var(--color-text-muted); line-height: 1.5; }
.modal-copy strong { color: var(--color-text); }
.field {
  display: flex; flex-direction: column; gap: var(--space-1);
  min-width: 0;
}
.field > span {
  font-size: var(--fs-field-label); font-weight: 600; color: var(--color-text-muted); text-transform: uppercase; letter-spacing: .03em;
}
.field input {
  min-width: 0;
  width: 100%;
  background: var(--color-surface-hover); border: none; border-radius: 4px;
  color: var(--color-text); font-size: var(--fs-field-input); padding: var(--space-3) var(--space-3); outline: none;
  min-height: 42px;
  line-height: 1.2;
}
.field input:focus { outline: 1px solid var(--color-accent); }
.edit-track-modal { width: 460px; }
.update-prompt-modal { width: 340px; background: var(--color-bg); }
.embedded-track-tags { grid-column: 1 / -1; min-width: 0; }
.embedded-track-tags dl { display: grid; grid-template-columns: minmax(0, 1fr) minmax(0, 2fr); gap: var(--space-2) var(--space-3); }
.embedded-track-tags dt { color: var(--color-text-muted); overflow-wrap: anywhere; }
.embedded-track-tags dd { margin: 0; overflow-wrap: anywhere; white-space: pre-wrap; }
.edit-track-body {
  max-height: min(70vh, 560px);
  overflow-y: auto;
}
.modal-footer {
  display: flex; justify-content: flex-end; flex-wrap: wrap; gap: var(--control-gap);
  padding: var(--control-gap) var(--panel-padding) var(--panel-padding);
}

.modal-enter-active, .modal-leave-active { transition: opacity .15s; }
.modal-enter-from, .modal-leave-to { opacity: 0; }
.nav-overlay-enter-active, .nav-overlay-leave-active { transition: opacity .25s; }
.nav-overlay-enter-from, .nav-overlay-leave-to { opacity: 0; }

.dropdown-header {
  padding: var(--space-3) var(--space-4) var(--space-2);
  font-size: var(--fs-dropdown-label);
  font-weight: 700;
  color: var(--color-text-muted);
  text-transform: uppercase;
  letter-spacing: .04em;
}
/* ── Identify progress ── */
/* Activity tab tucked behind the bottom player bar on desktop. */
.activity-dock {
  position: fixed;
  right: var(--page-padding);
  bottom: 90px;
  z-index: 90;
  transform: translateY(calc(100% - 8px));
  transition: transform 0.18s ease;
}
.activity-dock:hover,
.activity-dock:focus-within,
.activity-dock.activity-active {
  transform: translateY(-10px);
}
.activity-mini {
  border-radius: 18px 18px 0 0;
  border-bottom: none;
  min-height: 34px;
}
.activity-mini-label {
  color: var(--color-text);
}
.activity-plugin-label {
  max-width: min(45vw, 220px);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

/* ── Status pills container ── */
.status-pills {
  position: fixed;
  top: 16px;
  right: var(--page-padding);
  z-index: 400;
  display: flex;
  gap: var(--space-2);
  align-items: center;
}
.identify-mini {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  background: var(--color-surface);
  border: 1px solid var(--color-surface-hover);
  border-radius: 20px;
  padding: var(--space-2) var(--space-4);
  cursor: pointer;
  font-size: var(--fs-status-pill);
  font-weight: 600;
  color: var(--color-text);
  box-shadow: 0 4px 16px color-mix(in srgb, var(--color-shadow) 50%, transparent);
  transition: background .12s;
}
.identify-mini:hover { background: var(--color-surface-hover); cursor: pointer; }
.identify-mini.index-done { border-color: var(--color-accent); }
.identify-mini-spinner {
  width: 14px; height: 14px;
  border: 2px solid var(--color-border-strong);
  border-top-color: var(--color-accent);
  border-radius: 50%;
  animation: ident-spin .8s linear infinite;
}
.identify-mini-done { color: var(--color-accent); font-size: 14px; }
@keyframes ident-spin { to { transform: rotate(360deg); } }
.identify-modal { width: 440px; }
.powered-by { font-size: var(--fs-powered-by); font-weight: 400; color: var(--color-text-faint); margin-left: var(--space-2); }
.powered-by a { color: var(--color-accent); text-decoration: none; }
.powered-by a:hover { text-decoration: underline; }
.identify-progress { margin-bottom: var(--space-2); }
.identify-status {
  display: flex;
  align-items: baseline;
  gap: var(--space-3);
  font-size: var(--fs-body-sm);
  color: var(--color-text-muted);
  margin-bottom: var(--space-3);
}
.identify-count { flex-shrink: 0; font-variant-numeric: tabular-nums; }
.identify-phase { min-width: 0; margin-inline-start: auto; text-align: right; overflow-wrap: anywhere; }
.identify-results {
  max-height: 260px;
  overflow-y: auto;
  display: flex;
  flex-direction: column;
  gap: var(--space-1);
}
.identify-results::-webkit-scrollbar { width: 6px; }
.identify-results::-webkit-scrollbar-thumb { background: var(--color-border-strong); border-radius: 3px; }
.identify-results::-webkit-scrollbar-track { background: transparent; }
.identify-result-item {
  display: flex;
  align-items: flex-start;
  gap: var(--space-2);
  padding: var(--space-2) var(--space-2);
  border-radius: 4px;
  font-size: var(--fs-body-md);
  min-width: 0;
}
.ir-icon { display: inline-flex; align-items: center; justify-content: center; width: 16px; min-height: 1.4em; flex-shrink: 0; }
.ir-copy { display: grid; gap: var(--space-1); flex: 1; min-width: 0; }
.ir-name {
  color: var(--color-text-muted);
  font-weight: 600;
  overflow-wrap: anywhere;
}
.ir-text {
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  min-width: 0;
  flex: 1;
}
.ir-found { color: var(--color-accent); }
.ir-not_found { color: var(--color-text-muted); }
.ir-error { color: var(--color-danger); }

/* ── Index & Sync log ── */
.index-results {
  max-height: 320px;
  overflow-y: auto;
  display: flex;
  flex-direction: column;
  gap: var(--space-2);
  padding: var(--space-half) 0;
}
.index-results::-webkit-scrollbar { width: 6px; }
.index-results::-webkit-scrollbar-thumb { background: var(--color-border-strong); border-radius: 3px; }
.index-results::-webkit-scrollbar-track { background: transparent; }
.index-empty { padding: var(--space-10) var(--space-5); text-align: center; color: var(--color-text-muted); font-size: var(--fs-empty); }

/* Progress bar shown above the list while scanning */
.log-progress-wrap {
  position: relative;
  height: 4px;
  background: var(--color-surface-hover);
  border-radius: 2px;
  margin-bottom: calc(var(--space-3) + 1.5em);
  font-size: var(--fs-powered-by);
}
.log-progress-bar {
  height: 100%;
  background: var(--color-accent);
  border-radius: 2px;
  transition: width 0.3s;
}
.log-progress-label {
  position: absolute;
  right: 0;
  top: 7px;
  font-size: var(--fs-powered-by);
  color: var(--color-text-muted);
}

/* Session card */
.log-session {
  background: var(--color-card);
  border-radius: 8px;
  padding: var(--space-3) var(--space-3);
  border-left: 3px solid var(--color-surface-hover);
}
.ls-local  { border-left-color: var(--color-info); }
.ls-sync   { border-left-color: var(--color-accent); }
.ls-error  { border-left-color: var(--color-danger); }

.ls-header {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  font-size: var(--fs-body-md);
}
.ls-kind {
  flex-shrink: 0;
  min-width: 42px;
  padding: var(--space-half) var(--space-2);
  border-radius: 4px;
  background: var(--color-surface);
  color: var(--color-text-muted);
  font-size: 10px;
  font-weight: 800;
  line-height: 1.2;
  text-align: center;
  text-transform: uppercase;
  letter-spacing: 0;
}
.ls-source { font-weight: 600; color: var(--color-text); flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.ls-time { font-size: var(--fs-powered-by); color: var(--color-text-faint); flex-shrink: 0; }

.ls-badge {
  display: flex;
  align-items: center;
  gap: var(--space-1);
  font-size: var(--fs-body-sm);
  color: var(--color-text-muted);
  white-space: nowrap;
  flex-shrink: 0;
}
.ls-badge-done { color: var(--color-accent); }
.ls-badge-err  { color: var(--color-danger); }

.ls-spinner {
  display: inline-block;
  width: 10px; height: 10px;
  border: 2px solid var(--color-border-strong);
  border-top-color: var(--color-text);
  border-radius: 50%;
  animation: spin 0.7s linear infinite;
}
.ls-error-msg {
  margin-top: var(--space-2);
  font-size: var(--fs-body-sm);
  color: var(--color-danger-text);
  word-break: break-all;
}
.ls-current-msg {
  margin-top: var(--space-2);
  font-size: var(--fs-body-sm);
  color: var(--color-text-muted);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.ls-files {
  margin-top: var(--space-2);
  display: flex;
  flex-direction: column;
  gap: var(--space-half);
}
.ls-file-item {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  font-size: var(--fs-body-sm);
  color: var(--color-text-muted);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.ls-file-icon {
  width: 5px;
  height: 5px;
  border-radius: 50%;
  background: var(--color-text-faint);
  flex-shrink: 0;
}

/* Hidden on desktop; appears above footer on mobile/tablet */
.mobile-seek-wrap { display: none; }
.mobile-nav-overlay { display: none; }

/* ── Responsive: tablets and small screens ── */
@media (max-width: 768px) {
  .app {
    grid-template-columns: minmax(0, 1fr);
    grid-template-rows: 1fr calc(130px + env(safe-area-inset-bottom));
  }

  /* Dark overlay */
  .mobile-nav-overlay {
    display: block;
    position: fixed;
    inset: 0;
    background: color-mix(in srgb, var(--color-shadow) 60%, transparent);
    z-index: 399;
  }

  /* Main spans the full grid now that sidebar is out of flow */
  .main { grid-row: 1 / 2; grid-column: 1; }

  .content { padding: 0 var(--page-padding) var(--section-gap); }

  .card-list {
    grid-template-columns: repeat(auto-fill, minmax(130px, 1fr));
    gap: var(--space-4);
  }
  .cover { aspect-ratio: 1; height: auto; }

  .library-header { flex-direction: column; gap: var(--space-3); align-items: stretch; }
  .library-search { width: 100%; }

  .track-row { gap: var(--space-2); padding: var(--space-2) var(--space-1); }
  .track-cover-sm { width: 32px; height: 32px; }
  .discovery-toolbar { justify-content: flex-start; }
  .discovery-summary { margin-bottom: var(--space-4); }
  .discovery-row { align-items: center; }
  .discovery-sync-btn { margin-left: 0; }
  .track-inline-action { display: none !important; }

  .icon-btn { padding: var(--space-2); }

  .mobile-seek-wrap {
    display: block;
    position: fixed;
    left: 0;
    right: 0;
    bottom: calc(130px + env(safe-area-inset-bottom));
    z-index: 220;
    padding: 0 var(--space-3);
    pointer-events: none;
    transform: translateY(50%);
  }
  .mobile-seek-hit {
    pointer-events: auto;
    padding: var(--space-2) 0;
    touch-action: none;
    user-select: none;
  }

  .activity-dock {
    right: var(--page-padding);
    bottom: calc(140px + env(safe-area-inset-bottom));
    display: flex;
    transform: none;
    z-index: 400;
  }
  .activity-dock.behind-player-detail { z-index: 290; }
  .activity-dock { flex-direction: column; align-items: flex-end; gap: 8px; }
  .activity-dock:not(.activity-active) > .activity-mini { display: none; }
  .activity-dock.activity-active { display: flex; transform: none; }
  .mobile-plugin-status { display: flex; }
  .mobile-plugin-status:empty { display: none; }
  .activity-mini {
    border-radius: 20px;
    border-bottom: 1px solid var(--color-surface-hover);
  }
  .status-pills { top: auto; bottom: calc(150px + env(safe-area-inset-bottom)); right: var(--page-padding); flex-direction: column; align-items: end; }

  .modal { width: 95vw; }
  .identify-modal { width: 95vw; }
}

/* ── Responsive: phones ── */
@media (max-width: 480px) {

  .card-list { grid-template-columns: repeat(auto-fill, minmax(110px, 1fr)); gap: var(--space-3); }

  .track-title { font-size: var(--fs-track-title); }
  .track-album { display: none; }
  .discovery-row .track-title-row {
    flex-wrap: wrap;
  }
  .discovery-row .track-album {
    display: block;
    white-space: normal;
  }
  .track-dur { display: none; }

  .mobile-seek-wrap {
    display: block;
    position: fixed;
    left: 0;
    right: 0;
    bottom: calc(130px + env(safe-area-inset-bottom));
    z-index: 220;
    padding: 0 var(--space-3);
    pointer-events: none;
  }
}

/* ── Player detail panel ───────────────────────────────────────────────── */
.player-detail {
  position: fixed;
  inset: 0;
  z-index: 300;
  display: flex;
  align-items: flex-end;
  justify-content: center;
  background: color-mix(in srgb, var(--color-shadow) 45%, transparent);
  backdrop-filter: blur(4px);
  overflow: hidden;
}

.detail-backdrop {
  position: absolute;
  inset: 0;
  pointer-events: none;
}

.detail-backdrop-image,
.detail-backdrop-wash {
  position: absolute;
  inset: -8%;
}

.detail-backdrop-image {
  filter: blur(20px) saturate(1.15);
  opacity: 0.3;
  transform: scale(1.1);
}

.detail-backdrop-wash {
  opacity: 0.78;
}

.detail-sheet {
  position: relative;
  isolation: isolate;
  width: 100%;
  max-width: 480px;
  max-height: 95vh;
  overflow: visible;
  background: linear-gradient(180deg, color-mix(in srgb, var(--color-bg-elevated) 80%, transparent), color-mix(in srgb, var(--color-bg-elevated) 94%, transparent));
  backdrop-filter: blur(10px) saturate(1.05);
  border-radius: 20px 20px 0 0;
  border: 1px solid color-mix(in srgb, var(--color-text) 8%, transparent);
  box-shadow: 0 -10px 60px color-mix(in srgb, var(--color-shadow) 38%, transparent);
  padding: 0 var(--page-padding) var(--section-gap);
  padding-bottom: calc(var(--section-gap) + env(safe-area-inset-bottom));
  display: flex;
  flex-direction: column;
  align-items: stretch;
  gap: var(--space-4);
}

.detail-handle {
  width: 36px; height: 4px;
  border-radius: 999px;
  background: var(--color-surface-hover);
  margin: var(--space-3) auto 0;
  cursor: pointer;
  flex-shrink: 0;
}

.detail-cover-wrap {
  position: relative;
  z-index: 200;
  aspect-ratio: 1 / 1;
  flex-shrink: 0;
  width: min(28vh, 260px, 80vw);
  height: auto;
  align-self: center;
  perspective: 600px;
  cursor: grab;
  user-select: none;
  overflow: visible;
  isolation: isolate;
}

.detail-aura-field {
  position: absolute;
  inset: -18%;
  border-radius: 50%;
  pointer-events: none;
  z-index: 0;
}

.detail-art-stage {
  position: relative;
  width: 100%;
  height: 100%;
  transform-style: preserve-3d;
  will-change: transform;
}

.detail-spectrum-ring {
  position: absolute;
  inset: -18%;
  pointer-events: none;
  z-index: 1;
  --ring-radius: clamp(86px, 43%, 124px);
}

.detail-spectrum-spoke {
  position: absolute;
  inset: 0;
  transform-origin: center center;
}

.detail-spectrum-bar {
  display: block;
  position: absolute;
  left: 50%;
  top: 50%;
  width: var(--bar-width);
  height: var(--bar-height);
  border-radius: 999px;
  transform: translate(-50%, calc(-100% - var(--ring-radius) - var(--bar-lift))) scaleY(var(--bar-scale));
  transform-origin: center bottom;
  opacity: 0.12;
  will-change: transform, opacity, filter;
  transition: transform 72ms linear, opacity 72ms linear, box-shadow 120ms ease, filter 120ms ease;
}

.detail-vinyl {
  position: absolute;
  left: 62%;
  top: 50%;
  width: 88%;
  aspect-ratio: 1;
  border-radius: 50%;
  background:
    radial-gradient(circle at center, rgba(18,18,22,1) 0 10%, rgba(210,210,210,0.22) 10.5% 11.5%, rgba(20,20,24,1) 12% 18%, transparent 18.5%),
    repeating-radial-gradient(circle at center, rgba(255,255,255,0.055) 0 1px, rgba(16,16,20,0.9) 1px 5px, rgba(8,8,10,0.98) 5px 8px),
    radial-gradient(circle at 35% 30%, rgba(255,255,255,0.12), transparent 38%),
    radial-gradient(circle at center, #181a20 0%, #07080b 72%);
  border: 1px solid rgba(255,255,255,0.08);
  box-shadow: 24px 18px 42px color-mix(in srgb, var(--color-shadow) 40%, transparent);
  overflow: hidden;
  z-index: 0;
  will-change: transform;
}

.detail-vinyl::before {
  content: '';
  position: absolute;
  inset: 7%;
  border-radius: 50%;
  border: 1px solid rgba(255,255,255,0.04);
}

.detail-vinyl::after {
  content: '';
  position: absolute;
  left: 50%;
  top: 50%;
  width: 14px;
  height: 14px;
  border-radius: 50%;
  transform: translate(-50%, -50%);
  background: radial-gradient(circle at 35% 35%, #ddd 0%, #9fa4af 30%, #111 32%, #050608 100%);
  box-shadow: 0 0 0 5px rgba(245,245,245,0.08);
}

.detail-vinyl-sheen {
  position: absolute;
  inset: 0;
  border-radius: 50%;
  background: linear-gradient(130deg, rgba(255,255,255,0.14), transparent 26%, transparent 58%, rgba(255,255,255,0.06) 72%, transparent 84%);
  mix-blend-mode: screen;
  pointer-events: none;
}

.detail-cover {
  width: 100%;
  height: 100%;
  border-radius: 12px;
  object-fit: cover;
  position: relative;
  overflow: hidden;
  transform-style: preserve-3d;
  will-change: transform;
  z-index: 2;
}

.detail-cover-3d {
  transform-origin: center center;
  transform: translateZ(46px);
  border: 1px solid color-mix(in srgb, var(--color-text) 8%, transparent);
}

.card-gloss {
  position: absolute;
  inset: 0;
  border-radius: 12px;
  pointer-events: none;
  mix-blend-mode: screen;
  z-index: 1;
}

.card-rainbow {
  position: absolute;
  inset: 0;
  border-radius: 12px;
  pointer-events: none;
  mix-blend-mode: screen;
  z-index: 2;
}

.detail-info {
  display: flex;
  align-items: center;
  gap: var(--space-3);
  width: 100%;
  min-width: 0;
}

.detail-track-name {
  font-size: var(--fs-detail-title); font-weight: 700; color: var(--color-text);
  overflow: hidden;
  flex: 1;
  min-width: 0;
  mask-image: linear-gradient(to right, transparent 0%, black 5%, black 85%, transparent 100%);
  -webkit-mask-image: linear-gradient(to right, transparent 0%, black 5%, black 85%, transparent 100%);
}

.marquee-text {
  display: inline-block;
  white-space: nowrap;
  animation: marquee 14s linear 2s infinite;
}

@keyframes marquee {
  0%   { transform: translateX(0); }
  15%  { transform: translateX(0); }
  85%  { transform: translateX(-50%); }
  100% { transform: translateX(-50%); }
}


.detail-track-artist {
  font-size: var(--fs-detail-artist); color: var(--color-text-muted);
  flex: 1;
  overflow: hidden;
  min-width: 0;
  mask-image: linear-gradient(to right, transparent 0%, black 5%, black 85%, transparent 100%);
  -webkit-mask-image: linear-gradient(to right, transparent 0%, black 5%, black 85%, transparent 100%);
}

.detail-seek-wrap { display: flex; flex-direction: column; gap: var(--space-2); width: 100%; }

.detail-bar {
  position: relative;
  min-height: 44px;
  display: flex;
  align-items: center;
  cursor: pointer;
  touch-action: none;
  user-select: none;
}
.detail-seek-wrap { position: relative; }

.detail-time-row {
  display: flex;
  justify-content: space-between;
  font-size: var(--fs-detail-time);
  color: var(--color-text-muted);
}

.detail-controls {
  display: flex;
  align-items: center;
  justify-content: space-between;
  width: 100%;
}

.detail-queue { display: none; }

.detail-play-btn {
  width: 60px; height: 60px;
  border-radius: 50%;
  background: var(--color-text);
  border: none;
  display: flex; align-items: center; justify-content: center;
  cursor: pointer;
  color: var(--color-bg);
}

.detail-play-btn:hover { background: color-mix(in srgb, var(--color-text) 88%, var(--color-bg)); }

/* slide-up transition */
.detail-enter-active, .detail-leave-active {
  transition: opacity .25s ease;
}
.detail-enter-from, .detail-leave-to {
  opacity: 0;
}
.detail-enter-active .detail-sheet,
.detail-leave-active .detail-sheet {
  transition: transform .3s cubic-bezier(.4,0,.2,1);
}
.detail-enter-from .detail-sheet,
.detail-leave-to .detail-sheet {
  transform: translateY(100%);
}

/* ── Desktop override: centered dialog ──────────────────────────────────── */
@media (max-width: 768px) {
  .player-detail {
    background: color-mix(in srgb, var(--color-shadow) 72%, transparent);
    backdrop-filter: none;
  }

  .detail-backdrop {
    display: none;
  }

  .detail-sheet {
    backdrop-filter: none;
  }

  .detail-queue {
    display: block;
    min-width: 0;
    margin-bottom: 0;
    border-top: 1px solid var(--color-border);
  }
  .detail-cover-wrap { max-height: min(28vh, 260px, 80vw); }
  .detail-sheet:has(.detail-queue.queue-open) .detail-cover-wrap {
    max-height: 0;
    opacity: 0;
    pointer-events: none;
  }
  .detail-sheet:has(.detail-queue:not(.queue-reduced-motion)) .detail-cover-wrap {
    transition: max-height 240ms cubic-bezier(.2, .8, .25, 1), opacity 120ms ease-out;
  }
  .detail-queue.queue-open .detail-queue-chevron { transform: rotate(180deg); }
  .detail-queue-toggle.queue-dragging { background: var(--color-surface-hover); }
  .detail-sheet.has-video:has(.detail-queue.queue-open) { touch-action: auto; }
  .has-video .detail-queue {
    grid-row: 5;
    width: min(100%, 360px);
    justify-self: center;
    background: var(--color-bg-elevated);
    color: var(--color-text);
  }
  .detail-queue-toggle {
    display: flex;
    align-items: center;
    gap: var(--space-3);
    min-height: 44px;
    padding: 0 var(--space-2);
    cursor: pointer;
    width: 100%;
    border: 0;
    background: transparent;
    color: inherit;
    font: inherit;
    font-weight: 600;
    text-align: start;
  }
  .detail-queue-toggle.has-next { min-height: 52px; }
  .detail-queue-summary-content { display: flex; flex: 1; align-items: center; gap: var(--space-3); min-width: 0; }
  .detail-queue-summary-content.queue-next-animate { animation: queue-row-settle 240ms ease-out both; }
  .detail-queue-arrow { display: grid; place-items: center; flex: 0 0 44px; height: 44px; }
  .detail-queue.queue-open .detail-queue-arrow.can-drag { touch-action: none; user-select: none; cursor: grab; }
  .detail-queue-preview { flex-shrink: 0; }
  .detail-queue-list {
    max-height: min(34dvh, 320px);
    overflow-y: auto;
    overscroll-behavior: contain;
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .detail-queue-panel { display: grid; grid-template-rows: 0fr; opacity: 0; }
  .detail-queue-panel-inner { min-height: 0; overflow: hidden; }
  .detail-queue.queue-open .detail-queue-panel { grid-template-rows: 1fr; opacity: 1; }
  .detail-queue:not(.queue-reduced-motion) .detail-queue-panel {
    transition: grid-template-rows 240ms cubic-bezier(.2, .8, .25, 1), opacity 180ms ease-out;
  }
  .detail-queue:not(.queue-reduced-motion) .detail-queue-chevron { transition: transform 240ms ease-out; }
  .detail-queue-row { display: flex; align-items: center; }
  .detail-queue-row.queue-dragging { background: var(--color-surface-hover); }
  .detail-queue:not(.queue-reduced-motion) .detail-queue-track-content {
    animation: queue-row-settle 240ms ease-out both;
  }
  @keyframes queue-row-settle {
    0% { transform: translateY(5px); opacity: .8; }
    65% { transform: translateY(-2px); }
    100% { transform: translateY(0); opacity: 1; }
  }
  .detail-queue-grip {
    display: grid;
    place-items: center;
    flex: 0 0 44px;
    height: 48px;
    border: 0;
    background: transparent;
    color: var(--color-text-muted);
    touch-action: none;
    user-select: none;
    cursor: grab;
  }
  .detail-queue-grip:active { cursor: grabbing; }
  .detail-queue-grip:disabled { opacity: .4; cursor: default; }
  .detail-queue-track {
    flex: 1;
    min-width: 0;
    min-height: 52px;
    overflow: hidden;
    padding: var(--space-2);
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: inherit;
    font: inherit;
    text-align: start;
    cursor: pointer;
  }
  .detail-queue-track-content {
    display: grid;
    grid-template-columns: 36px minmax(0, 1fr) auto;
    align-items: center;
    gap: var(--space-3);
  }
  .detail-queue-track:is(:hover, :focus-visible) { background: var(--color-surface-hover); }
  .detail-queue-cover { width: 36px; height: 36px; border-radius: 4px; }
  .detail-queue-meta { display: grid; min-width: 0; }
  .detail-queue-meta > * { overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
  .detail-queue-meta > span, .detail-queue-duration, .detail-queue-empty {
    color: var(--color-text-muted);
    font-size: var(--fs-detail-time);
  }
  .detail-queue-empty { margin: 0; padding: var(--space-2); }

  .detail-spectrum-ring {
    --ring-radius: clamp(70px, 38%, 100px);
  }

  .detail-backdrop-image {
    filter: blur(14px) saturate(1.08);
    opacity: 0.24;
  }
}

@media (min-width: 769px) {
  .player-detail {
    align-items: center;
  }

  .detail-sheet {
    max-width: 680px;
    max-height: 80vh;
    border-radius: 16px;
    padding: var(--space-8);
    display: grid;
    grid-template-columns: 240px minmax(0, 1fr);
    grid-template-rows: auto auto auto auto;
    column-gap: var(--space-8);
    row-gap: var(--space-5);
    align-items: start;
  }

  /* cover spans all rows on the left */
  .detail-cover-wrap {
    grid-column: 1;
    grid-row: 1 / 5;
    max-height: none;
    width: 100%;
    aspect-ratio: 1;
    align-self: center;
  }

  .detail-backdrop-image {
    filter: blur(32px) saturate(1.22);
    opacity: 0.38;
  }

  .detail-cover {
    max-height: none;
  }

  /* handle hidden on desktop — click backdrop to close */
  .detail-handle { display: none; }

  .detail-info    { grid-column: 2; grid-row: 1; flex-direction: column; align-items: flex-start; gap: var(--space-1); overflow: hidden;}
  .detail-seek-wrap { grid-column: 2; grid-row: 2; }
  .detail-controls  { grid-column: 2; grid-row: 3; }

  .detail-track-name  { font-size: 22px; }
  .detail-track-artist { font-size: 15px; }

  .detail-play-btn { width: 52px; height: 52px; }

  /* scale-in transition for desktop instead of slide-up */
  .detail-enter-from .detail-sheet,
  .detail-leave-to .detail-sheet {
    transform: scale(0.92);
  }
}

/* Shared control rhythm; metadata badges intentionally keep their micro spacing. */
:is(.sync-toggle, .dedup-filter-btn, .sp-match-btn, .sp-add-rule-btn, .sp-chip, .playlist-menu-item, .user-btn, .identify-mini) { min-height: 40px; }
.library-search { min-width: 0; min-height: 40px; max-width: 100%; }
.discovery-info { min-width: 0; }
.discovery-sync-block { max-width: 100%; }
.sync-status-row { flex-wrap: wrap; gap: var(--control-gap); }
.sp-match-row { flex-wrap: wrap; }
.modal { max-height: calc(100dvh - var(--space-8)); overflow-y: auto; }
.status-pills, .activity-dock { max-width: calc(100vw - var(--page-padding) * 2); }
.activity-mini-label { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.file-drop-overlay { position: fixed; inset: var(--space-3); z-index: 10000; display: grid; place-items: center; padding: var(--space-4); border: 2px dashed var(--color-accent); border-radius: 16px; background: color-mix(in srgb, var(--color-surface) 94%, transparent); color: var(--color-text); pointer-events: none; }
.file-drop-message { display: flex; flex-direction: column; align-items: center; gap: var(--space-3); text-align: center; }
.file-drop-message .app-icon { color: var(--color-accent); }
.file-drop-message span { color: var(--color-text-muted); }
</style>
