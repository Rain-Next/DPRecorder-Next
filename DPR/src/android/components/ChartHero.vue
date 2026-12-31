<script setup lang="ts">
import { ref, watch } from 'vue';
import type { ChartEntry } from '../types';
import { loadImageDataUrl } from '../store';

const props = defineProps<{
  chart: ChartEntry | null;
  height?: number;
}>();

const emit = defineEmits<{ (e: 'pick'): void }>();

const cover = ref('');
watch(
  () => props.chart?.illustrationPath,
  async (path) => {
    cover.value = await loadImageDataUrl(path);
  },
  { immediate: true },
);
</script>

<template>
  <div
    class="m-hero"
    :style="{
      height: (height ?? 118) + 'px',
      backgroundImage: cover ? `url('${cover}')` : undefined,
    }"
    @click="emit('pick')"
  >
    <div class="m-hero__shade" />
    <div class="m-hero__text">
      <template v-if="chart">
        <div class="m-hero__name">{{ chart.name || chart.path.split(/[\\/]/).pop() }}</div>
        <div class="m-hero__meta">
          {{ chart.diff || chart.difficulty || '?' }}
          <template v-if="chart.lvl > 0"> · Lv.{{ chart.lvl }}</template>
          <template v-if="chart.composer"> · {{ chart.composer }}</template>
          <template v-if="chart.charter"> · 谱师 {{ chart.charter }}</template>
          <template v-if="chart.notes > 0"> · {{ chart.notes }} 键</template>
          <template v-if="chart.warnings?.length"> · ⚠ {{ chart.warnings.length }}</template>
        </div>
      </template>
      <template v-else>
        <div class="m-hero__name">选择谱面</div>
        <div class="m-hero__meta">点这里从系统文件选择器选 .pez / .zip / .json / .pec</div>
      </template>
    </div>
  </div>
</template>
