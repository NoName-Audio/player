import { execFile, spawn } from 'node:child_process';
import { once } from 'node:events';
import { randomUUID } from 'node:crypto';
import { copyFile, mkdir, mkdtemp, readFile, realpath, rm, writeFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { join, resolve, sep } from 'node:path';
import { createInterface } from 'node:readline';
import { setTimeout as sleep } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';

const exec = promisify(execFile);
const root = fileURLToPath(new URL('../', import.meta.url));
const port = 19476;
const origin = `http://127.0.0.1:${port}`;
const identifier = 'dev.verncat.player.visualcapture';
const windowTitle = 'Player Visual Capture';
const width = 1120;
const height = 760;
const albums = [
  ['Atlas Field', 'Neon Coast', ['Midnight Radio', 'Glass Horizon', 'City Halo', 'Slow Arcade']],
  ['Nova Vale', 'Silver Weather', ['Rain Circuit', 'Luma Exit', 'Blue Exit', 'Soft Errors']],
  ['Paper Signals', 'After Hours', ['Distant Lights', 'Signal Drift', 'Golden Hour', 'Low Tide']],
];
const titles = albums.flatMap(([, , tracks]) => tracks);

async function checked(command, args, options = {}) {
  try {
    return await exec(command, args, { cwd: root, ...options });
  } catch (error) {
    throw new Error(`${command} failed: ${error.stderr?.trim() || error.message}`, { cause: error });
  }
}

// A development build of the actual app, with a different app identifier and an
// ephemeral WKWebView data store. Keep the existing Cargo target cache; Cargo
// gives us the precise executable path even with an overridden target directory.
async function buildNative() {
  const child = spawn('cargo', [
    '--config', 'profile.dev.package.player.debug=0',
    '--config', 'profile.dev.package.player.incremental=false',
    'build', '--locked', '--manifest-path', 'src-tauri/Cargo.toml', '--bin', 'player',
    '--message-format=json-render-diagnostics',
  ], {
    cwd: root,
    env: { ...process.env, TAURI_CONFIG: JSON.stringify({
      identifier,
      build: { devUrl: origin },
      app: { windows: [{ label: 'main', title: windowTitle, width, height, center: true, resizable: false, incognito: true }] },
    }) },
    stdio: ['ignore', 'pipe', 'inherit'],
  });
  const closed = once(child, 'close');
  let executable;
  for await (const line of createInterface({ input: child.stdout })) {
    let event;
    try { event = JSON.parse(line); } catch { continue; }
    if (event.reason === 'compiler-artifact' && event.target.name === 'player' && event.executable) {
      executable = event.executable;
    }
  }
  const [code] = await closed;
  if (code !== 0 || !executable) throw new Error('Could not build the isolated native Player (see Cargo output).');
  return executable;
}

function wav(index) {
  const rate = 8000;
  const samples = rate * (44 + index * 3);
  const data = Buffer.alloc(44 + samples * 2);
  data.write('RIFF');
  data.writeUInt32LE(data.length - 8, 4);
  data.write('WAVEfmt ', 8);
  data.writeUInt32LE(16, 16);
  data.writeUInt16LE(1, 20); // PCM
  data.writeUInt16LE(1, 22); // mono
  data.writeUInt32LE(rate, 24);
  data.writeUInt32LE(rate * 2, 28);
  data.writeUInt16LE(2, 32);
  data.writeUInt16LE(16, 34);
  data.write('data', 36);
  data.writeUInt32LE(samples * 2, 40);
  for (let i = 0; i < samples; i++) {
    data.writeInt16LE(Math.round(600 * Math.sin(2 * Math.PI * (160 + index * 17) * i / rate)), 44 + i * 2);
  }
  return data;
}

async function makeLibrary(dataDir) {
  for (const [artist, album, tracks] of albums) {
    const folder = join(dataDir, artist, album);
    await mkdir(folder, { recursive: true });
    for (const [index, title] of tracks.entries()) {
      await writeFile(join(folder, `0${index + 1} - ${title}.wav`), wav(titles.indexOf(title)));
    }
  }
}

// Only the fixture document receives this driver. It executes real Tauri IPC to
// seed fixture data and clicks real rendered controls; it never replaces IPC,
// app data, or component rendering with a browser mock.
function installDriver(endpoint) {
  const send = async (result) => fetch(endpoint, { method: 'POST', body: JSON.stringify(result) });
  const preferences = {
    'player.autoUpdateChecks': 'off',
    'player.appearance': JSON.stringify({ reduceMotion: true }),
  };
  for (const [key, value] of Object.entries(preferences)) localStorage.setItem(key, value);
  addEventListener('load', async () => {
    while (true) {
      const response = await fetch(endpoint, { cache: 'no-store' });
      if (response.status === 204) {
        await new Promise(resolve => setTimeout(resolve, 75));
        continue;
      }
      if (!response.ok) return;
      const { id, operation, args } = await response.json();
      try {
        const value = await { seed, navigate }[operation](...args);
        await send({ id, value });
        if (value === 'reload') { location.reload(); return; }
      } catch (error) {
        await send({ id, error: String(error) });
      }
    }
  });
}

const types = {
  html: 'text/html; charset=utf-8', js: 'text/javascript; charset=utf-8', css: 'text/css; charset=utf-8',
  svg: 'image/svg+xml', webp: 'image/webp', png: 'image/png', woff2: 'font/woff2', json: 'application/json',
};

async function serve(dist) {
  const endpoint = `/__visual_capture/${randomUUID()}`;
  const entry = (await readFile(join(dist, 'index.html'), 'utf8')).replace(
    '</head>', `<script>(() => { ${seed} ${navigate} (${installDriver})(${JSON.stringify(endpoint)}); })()</script></head>`,
  );
  let pending;
  let nextId = 0;
  const server = createServer(async (req, res) => {
    try {
      if (req.headers.host !== `127.0.0.1:${port}`) return res.writeHead(403).end();
      const path = new URL(req.url, origin).pathname;
      if (path === endpoint) {
        if (req.method === 'GET') {
          if (!pending || pending.sent) return res.writeHead(204).end();
          pending.sent = true;
          return res.writeHead(200, { 'Content-Type': 'application/json', 'Cache-Control': 'no-store' }).end(pending.message);
        }
        if (req.method === 'POST' && pending) {
          let body = '';
          for await (const chunk of req) body += chunk;
          const { id, value, error } = JSON.parse(body);
          if (id !== pending?.id) return res.writeHead(409).end();
          const { finish } = pending;
          res.writeHead(204).end();
          return finish(error ? new Error(error) : null, value);
        }
        return res.writeHead(405).end();
      }
      if (req.method !== 'GET') return res.writeHead(405).end();
      if (path === '/') return res.writeHead(200, { 'Content-Type': types.html, 'Cache-Control': 'no-store' }).end(entry);
      const file = resolve(dist, `.${decodeURIComponent(path)}`);
      if (!file.startsWith(`${dist}${sep}`)) return res.writeHead(403).end();
      const data = await readFile(file);
      return res.writeHead(200, { 'Content-Type': types[file.split('.').at(-1)] ?? 'application/octet-stream' }).end(data);
    } catch (error) {
      return res.writeHead(error.code === 'ENOENT' ? 404 : 500).end();
    }
  });
  server.listen(port, '127.0.0.1');
  try { await once(server, 'listening'); }
  catch (error) { throw new Error(`Could not listen on ${origin}; free the capture port before running.`, { cause: error }); }
  return {
    async run(label, operation, ...args) {
      if (pending) throw new Error('Visual capture steps must run sequentially.');
      const id = ++nextId;
      return new Promise((resolve, reject) => {
        const finish = (error, value) => {
          clearTimeout(timer);
          pending = undefined;
          if (error) reject(new Error(`${label}: ${error.message}`));
          else resolve(value);
        };
        const timer = setTimeout(() => finish(new Error('timed out waiting for the native WebView')), 35_000);
        pending = { id, finish, message: JSON.stringify({ id, operation, args }) };
      });
    },
    close() {
      pending?.finish(new Error('capture server closed'));
      server.close();
      server.closeAllConnections();
    },
  };
}

async function seed(expectedDir, titles) {
  const invoke = (...args) => window.__TAURI_INTERNALS__.invoke(...args);
  const dataDir = await invoke('get_data_dir');
  if (dataDir !== expectedDir) throw new Error(`Refusing to seed non-fixture data directory: ${dataDir}`);
  let tracks;
  for (let i = 0; i < 100; i++) {
    ({ tracks } = await invoke('get_tracks_page', { limit: 50 }));
    if (tracks.length === titles.length && titles.every(title => tracks.some(track => track.title === title))) break;
    await new Promise(resolve => setTimeout(resolve, 200));
  }
  if (tracks.length !== titles.length || !titles.every(title => tracks.some(track => track.title === title))) {
    throw new Error(`Expected ${titles.length} indexed demo tracks, found ${tracks.map(track => track.title).join(', ')}`);
  }
  const indexed = titles.map(title => tracks.find(track => track.title === title));
  for (const [name, slice] of [['Night Drive', indexed.slice(0, 5)], ['Focus Grid', indexed.slice(5, 10)]]) {
    const playlistId = await invoke('create_playlist', { name });
    for (const track of slice) await invoke('add_track_to_playlist', { playlistId, trackId: track.id });
    if (name === 'Night Drive') await invoke('set_playlist_pinned', { id: playlistId, pinned: true });
  }
  const id = 'visual-atlas';
  await invoke('save_smart_playlist', { id, name: 'Atlas Set', matchMode: 'all',
    rulesJson: JSON.stringify([{ field: 'any', op: 'contains', value: 'Atlas Field' }]) });
  await invoke('set_smart_playlist_pinned', { id, pinned: true });
  // History is stored at one-second precision; avoid nondeterministic ties.
  await invoke('record_play', { id: indexed[1].id });
  await new Promise(resolve => setTimeout(resolve, 1100));
  await invoke('record_play', { id: indexed[0].id });
  // Reload after the driver acknowledges seeding, preserving the native state.
  return 'reload';
}

async function navigate(nav, actions, ready) {
  const wait = async (predicate, description) => {
    for (let attempt = 0; attempt < 120; attempt++) {
      const found = predicate();
      if (found) return found;
      await new Promise(resolve => setTimeout(resolve, 100));
    }
    throw new Error(`Missing visible ${description}; current heading: ${document.querySelector('h1')?.textContent}`);
  };
  const visible = (el) => el.getClientRects().length > 0 && getComputedStyle(el).visibility !== 'hidden';
  const find = (selector, text) => Array.from(document.querySelectorAll(selector))
    .find(el => visible(el) && (!text || el.textContent.trim() === text));
  if (nav) (await wait(() => find('.sidebar .nav-item', nav), `navigation ${nav}`)).click();
  for (const [selector, text, value] of actions) {
    const el = await wait(() => find(selector, text), `${selector} ${text || ''}`);
    if (value === undefined) el.click();
    else {
      el.value = value;
      el.dispatchEvent(new Event('input', { bubbles: true }));
    }
  }
  for (const [selector, text] of ready) await wait(() => find(selector, text), `${selector} ${text || ''}`);
  if (!document.getElementById('visual-capture-motion')) {
    const style = document.createElement('style');
    style.id = 'visual-capture-motion';
    style.textContent = '*, *::before, *::after { animation: none !important; transition: none !important; caret-color: transparent !important; }';
    document.head.append(style);
  }
  const content = document.querySelector('.content');
  if (content) content.scrollTop = 0;
  await document.fonts.ready;
  // Let cover loads and CSS transitions finish before asking the OS compositor.
  await Promise.race([
    Promise.all(Array.from(document.querySelectorAll('.app img'), image => image.decode().catch(() => {}))),
    new Promise(resolve => setTimeout(resolve, 1000)),
  ]);
  await new Promise(resolve => setTimeout(resolve, 400));
}

const pages = [
  ['home.png', 'Home', [], [['.card-title', 'Night Drive'], ['.card-title', 'Midnight Radio']]],
  ['library.png', 'Your Library', [], [['h1', 'Your Library'], ['.track-title', 'Midnight Radio']]],
  ['search.png', 'Search', [['.header-search-input', null, 'Atlas Field']], [['h1', 'Search'], ['.search-summary'], ['#search-panel-local .track-title', 'Midnight Radio']]],
  ['playlists.png', 'Playlists', [], [['h1', 'Playlists'], ['.track-title', 'Night Drive']]],
  ['playlist.png', null, [['.track-title', 'Night Drive']], [['h1', 'Night Drive'], ['.track-title', 'Midnight Radio']]],
  ['flexible-playlists.png', 'Flexible Playlists', [], [['h1', 'Flexible Playlists'], ['.track-title', 'Atlas Set']]],
  ['settings.png', 'Settings', [['.settings-nav .nav-label', 'Playback']], [['.settings-panel[aria-label="Playback"] button[aria-busy="false"]', 'Refresh']]],
  ['cache-manager.png', null, [['.settings-nav .nav-label', 'Cache Manager']], [['.cache-manager .cache-composition']]],
];

const windowLookup = `
import AppKit
import CoreGraphics
let pid = Int(CommandLine.arguments[1])!
if CommandLine.arguments.last == "activate" {
    _ = NSRunningApplication(processIdentifier: Int32(pid))?.activate(options: [])
}
let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? []
for window in windows {
    guard window["kCGWindowOwnerPID"] as? Int == pid,
          window["kCGWindowLayer"] as? Int == 0,
          let bounds = window["kCGWindowBounds"] as? [String: NSNumber],
          bounds["Width"]?.intValue == ${width}, (bounds["Height"]?.intValue ?? 0) >= ${height},
          let id = window["kCGWindowNumber"] as? Int else { continue }
    if CommandLine.arguments.last == "activate", let x = bounds["X"], let y = bounds["Y"] {
        let point = CGPoint(x: x.doubleValue + 8, y: y.doubleValue + 44)
        CGWarpMouseCursorPosition(point)
        CGEvent(mouseEventSource: nil, mouseType: .mouseMoved, mouseCursorPosition: point, mouseButton: .left)?.post(tap: .cghidEventTap)
    }
    print(id)
    break
}
`;

async function stop(app) {
  if (!app || app.exitCode !== null || app.signalCode !== null || !app.pid) return;
  const exited = once(app, 'exit');
  app.kill();
  await Promise.race([exited, sleep(1500, undefined, { ref: false })]);
  if (app.exitCode === null && app.signalCode === null) {
    app.kill('SIGKILL');
    await exited;
  }
}

/** Capture the production Vue UI in the native macOS WebView. Return PNG basenames. */
export async function capturePages(outputDir) {
  if (process.platform !== 'darwin') throw new Error('Visual capture requires a macOS GUI session with Screen Recording permission.');
  outputDir = resolve(outputDir);
  const temporary = await realpath(await mkdtemp(join(tmpdir(), 'player-visual-')));
  let browser, app, appError;
  let appLog = '';
  try {
    const dist = join(temporary, 'dist');
    const home = join(temporary, 'home');
    const dataDir = join(home, 'Library', 'Application Support', identifier, 'data');
    await makeLibrary(dataDir);
    await checked('pnpm', ['exec', 'vite', 'build', '--outDir', dist]);
    const lookupSource = join(temporary, 'window.swift');
    const lookup = join(temporary, 'window-id');
    await writeFile(lookupSource, windowLookup);
    await checked('/usr/bin/swiftc', [lookupSource, '-o', lookup]);
    browser = await serve(dist);
    const executable = await buildNative();
    // Copy the isolated executable so later Cargo builds can replace their output.
    const binary = join(temporary, 'player');
    await copyFile(executable, binary);
    app = spawn(binary, { cwd: temporary, env: { ...process.env, HOME: home, CFFIXED_USER_HOME: home }, stdio: ['ignore', 'pipe', 'pipe'] });
    app.on('error', error => { appError = error; browser.close(); });
    app.on('exit', (code, signal) => {
      appError = new Error(`Native Player exited (${signal ?? code}).`);
      browser.close();
    });
    for (const stream of [app.stdout, app.stderr]) {
      stream.on('data', chunk => { appLog = `${appLog}${chunk}`.slice(-8000); });
    }
    await browser.run('Seeding the isolated native library', 'seed', dataDir, titles);
    await sleep(600);
    const { stdout } = await checked(lookup, [String(app.pid), 'activate']);
    const windowId = stdout.trim();
    if (!/^\d+$/.test(windowId)) throw new Error(`Could not find the isolated ${width}×${height} native window; an unlocked GUI session is required.`);

    await mkdir(outputDir, { recursive: true });
    for (const [filename, nav, actions, ready] of pages) {
      await browser.run(filename, 'navigate', nav, actions, ready);
      const path = join(temporary, filename);
      await checked('/usr/sbin/screencapture', ['-x', '-o', `-l${windowId}`, '-t', 'png', path]);
      // A tiny/missing PNG commonly means Screen Recording was denied.
      const png = await readFile(path);
      if (png.length < 1000 || png.subarray(1, 4).toString() !== 'PNG' || png.readUInt32BE(16) < width) {
        throw new Error(`Invalid window capture for ${filename}; check macOS Screen Recording permission.`);
      }
      await copyFile(path, join(outputDir, filename));
    }
    return pages.map(([filename]) => filename);
  } catch (error) {
    throw new Error([error.message, appError?.message, appLog.trim()].filter(Boolean).join('\n'), { cause: error });
  } finally {
    try { await stop(app); }
    finally {
      browser?.close();
      await rm(temporary, { recursive: true, force: true });
    }
  }
}
