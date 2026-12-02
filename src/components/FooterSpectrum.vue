<script setup lang="ts">
import { onMounted, onUnmounted, ref } from 'vue';

const props = defineProps<{ levels: number[]; gain: number }>();
const canvas = ref<HTMLCanvasElement>();
const frameMs = 1000 / 30;
let frame = 0;
let observer: ResizeObserver | undefined;

onMounted(() => {
  const element = canvas.value!;
  const ctx = element.getContext('2d');
  if (!ctx) return;

  const heights = new Float32Array(props.levels.length);
  let width = 0;
  let height = 0;
  let nextFrame = 0;
  let lastFrame = 0;
  let color = '';
  let gradient: CanvasGradient | undefined;
  observer = new ResizeObserver(([entry]) => {
    ({ width, height } = entry.contentRect);
    const scale = window.devicePixelRatio || 1;
    element.width = Math.round(width * scale);
    element.height = Math.round(height * scale);
    ctx.setTransform(scale, 0, 0, scale, 0, 0);
    gradient = undefined;
  });
  observer.observe(element);

  function draw(now: number) {
    frame = requestAnimationFrame(draw);
    if (now + 1 < nextFrame || !width || !height || !ctx) return;
    const elapsed = lastFrame ? now - lastFrame : frameMs;
    lastFrame = now;
    nextFrame = Math.max(now - 1, nextFrame) + frameMs;
    const mix = 1 - Math.exp(-elapsed / 45);
    const accent = getComputedStyle(element).color;
    if (!gradient || accent !== color) {
      color = accent;
      gradient = ctx.createLinearGradient(0, 0, 0, height);
      gradient.addColorStop(0, 'transparent');
      gradient.addColorStop(1, color);
    }
    ctx.clearRect(0, 0, width, height);
    ctx.fillStyle = gradient;
    const step = width / heights.length;
    const barWidth = Math.max(0, step - 3);
    for (let i = 0; i < heights.length; i++) {
      const target = Math.min(1, (props.levels[i] ?? 0) * props.gain);
      heights[i] += (target - heights[i]) * mix;
      const barHeight = heights[i] * height;
      ctx.fillRect(i * step, height - barHeight, barWidth, barHeight);
    }
  }
  frame = requestAnimationFrame(draw);
});

onUnmounted(() => {
  cancelAnimationFrame(frame);
  observer?.disconnect();
});
</script>

<template>
  <canvas ref="canvas" aria-hidden="true" />
</template>
