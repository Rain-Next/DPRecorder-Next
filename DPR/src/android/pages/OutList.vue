<script setup lang="ts">
import { onMounted, ref } from 'vue';
import { call } from '../bridge';
import type { OutFile } from '../types';
import { errText, store, toast } from '../store';

const props = defineProps<{
  kind?: 'pez' | 'dirs' | 'mp4' | 'all';
  hint?: string;
  limit?: number;
}>();

const emit = defineEmits<{ (e: 'deleted', file: OutFile): void }>();

const items = ref<OutFile[]>([]);
const loading = ref(false);

async function refresh() {
  loading.value = true;
  try {
    const list = await call<OutFile[]>('outputs.list', { kind: props.kind ?? 'all' });
    items.value = props.limit ? list.slice(0, props.limit) : list;
  } catch (e) {
    toast(errText(e), 'error');
  } finally {
    loading.value = false;
  }
}

async function remove(f: OutFile) {
  try {
    await call('outputs.delete', { path: f.path });
    items.value = items.value.filter((x) => x.path !== f.path);
    emit('deleted', f);
    toast(`已删除 ${f.name}`, 'success');
  } catch (e) {
    toast(errText(e), 'error');
  }
}

onMounted(() => void refresh());
defineExpose({ refresh });
</script>

<template>
  <div class="m-section">
    <div class="m-section__head" style="cursor: default">
      <div class="m-section__title">输出 · {{ (store.chartOutDir || store.outDir) }}</div>
      <v-btn size="x-small" variant="text" :loading="loading" @click="refresh">刷新</v-btn>
    </div>
    <div class="m-section__body">
      <div v-if="!items.length" class="m-muted">{{ hint || '还没有生成过文件' }}</div>
      <div v-for="f in items" :key="f.path" class="m-list-row">
        <div style="flex: 1; min-width: 0">
          <div class="text-body-2" style="overflow: hidden; text-overflow: ellipsis; white-space: nowrap">{{ f.name }}</div>
          <div class="m-muted">{{ f.displayPath }}</div>
        </div>
        <v-btn size="x-small" variant="text" color="error" @click="remove(f)">删除</v-btn>
      </div>
    </div>
  </div>
</template>
