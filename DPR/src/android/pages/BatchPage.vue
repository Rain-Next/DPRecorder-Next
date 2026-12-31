<script setup lang="ts">
import { ref } from 'vue';
import { call } from '../bridge';
import type { ChartEntry } from '../types';
import { errText, navigate, store, toast } from '../store';
import ExportSpecDialog from '../components/ExportSpecDialog.vue';

const picking = ref(false);
const busy = ref(false);
const showExportDialog = ref(false);

async function pickCharts() {
  if (picking.value) return;
  picking.value = true;
  try {
    const res = await call<{ entries: ChartEntry[]; rejected: { name: string; error: string }[] }>('pick.charts');
    if (res.entries.length) {
      const exist = new Set(store.batchCharts.map((c) => c.path));
      store.batchCharts.push(...res.entries.filter((c) => !exist.has(c.path)));
      toast(`已加入 ${res.entries.length} 张`, 'success');
    }
    if (res.rejected.length) {
      const first = res.rejected[0];
      toast(`拒绝 ${res.rejected.length} 张：${first?.name ?? ''}：${first?.error ?? ''}`, 'warning');
    }
  } catch (e) {
    toast(errText(e), 'error');
  } finally {
    picking.value = false;
  }
}

async function start(format: { width: number; height: number; fps: number }) {
  if (!store.batchCharts.length || busy.value) return;
  busy.value = true;
  try {
    const res = await call<{ state: typeof store.tasks }>('export.batch', {
      charts: store.batchCharts,
      width: format.width,
      height: format.height,
      fps: format.fps,
      clearFirst: true,
    });
    store.tasks = res.state;
    store.batchCharts = [];
    navigate('tasks');
    toast('已加入渲染队列', 'success');
  } catch (e) {
    toast(errText(e), 'error');
  } finally {
    busy.value = false;
  }
}
</script>

<template>
  <div class="m-page">
    <div class="m-topbar">
      <div class="m-topbar__title">批量渲染</div>
      <div class="m-topbar__spacer" />
      <v-btn size="small" variant="tonal" :disabled="!store.batchCharts.length" @click="store.batchCharts = []">清空</v-btn>
      <v-btn size="small" variant="tonal" color="primary" :loading="picking" @click="pickCharts">添加谱面</v-btn>
    </div>

    <div class="m-scroll">
      <div class="m-hint mb-2">
        选中的谱面共用渲染面板当前的配置；开始批量渲染会清掉旧的排队任务（正在渲染的那条不受影响），完成后跳到「任务」页。
      </div>

      <div v-if="!store.batchCharts.length" class="m-card m-muted" style="text-align: center; padding: 28px 12px">
        还没有选择谱面。点右上角「添加谱面」从系统文件选择器挑 .pez / .zip / .json / .pec。
      </div>

      <div v-for="(c, i) in store.batchCharts" :key="c.path" class="m-list-row">
        <div style="flex: 1; min-width: 0">
          <div class="text-body-2" style="white-space: nowrap; overflow: hidden; text-overflow: ellipsis">{{ c.name }}</div>
          <div class="m-muted">
            {{ c.diff || c.difficulty || '?' }}
            <template v-if="c.lvl > 0"> · Lv.{{ c.lvl }}</template>
            <template v-if="c.notes > 0"> · {{ c.notes }} 键</template>
          </div>
        </div>
        <v-btn size="small" variant="text" color="error" @click="store.batchCharts.splice(i, 1)">移除</v-btn>
      </div>
    </div>

    <div class="m-bottom">
      <span class="m-muted">已选 {{ store.batchCharts.length }} 张</span>
      <v-spacer />
      <v-btn size="small" variant="tonal" @click="navigate('render')">渲染配置</v-btn>
      <v-btn
        size="small"
        variant="flat"
        color="primary"
        :disabled="!store.batchCharts.length"
        :loading="busy"
        @click="showExportDialog = true"
      >
        开始批量渲染
      </v-btn>
    </div>

    <ExportSpecDialog
      v-model="showExportDialog"
      :initial="store.configState?.exportFormat ?? { width: 1920, height: 1080, fps: 60 }"
      @confirm="start"
    />
  </div>
</template>
