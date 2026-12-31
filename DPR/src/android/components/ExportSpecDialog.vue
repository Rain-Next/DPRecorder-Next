<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import type { ExportFormat } from '../types';

const props = defineProps<{
  modelValue: boolean;
  initial: ExportFormat;
}>();

const emit = defineEmits<{
  (e: 'update:modelValue', v: boolean): void;
  (e: 'confirm', f: ExportFormat): void;
}>();

const res = ref('');
const fpsText = ref('');
const error = ref('');

watch(
  () => props.modelValue,
  (open) => {
    if (open) {
      res.value = `${props.initial.width}x${props.initial.height}`;
      fpsText.value = String(props.initial.fps);
      error.value = '';
    }
  },
  { immediate: true },
);

function parseResolution(text: string): [number, number] | string {
  const s = text.trim();
  if (!s) return [1920, 1080];
  const parts = s.split(/[xX×]/);
  if (parts.length !== 2) return '分辨率格式应为 宽x高，例如 1920x1080';
  const w = Number((parts[0] ?? '').trim());
  const h = Number((parts[1] ?? '').trim());
  if (!Number.isInteger(w) || !Number.isInteger(h)) return '分辨率宽高必须是整数';
  if (w < 64 || h < 64 || w > 7680 || h > 4320) return '分辨率范围 64~7680 × 64~4320';
  if (w % 2 !== 0 || h % 2 !== 0) return '宽高必须为偶数（视频编码 YUV420 要求）';
  return [w, h];
}

function parseFps(text: string): number | string {
  const s = text.trim();
  if (!s) return 60;
  const n = Number(s);
  if (!Number.isInteger(n) || n < 1 || n > 240) return '帧率必须是 1~240 的整数';
  return n;
}

const preview = computed(() => {
  const r = parseResolution(res.value);
  const f = parseFps(fpsText.value);
  if (typeof r === 'string' || typeof f === 'string') return '';
  return `${r[0]}×${r[1]} @ ${f} FPS`;
});

function confirm() {
  const r = parseResolution(res.value);
  if (typeof r === 'string') {
    error.value = r;
    return;
  }
  const f = parseFps(fpsText.value);
  if (typeof f === 'string') {
    error.value = f;
    return;
  }
  emit('confirm', { width: r[0], height: r[1], fps: f });
  emit('update:modelValue', false);
}
</script>

<template>
  <v-dialog :model-value="modelValue" max-width="440" @update:model-value="emit('update:modelValue', $event)">
    <v-card class="m-dialog-card">
      <v-card-title class="text-body-1 py-2 px-3">导出参数</v-card-title>
      <v-card-text class="pa-3">
        <div class="m-hint mb-2">留空默认 1920×1080 · 60 FPS；宽高需为偶数，范围 64~7680 × 64~4320。</div>
        <v-text-field
          v-model="res"
          label="分辨率"
          density="compact"
          variant="outlined"
          hide-details
          placeholder="1920x1080"
          class="mb-3"
        />
        <v-text-field
          v-model="fpsText"
          label="帧率（FPS）"
          density="compact"
          variant="outlined"
          hide-details
          placeholder="60"
        />
        <div v-if="error" class="text-error text-caption mt-2">{{ error }}</div>
        <div v-else-if="preview" class="m-muted mt-2">将按 {{ preview }} 导出</div>
      </v-card-text>
      <v-card-actions class="px-3 pb-3">
        <v-spacer />
        <v-btn variant="text" @click="emit('update:modelValue', false)">取消</v-btn>
        <v-btn variant="flat" color="primary" @click="confirm">确认</v-btn>
      </v-card-actions>
    </v-card>
  </v-dialog>
</template>
