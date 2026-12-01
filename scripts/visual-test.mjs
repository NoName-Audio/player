import { mkdir, copyFile, access } from 'node:fs/promises';
import { resolve, join } from 'node:path';
import { execFileSync } from 'node:child_process';
import { parseArgs } from 'node:util';
import { capturePages } from './visual-capture.mjs';

const { values } = parseArgs({ options: {
  update: { type: 'boolean' },
  threshold: { type: 'string', default: '16' },
  baseline: { type: 'string', default: 'tests/visual-baseline' },
  output: { type: 'string', default: 'visual-results' },
} });
const threshold = Number(values.threshold);
if (!values.threshold.trim() || !Number.isFinite(threshold) || threshold < 0 || threshold > Math.sqrt(3) * 255) {
  throw new Error('Threshold must be between 0 and √3 × 255');
}
const baseline = resolve(values.baseline);
const output = resolve(values.output);
const current = join(output, 'current');
const diff = join(output, 'diff');
if ([current, diff].includes(baseline)) throw new Error('Use separate baseline and output directories');
await mkdir(current, { recursive: true });
const screenshots = (await capturePages(current)).sort();
if (!screenshots.length) throw new Error('No screenshots captured');
if (values.update) {
  await mkdir(baseline, { recursive: true });
  for (const name of screenshots) await copyFile(join(current, name), join(baseline, name));
  console.log(`Updated ${screenshots.length} baselines in ${baseline}`);
} else {
  await mkdir(diff, { recursive: true });
  for (const name of screenshots) {
    const before = join(baseline, name);
    try { await access(before); }
    catch { console.error(`${name}: missing baseline; run with --update to approve it`); process.exitCode = 1; continue; }
    const delta = join(diff, name);
    let result;
    try {
      result = JSON.parse(execFileSync(process.env.PYTHON || 'python3', [
        new URL('./visual-diff.py', import.meta.url).pathname, before, join(current, name), delta, '--threshold', String(threshold),
      ], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'] }));
    } catch (error) {
      console.error(`${name}: comparison failed (${error.message})`);
      process.exitCode = 1;
      continue;
    }
    console.log(`${name}: ${result.changedPixels}/${result.totalPixels} changed${result.changedPixels ? ` — ${delta}` : ''}`);
    if (result.changedPixels) process.exitCode = 1;
  }
}
