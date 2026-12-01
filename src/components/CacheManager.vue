<script setup lang="ts">
import { computed, nextTick, onMounted, ref } from 'vue';
import { invoke } from '@tauri-apps/api/core';
import { formatBytes } from '../utils/format';

interface CacheEntry { id: string; label: string; group: 'player' | 'plugin'; bytes: number; retainedReason?: string }
interface CacheUsage { entries: CacheEntry[]; totalBytes: number }

const usage = ref<CacheUsage | null>(null);
const loading = ref(false);
const error = ref('');
const clearing = ref(false);
const busy = computed(() => loading.value || clearing.value);
const pending = ref<{ id: string; label: string } | null>(null);
const dialog = ref<HTMLDialogElement | null>(null);
const refreshButton = ref<HTMLButtonElement | null>(null);
const clearError = ref('');
const notice = ref('');
const hasClearableCache = computed(() => usage.value?.entries.some(entry => entry.bytes > 0 && !entry.retainedReason));
const groups = computed(() => [
  { title: 'Player subsystems', entries: usage.value?.entries.filter(row => row.group === 'player') ?? [] },
  { title: 'Plugins', entries: usage.value?.entries.filter(row => row.group === 'plugin') ?? [] },
].filter(group => group.entries.length));
const segments = computed(() => groups.value.flatMap(group => group.entries));
const segmentColors = ['var(--color-accent)', '#6a91d2', '#b380bf', '#c69350', '#529c8c', '#cb7780'];
function segmentColor(id: string) {
  return segmentColors[segments.value.findIndex(entry => entry.id === id) % segmentColors.length];
}
const percentage = new Intl.NumberFormat(undefined, { style: 'percent', maximumFractionDigits: 1 });
function share(bytes: number, total: number) {
  const ratio = total ? bytes / total : 0;
  return ratio > 0 && ratio < 0.001 ? `<${percentage.format(0.001)}` : percentage.format(ratio);
}
async function readUsage() {
  loading.value = true;
  error.value = '';
  try { usage.value = await invoke<CacheUsage>('get_cache_usage'); }
  catch (cause) { error.value = `Could not read cache usage: ${String(cause)}`; }
  finally { loading.value = false; }
}
function refresh() {
  if (busy.value || pending.value) return;
  notice.value = '';
  clearError.value = '';
  return readUsage();
}
function requestClear(entry?: CacheEntry) {
  if (busy.value || pending.value || !dialog.value) return;
  pending.value = entry ? { id: entry.id, label: `${entry.label} cache` } : { id: 'all', label: 'all managed caches' };
  dialog.value.showModal();
}
function cancelClear() {
  pending.value = null;
  dialog.value?.close();
}
async function confirmClear() {
  const target = pending.value;
  if (!target || busy.value) return;
  clearing.value = true;
  cancelClear();
  clearError.value = '';
  error.value = '';
  notice.value = '';
  try {
    usage.value = await invoke<CacheUsage>('clear_cache', { target: target.id });
    notice.value = `Cleared ${target.label}.`;
  } catch (cause) {
    clearError.value = `Could not finish clearing ${target.label}: ${String(cause)}. Some files may already have been removed.`;
    await readUsage();
  } finally {
    clearing.value = false;
    await nextTick();
    refreshButton.value?.focus();
  }
}
onMounted(refresh);
</script>

<template>
  <div class="cache-manager">
    <Teleport defer to="#cache-header-actions"><div class="actions">
      <button ref="refreshButton" type="button" class="control-button" :disabled="busy" @click="refresh">Refresh</button>
      <button type="button" class="control-button" :disabled="busy || !hasClearableCache" @click="requestClear()">Clear all caches…</button>
    </div></Teleport>
    <p role="status">{{ loading ? 'Reading cache usage…' : clearing ? 'Clearing cache…' : usage ? `${notice} Total cache: ${formatBytes(usage.totalBytes)}`.trim() : '' }}</p>
    <p v-if="clearError" role="alert">{{ clearError }}</p>
    <p v-if="error" role="alert">{{ error }}{{ usage ? ' Showing the last inventory.' : '' }}</p>
    <template v-if="usage">
      <div class="cache-composition" role="img" :aria-label="`Cache breakdown: ${segments.map(entry => `${entry.label} ${share(entry.bytes, usage!.totalBytes)}`).join(', ')}`">
        <span v-for="entry in segments.filter(entry => entry.bytes > 0)" :key="entry.id"
          :style="{ flexGrow: entry.bytes, backgroundColor: segmentColor(entry.id) }"
          :title="`${entry.label}: ${formatBytes(entry.bytes)}`" aria-hidden="true" />
      </div>
      <p v-if="!usage.totalBytes">The cache is empty.</p>
      <section v-for="group in groups" :key="group.title">
        <h4>{{ group.title }}</h4>
        <ul><li v-for="entry in group.entries" :key="entry.id">
          <div class="entry-heading">
            <span class="entry-label"><span class="cache-swatch" :style="{ backgroundColor: segmentColor(entry.id) }" aria-hidden="true" /><span>{{ entry.label }}</span></span>
            <span class="amount">{{ formatBytes(entry.bytes) }} · {{ share(entry.bytes, usage.totalBytes) }}</span>
          </div>
          <p v-if="entry.retainedReason">{{ entry.retainedReason }}</p>
          <button v-else type="button" class="control-button" :disabled="busy || !entry.bytes" :aria-label="`Clear ${entry.label} cache`" @click="requestClear(entry)">Clear cache…</button>
        </li></ul>
      </section>
    </template>
    <dialog ref="dialog" aria-labelledby="cache-clear-title" aria-describedby="cache-clear-description" @cancel.prevent="cancelClear">
      <h4 id="cache-clear-title">Clear {{ pending?.label }}?</h4>
      <p id="cache-clear-description">This removes the selected cache files and cannot be undone.{{ pending?.id === 'all' ? ' Externally managed caches are kept.' : '' }}</p>
      <div class="actions">
        <button type="button" class="control-button" autofocus @click="cancelClear">Cancel</button>
        <button type="button" class="control-button" :disabled="busy" @click="confirmClear">{{ pending?.id === 'all' ? 'Clear all caches' : 'Clear cache' }}</button>
      </div>
    </dialog>
  </div>
</template>

<style scoped>
.entry-heading { display: grid; grid-template-columns: minmax(0, 1fr) auto; align-items: baseline; gap: var(--control-gap); }
h4, ul { margin: 0; }
p { color: var(--color-text-muted); margin: 0; }
.cache-manager { display: grid; gap: var(--space-3); }
.cache-composition { display: flex; height: 6px; border-radius: 999px; overflow: hidden; background: var(--color-border); }
.cache-composition > span { flex-basis: 0; min-width: 0; }
.entry-label { display: inline-flex; align-items: baseline; gap: var(--space-2); }
.entry-label > span:last-child { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.cache-swatch { display: inline-block; flex: 0 0 8px; height: 8px; border-radius: 50%; }
section + section { margin-top: var(--space-2); }
dialog p { margin-block: var(--space-3); }
ul { list-style: none; padding: 0; }
li { padding-block: var(--space-3); border-bottom: 1px solid var(--color-border); }
li > p { margin-top: var(--space-2); }
.amount { font-variant-numeric: tabular-nums; white-space: nowrap; }
.actions { display: flex; flex-wrap: wrap; gap: var(--control-gap); }
li > button { margin-top: var(--space-2); }
dialog { color: inherit; border: 1px solid var(--color-border); max-width: min(28rem, 85vw); }
dialog::backdrop { background: rgb(0 0 0 / 55%); }
</style>
