<script setup lang="ts">
import AppIcon from './AppIcon.vue';
import { onUnmounted, ref, watch } from 'vue';
import type { UiContribution } from '../plugins/types';
const props = defineProps<{
  beat: number;
  motionEnabled: boolean;
  pluginPages: UiContribution[];
  activeNav: string;
  playlistTab: "regular" | "smart";
  open: boolean;
  syncActive: boolean;
  peersCount: number;
  updateAvailable: boolean;
}>();

const sidebar = ref<HTMLElement>();
let animation: Animation | undefined;
let lastBeat = 0;
let direction = 1;
onUnmounted(() => animation?.cancel());

watch(() => props.motionEnabled, enabled => {
  if (enabled) return;
  animation?.cancel();
  lastBeat = 0;
});

watch(() => props.beat, () => {
  if (!props.motionEnabled || document.hidden) return;
  const now = performance.now();
  const interval = now - lastBeat;
  const duration = lastBeat && interval >= 240 && interval <= 1000 ? interval : 500;
  lastBeat = now;
  const item = sidebar.value?.querySelector('.nav-item:hover')
    ?? sidebar.value?.querySelector('.nav-item:focus-visible');
  const icon = item?.querySelector(':scope > .app-icon');
  if (!icon) return;
  animation?.cancel();
  direction *= -1;
  animation = icon.animate([
    { transform: `rotate(${-direction * 8}deg) scale(1.2, 1.08)`, easing: 'ease-out' },
    { transform: 'translateY(-10px) scale(1.2)', easing: 'ease-in' },
    { transform: `rotate(${direction * 8}deg) scale(1.2, 1.08)` },
  ], duration);
});

function stopIconJump(event: FocusEvent | PointerEvent) {
  const icon = (animation?.effect as KeyframeEffect | null)?.target;
  const item = icon?.closest('.nav-item');
  if (item?.contains(event.target as Node) && !item.contains(event.relatedTarget as Node | null)) {
    animation?.cancel();
  }
}

const emit = defineEmits<{
  navigatePlugin: [route: string];
  close: [];
  navigateHome: [];
  navigateSearch: [];
  navigateLibrary: [];
  navigatePlaylists: [];
  navigateSmartPlaylists: [];
  navigateDiscovery: [];
  navigateSettings: [];
}>();
</script>

<template>
  <aside :ref="el => { sidebar = el as HTMLElement | undefined }" class="sidebar" :class="{ 'sidebar-open': open }" @pointerout="stopIconJump" @focusout="stopIconJump">
    <div class="sidebar-mobile-header">
      <button class="icon-btn sidebar-close-btn" @click="emit('close')" aria-label="Close menu">
        <AppIcon name="close" :size="22" />
      </button>
    </div>

    <nav>
      <a class="nav-item" :class="{ active: activeNav === 'home' }" @click.prevent="emit('navigateHome')" href="#">
        <AppIcon name="home" :size="22" />
        Home
      </a>
      <a class="nav-item" :class="{ active: activeNav === 'search' }" @click.prevent="emit('navigateSearch')" href="#">
        <AppIcon name="search" :size="22" />
        Search
      </a>
      <a class="nav-item" :class="{ active: activeNav === 'library' }" @click.prevent="emit('navigateLibrary')" href="#">
        <AppIcon name="library" :size="22" />
        Your Library
      </a>
      <a class="nav-item" :class="{ active: activeNav === 'playlists' }" @click.prevent="emit('navigatePlaylists')" href="#">
        <AppIcon name="playlist" :size="22" />
        Playlists
      </a>
      <a class="nav-item" :class="{ active: activeNav === 'playlists' && playlistTab === 'smart' }" @click.prevent="emit('navigateSmartPlaylists')" href="#">
        <AppIcon name="smart-playlist" :size="22" />
        Flexible Playlists
      </a>
    </nav>

    <div class="sidebar-divider" />

    <nav>
      <a class="nav-item" :class="{ active: activeNav === 'discovery' }" @click.prevent="emit('navigateDiscovery')" href="#">
        <AppIcon name="network" :size="22" />
        Devices
        <span v-if="syncActive" class="nav-sync-spinner" aria-label="Sync in progress" />
        <span v-else-if="peersCount" class="peer-badge">{{ peersCount }}</span>
      </a>
    </nav>
    <nav v-if="pluginPages.length" aria-label="Plugins"><a v-for="page in pluginPages" :key="page.key" class="nav-item" href="#" :class="{ active: activeNav === `plugins/${page.pluginId}/${page.id}` }" @click.prevent="emit('navigatePlugin', `plugins/${page.pluginId}/${page.id}`)"><AppIcon name="settings" :size="22" />{{ page.label }}</a></nav>
    <nav class="sidebar-settings">
      <a class="nav-item" :class="{ active: activeNav === 'settings' || activeNav.startsWith('settings/') || activeNav === 'about' }" href="#" @click.prevent="emit('navigateSettings')">
        <AppIcon name="settings" :size="22" />
        Settings
        <span v-if="updateAvailable" class="peer-badge" aria-label="Update available"><AppIcon name="update-available" :size="12" /></span>
      </a>
    </nav>
  </aside>
</template>

<style scoped>
.sidebar {
  grid-row: 1 / 2;
  background: var(--color-bg);
  border-right: 1px solid color-mix(in srgb, var(--color-shadow) 20%, transparent);
  padding: var(--space-5) var(--space-2);
  display: flex;
  flex-direction: column;
  gap: var(--space-2);
  overflow-y: auto;
}
.sidebar-settings { margin-top: auto; padding-top: var(--space-6); }
.sidebar::-webkit-scrollbar { display: none; }

.nav-item {
  display: flex;
  align-items: center;
  gap: var(--space-4);
  padding: var(--space-2) var(--space-3);
  min-height: 40px;
  border-radius: 6px;
  color: var(--color-text-muted);
  text-decoration: none;
  font-size: var(--fs-nav);
  font-weight: 600;
  cursor: pointer;
  transition: color .12s;
  user-select: none;
  position: relative;
}
.nav-item:hover { color: var(--color-text); }
.nav-item:focus-visible { outline: 2px solid var(--color-accent); outline-offset: -2px; }
.nav-item.active { color: var(--color-text); }

.peer-badge {
  margin-left: auto;
  background: var(--color-accent);
  color: var(--color-on-accent);
  font-size: var(--fs-eyebrow);
  font-weight: 700;
  width: 18px;
  height: 18px;
  border-radius: 9px;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 0;
}
.nav-sync-spinner {
  box-sizing: border-box;
  margin-left: auto;
  width: 18px;
  height: 18px;
  border: 2px solid var(--color-border-strong);
  border-top-color: var(--color-accent);
  border-radius: 50%;
  animation: spin 0.75s linear infinite;
  flex-shrink: 0;
}

.sidebar-divider {
  height: 1px;
  background: var(--color-border);
  margin: var(--space-2) var(--space-3);
}

.icon-btn {
  background: none;
  border: none;
  color: var(--color-text-muted);
  cursor: pointer;
  padding: var(--space-1);
  display: flex;
  align-items: center;
  justify-content: center;
  position: relative;
  border-radius: 4px;
  transition: color .1s;
}
.icon-btn:hover { color: var(--color-text); }

.mobile-nav-overlay { display: none; }
.sidebar-mobile-header { display: none; }

@keyframes spin {
  to { transform: rotate(360deg); }
}

@media (max-width: 768px) {
  .sidebar {
    position: fixed;
    top: 0;
    left: 0;
    bottom: 0;
    width: 260px;
    z-index: 400;
    flex-direction: column;
    padding: 0 0 var(--space-6);
    padding-top: env(safe-area-inset-top);
    gap: 0;
    overflow-x: hidden;
    overflow-y: auto;
    border-bottom: none;
    border-right: 1px solid var(--color-border);
    background: var(--color-bg-elevated);
    transform: translateX(-100%);
    transition: transform 0.28s cubic-bezier(0.4, 0, 0.2, 1);
  }
  .sidebar.sidebar-open {
    transform: translateX(0);
  }
  .sidebar-mobile-header {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    padding: var(--space-3) var(--space-3) var(--space-1);
    flex-shrink: 0;
  }
  .sidebar-close-btn {
    color: var(--color-text-muted);
    padding: var(--space-2);
  }
  .sidebar nav {
    display: flex;
    flex-direction: column;
    gap: var(--space-half);
    padding: var(--space-1) var(--space-2);
    width: 100%;
  }
  .sidebar .sidebar-divider { display: block; }
  .nav-item {
    gap: var(--space-3);
    padding: var(--space-3) var(--space-4);
    font-size: var(--fs-nav);
    white-space: nowrap;
    flex-shrink: 0;
    border-radius: 6px;
  }
  .nav-item > svg {
    width: 20px;
    height: 20px;
  }
}

@media (max-width: 480px) {
  .nav-item > svg {
    width: 18px;
    height: 18px;
  }
  .nav-item {
    padding: var(--space-3) var(--space-3);
    font-size: var(--fs-nav);
  }
}
</style>
