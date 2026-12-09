import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';
import test from 'node:test';
import ts from 'typescript';

const app = readFileSync(new URL('../src/App.vue', import.meta.url), 'utf8');
const script = app.split('<script setup lang="ts">')[1].split('</script>')[0];
const parsed = ts.createSourceFile('App.ts', script, ts.ScriptTarget.Latest, true);
const names = ['playHomePinnedItem', 'getSmartPlaylistPage', 'playFromPlaylist', 'playTrackFrom', 'sourceList', 'refillQueue', 'queuedSourceHasMore', 'loadNextQueuedSourcePage', 'playNext', 'resetUpcomingQueue', 'refillShuffleQueue', 'handleFinishedPlayback', 'bumpPlaybackTransitionSequence'];
const functions = parsed.statements.filter(node => ts.isFunctionDeclaration(node) && names.includes(node.name?.text));
assert.equal(functions.length, names.length);
const modeWatcher = parsed.statements.find(node => ts.isExpressionStatement(node) && ts.isCallExpression(node.expression)
  && node.expression.expression.getText(parsed) === 'watch' && ts.isArrayLiteralExpression(node.expression.arguments[0])
  && node.expression.arguments[0].elements.map(item => item.getText(parsed)).join(',') === 'isShuffled,repeatMode');
assert.ok(modeWatcher, 'mode changes must replan upcoming tracks');
const code = ts.transpileModule([...functions, modeWatcher].map(node => node.getText(parsed)).join('\n'), { compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.CommonJS } }).outputText;

function harness(kind, includeDuplicates = false) {
    const all = Array.from({ length: 13 }, (_, id) => ({ id, duration_secs: 10, is_duplicate: false }));
    const calls = [], played = [];
    const state = { LIBRARY_TRACK_PAGE_SIZE: 5, console, playbackRestorePromise: null, shuffleSeen: new Set(), playbackTransitionSequence: 0, handlingFinishedPlayback: false };
    for (const key of ['queuePlaylistTracks', 'queuePluginTracks', 'queue', 'queueLibraryTracks']) state[key] = { value: [] };
    for (const key of ['queuedPagedSource', 'playlistView', 'smartView', 'contentRef', 'nowPlaying']) state[key] = { value: null };
    for (const key of ['isShuffled', 'remoteControlled', 'queuedPageLoading', 'libraryLoadingMore', 'smartViewLoadingMore', 'playbackRestoring']) state[key] = { value: false };
    state.seekPreviewPos = { value: null };
    state.libraryLoadedQuery = { value: 'another filter' };
    Object.assign(state, { showDuplicateTracks: { value: includeDuplicates }, repeatMode: { value: 0 }, queueSource: { value: 'playlist' }, queueSourceIndex: { value: 0 }, isPlaying: { value: true }, duration: { value: 0 }, currentTime: { value: 0 } });
    for (const name of ['stopTicker', 'syncAndroid', 'restoreContentScroll', 'recordPlayIfTracked', 'startTicker', 'refreshPlaybackState', 'stopCurrentOutput']) state[name] = () => {};
    state.shouldSuppressTrackRowClick = () => false;
    // The WebView queue is used when controlling a remote output.
    state.remoteOutputPeer = { value: { name: 'speaker' } };
    state.nativeQueue = { value: null };
    state.applyingNativeQueue = false;
    state.actOnNativeQueue = () => false;
    state.playTrackOnCurrentOutput = async track => played.push(track.id);
    state.invoke = async (command, args) => {
      assert.equal(command, { library: 'get_tracks_page', regular: 'get_playlist_tracks_page', smart: 'get_smart_playlist_tracks_page' }[kind]);
      calls.push({ command, ...args });
      assert.equal(args.includeDuplicates, includeDuplicates);
      assert.equal(args.limit, 5);
      return { tracks: all.slice(args.offset, args.offset + args.limit), has_more: args.offset + args.limit < all.length, total: all.length };
    };
    state.watch = (refs, changed) => {
      for (const ref of refs) {
        let value = ref.value;
        Object.defineProperty(ref, 'value', { get: () => value, set(next) { if (next !== value) { value = next; changed(); } } });
      }
    };
    vm.createContext(state); vm.runInContext(code, state);
    // Reproducible across runs, without assuming a particular shuffle algorithm.
    vm.runInContext('let seed = 42; Math.random = () => (seed = Math.imul(1664525, seed) + 1013904223 >>> 0) / 2**32', state);
    return { state, all, played, calls };
}

for (const kind of ['regular', 'smart']) for (const includeDuplicates of [false, true]) {
  test(`Home ${kind} playlist preserves lazy order from preview index and stops at end (duplicates ${includeDuplicates})`, async () => {
    const { state, all, played, calls } = harness(kind, includeDuplicates);
    const playlist = { id: 42, name: 'Pinned', rules: [{ field: 'genre', value: 'Rock' }], match: 'all' };
    await state.playHomePinnedItem({ kind, playlist, trackCount: all.length, tracks: all.slice(0, 3) }, 2);
    assert.deepEqual(played, [2]);
    assert.deepEqual(calls.map(c => c.offset), [0]);
    assert.equal(state.queuedPagedSource.value.kind, `${kind}-playlist`);
    assert.equal(state.queuedPagedSource.value.includeDuplicates, includeDuplicates);
    // A later preference change must not alter the queued source's paging policy.
    state.showDuplicateTracks.value = !includeDuplicates;
    for (let i = 0; i < 11; i++) await state.playNext();
    assert.deepEqual(played, Array.from({ length: 11 }, (_, i) => i + 2));
    assert.deepEqual(calls.map(c => c.offset), [0, 5, 10]);
    assert.equal(state.isPlaying.value, false);
    assert.equal(state.queuedPagedSource.value.hasMore, false);
    if (kind === 'regular') assert.ok(calls.every(c => c.playlistId === 42));
    else assert.ok(calls.every(c => c.rulesJson === JSON.stringify(playlist.rules) && c.matchMode === 'all'));
  });
}

test('Home preview rows use the paged playlist entry point with their selected index', () => {
  assert.match(app, /@play="playHomePinnedItem\(item, idx\)"/);
});

for (const advance of ['playNext', 'handleFinishedPlayback']) {
  test(`library shuffle lazily pages and plays ten complete cycles via ${advance}`, async () => {
    const { state, all, played, calls } = harness('library');
    state.queueLibraryTracks.value = all.slice(0, 5);
    state.queuedPagedSource.value = { kind: 'library', query: 'saved filter', includeDuplicates: false, hasMore: true };
    state.isShuffled.value = true;
    await state.playTrackFrom('library', 0);
    for (let i = 1; i < all.length * 10; i++) {
      await state[advance]();
      assert.equal(played.length, i + 1);
      assert.equal(state.isPlaying.value, true);
      if (i < 5) assert.equal(calls.length, 0, 'consume loaded tracks before paging');
    }
    assert.deepEqual(calls.map(c => [c.query, c.offset]), [['saved filter', 5], ['saved filter', 10]]);
    const ids = all.map(t => t.id);
    for (let start = 0; start < played.length; start += all.length) {
      const cycle = played.slice(start, start + all.length);
      assert.deepEqual([...cycle].sort((a, b) => a - b), ids);
      if (start) assert.notEqual(cycle[0], played[start - 1]);
    }
    assert.notDeepEqual(played.slice(0, all.length), ids, 'shuffle must not be sequential');
  });
}

for (const source of ['playlist', 'plugin']) for (const repeat of [0, 1, 2]) {
  test(`${source} shuffle respects repeat mode ${repeat}`, async () => {
    const { state, all, played } = harness('regular');
    const tracks = all.slice(0, 4);
    state[source === 'playlist' ? 'queuePlaylistTracks' : 'queuePluginTracks'].value = tracks;
    state.repeatMode.value = repeat;
    state.isShuffled.value = true;
    await state.playTrackFrom(source, 1);
    for (let i = 0; i < 7; i++) await state.handleFinishedPlayback();
    assert.equal(state.isPlaying.value, repeat !== 0);
    if (repeat === 2) assert.deepEqual(played, Array(8).fill(1));
    else {
      assert.equal(played.length, repeat === 0 ? 4 : 8);
      for (let i = 0; i < played.length; i += 4) {
        assert.deepEqual(played.slice(i, i + 4).sort((a, b) => a - b), [0, 1, 2, 3]);
      }
      if (repeat === 1) assert.notEqual(played[3], played[4]);
    }
  });
}

test('disabling shuffle resumes ordered playback from the current track, not the queue tail', async () => {
  const { state, all, played } = harness('regular');
  state.queuePlaylistTracks.value = all;
  await state.playTrackFrom('playlist', 3);
  state.isShuffled.value = true;
  assert.deepEqual(played, [3]);
  assert.notDeepEqual(Array.from(state.queue.value, t => t.id), [4, 5, 6, 7, 8]);
  await state.playNext();
  const current = played.at(-1);
  state.isShuffled.value = false;
  assert.equal(state.nowPlaying.value.id, current);
  for (let i = current; i < all.length; i++) await state.playNext();
  assert.deepEqual(played.slice(2), all.slice(current + 1).map(t => t.id));
  assert.equal(state.isPlaying.value, false);
});
