<script setup lang="ts">
import { computed, reactive, ref } from 'vue';
import { call } from '../bridge';
import type { ExportTask, TasksState } from '../types';
import { errText, formatSeconds, navigate, setClipboard, store, toast } from '../store';

const expanded = reactive<Record<string, boolean>>({});
const selected = ref<Set<string>>(new Set());
const removeTargets = ref<string[] | null>(null);
const cancelTargets = ref<string[] | null>(null);
const outputTask = ref<ExportTask | null>(null);

const tasks = computed(() => store.tasks.tasks ?? []);

function isRunning(t: ExportTask): boolean {
  return t.status === 'RUNNING' || t.status === 'LOADING' || t.status === 'QUEUED';
}

function toggleSelected(id: string) {
  const next = new Set(selected.value);
  if (next.has(id)) next.delete(id);
  else next.add(id);
  selected.value = next;
}

function statusLabel(t: ExportTask): string {
  switch (t.status) {
    case 'QUEUED':
      return '等待中…';
    case 'LOADING':
      return '加载中…';
    case 'RUNNING': {
      if (t.muxing) return '混音中…';
      const pct = t.total > 0 ? (t.frame * 100) / t.total : 0;
      return `渲染中 (${pct.toFixed(2)}%) · ${t.frame}/${t.total}`;
    }
    case 'DONE': {
      const elapsed = t.finishedAt > t.createdAt ? (t.finishedAt - t.createdAt) / 1000 : 0;
      return elapsed > 0.5 ? `已完成，耗时 ${formatSeconds(elapsed)}` : '已完成';
    }
    case 'CANCELED':
      return '已取消';
    case 'FAILED':
      return '失败';
    default:
      return t.status;
  }
}

function statusColor(t: ExportTask): string {
  if (t.status === 'DONE') return 'success';
  if (t.status === 'FAILED') return 'error';
  if (t.status === 'CANCELED') return 'grey';
  return 'primary';
}

async function refresh() {
  try {
    store.tasks = await call<TasksState>('tasks.state');
  } catch {
    /* 下次轮询 */
  }
}

async function cancelOne(t: ExportTask, deleteFile = false) {
  try {
    await call('tasks.cancel', { id: t.id });
    if (deleteFile && t.outputUri) await call('tasks.deleteOutput', { id: t.id });
    await refresh();
  } catch (e) {
    toast(errText(e), 'error');
  }
}

async function retry(t: ExportTask) {
  try {
    store.tasks = await call<TasksState>('tasks.retry', { id: t.id });
    toast('已重新排进渲染队列', 'success');
  } catch (e) {
    toast(errText(e), 'error');
  }
}

function requestRemove(ids: string[]) {
  if (ids.length) removeTargets.value = ids;
}

async function doRemove(deleteFile: boolean) {
  const ids = removeTargets.value ?? [];
  removeTargets.value = null;
  try {
    for (const id of ids) {
      const t = tasks.value.find((x) => x.id === id);
      if (t && isRunning(t)) await call('tasks.cancel', { id });
      store.tasks = await call<TasksState>('tasks.remove', { id, deleteOutput: deleteFile });
    }
    selected.value = new Set([...selected.value].filter((id) => !ids.includes(id)));
    await refresh();
  } catch (e) {
    toast(errText(e), 'error');
  }
}

function requestCancel(ids: string[]) {
  if (!ids.length) return;
  const running = ids.some((id) => {
    const t = tasks.value.find((x) => x.id === id);
    return t && (t.status === 'RUNNING' || t.status === 'LOADING');
  });
  if (running) cancelTargets.value = ids;
  else void doCancel(ids, false);
}

async function doCancel(ids: string[], deleteFile: boolean) {
  cancelTargets.value = null;
  try {
    for (const id of ids) {
      await call('tasks.cancel', { id });
      if (deleteFile) await call('tasks.deleteOutput', { id });
    }
    await refresh();
  } catch (e) {
    toast(errText(e), 'error');
  }
}

async function openOutput(t: ExportTask) {
  try {
    await call('tasks.openOutput', { uri: t.outputUri });
  } catch (e) {
    toast(errText(e), 'error');
  }
}

async function deleteTiny(t: ExportTask) {
  try {
    store.tasks = await call<TasksState>('tasks.deleteOutput', { id: t.id });
    outputTask.value = null;
    toast('已删除残缺的输出文件', 'success');
  } catch (e) {
    toast(errText(e), 'error');
  }
}

function outputBody(t: ExportTask): string {
  if (t.error) return t.error;
  const lines = [
    `状态：${statusLabel(t)}`,
    `谱面：${t.chart.path}`,
  ];
  if (t.outputDisplay) lines.push(`输出：${t.outputDisplay}`);
  if (t.total > 0) lines.push(`帧数：${t.frame}/${t.total}`);
  if (t.spec) lines.push(`规格：${t.spec.width}×${t.spec.height} @ ${t.spec.fps} FPS`);
  if (t.warning) lines.push(`警告：${t.warning}`);
  lines.push('', '（安卓端不保留渲染过程的完整日志，这里只显示失败原因与任务信息）');
  return lines.join('\n');
}

async function copyOutputText(t: ExportTask) {
  await setClipboard(outputBody(t));
  toast('已复制到剪贴板', 'success');
}
</script>

<template>
  <div class="m-page">
    <div class="m-topbar">
      <div class="m-topbar__title">任务</div>
      <span class="m-muted">{{ tasks.length }} 条</span>
      <div class="m-topbar__spacer" />
      <v-btn size="small" variant="text" @click="navigate('batch')">批量</v-btn>
      <v-btn
        size="small"
        variant="text"
        :disabled="!tasks.some((t) => t.status === 'DONE' || t.status === 'FAILED' || t.status === 'CANCELED')"
        @click="call('tasks.clearFinished').then(() => refresh()).catch((e) => toast(errText(e), 'error'))"
      >
        清理已完成
      </v-btn>
    </div>

    <div class="m-scroll">
      <div v-if="!tasks.length" class="m-card m-muted" style="text-align: center; padding: 28px 12px">（暂无任务）</div>

      <div v-for="t in tasks" :key="t.id" class="m-list-row" style="flex-direction: column; align-items: stretch; gap: 4px">
        <div class="m-row">
          <input
            type="checkbox"
            :checked="selected.has(t.id)"
            style="width: 16px; height: 16px"
            @change="toggleSelected(t.id)"
          />
          <div style="flex: 1; min-width: 0; cursor: pointer" @click="expanded[t.id] = !expanded[t.id]">
            <div class="m-row" style="gap: 6px">
              <span class="text-body-2" style="flex: 1; overflow: hidden; text-overflow: ellipsis; white-space: nowrap">
                {{ t.chart.name }}
              </span>
              <v-chip size="x-small" :color="statusColor(t)" variant="flat">{{ t.status }}</v-chip>
              <v-icon size="16" color="grey">{{ expanded[t.id] ? 'mdi-chevron-up' : 'mdi-chevron-down' }}</v-icon>
            </div>
            <div class="m-muted">{{ statusLabel(t) }}</div>
          </div>
        </div>

        <v-progress-linear
          v-if="t.status === 'RUNNING' || t.status === 'LOADING' || t.status === 'QUEUED'"
          :model-value="t.total > 0 ? (t.frame * 100) / t.total : 0"
          color="primary"
          height="4"
        />

        <div v-if="expanded[t.id]" class="mt-1">
          <div class="m-muted">谱面：{{ t.chart.path }}</div>
          <div v-if="t.outputDisplay" class="m-muted">输出：{{ t.outputDisplay }}</div>
          <div v-if="t.error" class="text-error text-caption">失败原因：{{ t.error }}</div>
          <div v-if="t.warning" class="text-warning text-caption">警告：{{ t.warning }}</div>
          <div class="m-muted">
            规格：{{ t.spec.width }}×{{ t.spec.height }} @ {{ t.spec.fps }} FPS · {{ t.total || 0 }} 帧
          </div>
        </div>

        <div class="m-row" style="justify-content: flex-end">
          <v-btn
            v-if="t.status === 'QUEUED' || t.status === 'LOADING' || t.status === 'RUNNING'"
            size="x-small"
            variant="tonal"
            @click="requestCancel([t.id])"
          >取消</v-btn>
          <v-btn
            v-if="t.status === 'FAILED' || t.status === 'CANCELED'"
            size="x-small"
            variant="tonal"
            @click="retry(t)"
          >重试</v-btn>
          <v-btn
            v-if="t.status === 'DONE' && t.outputUri"
            size="x-small"
            variant="tonal"
            color="success"
            @click="openOutput(t)"
          >打开成品</v-btn>
          <v-btn size="x-small" variant="text" @click="outputTask = t">输出</v-btn>
          <v-btn size="x-small" variant="text" color="error" @click="requestRemove([t.id])">移除</v-btn>
        </div>
      </div>
    </div>

    <div class="m-bottom">
      <span class="m-muted">已选 {{ selected.size }} 项</span>
      <v-btn size="x-small" variant="text" :disabled="!tasks.length" @click="selected = new Set(tasks.map((t) => t.id))">全选</v-btn>
      <v-btn size="x-small" variant="text" :disabled="!tasks.length" @click="selected = new Set(tasks.map((t) => t.id).filter((id) => !selected.has(id)))">反选</v-btn>
      <v-btn size="x-small" variant="text" :disabled="!selected.size" @click="requestCancel([...selected])">取消</v-btn>
      <v-btn size="x-small" variant="text" :disabled="!selected.size" @click="requestRemove([...selected])">移除</v-btn>
      <v-btn size="x-small" variant="text" :disabled="!selected.size" @click="selected = new Set()">取消选择</v-btn>
    </div>

    <v-dialog :model-value="removeTargets !== null" max-width="420" @update:model-value="removeTargets = null">
      <v-card class="m-dialog-card">
        <v-card-title class="text-body-1 py-2 px-3">移除任务</v-card-title>
        <v-card-text class="pa-3">
          <div>确认移除选中的 {{ removeTargets?.length ?? 0 }} 条任务？</div>
          <div class="m-muted mt-1">正在渲染的任务会先被取消。输出文件也一并移除吗？</div>
        </v-card-text>
        <v-card-actions class="px-3 pb-3">
          <v-btn variant="text" @click="removeTargets = null">取消</v-btn>
          <v-spacer />
          <v-btn variant="tonal" @click="doRemove(false)">仅移除任务</v-btn>
          <v-btn variant="flat" color="error" @click="doRemove(true)">任务和文件都移除</v-btn>
        </v-card-actions>
      </v-card>
    </v-dialog>

    <v-dialog :model-value="cancelTargets !== null" max-width="420" @update:model-value="cancelTargets = null">
      <v-card class="m-dialog-card">
        <v-card-title class="text-body-1 py-2 px-3">取消</v-card-title>
        <v-card-text class="pa-3">
          有正在渲染的任务，取消后要移除已经渲染出来的视频文件吗？
        </v-card-text>
        <v-card-actions class="px-3 pb-3">
          <v-btn variant="text" @click="cancelTargets = null">关闭</v-btn>
          <v-spacer />
          <v-btn variant="tonal" @click="doCancel(cancelTargets ?? [], false)">仅取消</v-btn>
          <v-btn variant="flat" color="error" @click="doCancel(cancelTargets ?? [], true)">取消并移除文件</v-btn>
        </v-card-actions>
      </v-card>
    </v-dialog>

    <v-dialog :model-value="outputTask !== null" max-width="560" @update:model-value="outputTask = null">
      <v-card v-if="outputTask" class="m-dialog-card">
        <v-card-title class="text-body-1 py-2 px-3">输出</v-card-title>
        <v-card-text class="pa-3">
          <pre class="m-output-box">{{ outputBody(outputTask) }}</pre>
        </v-card-text>
        <v-card-actions class="px-3 pb-3">
          <v-btn
            v-if="outputTask.status === 'FAILED' || outputTask.status === 'CANCELED'"
            variant="text"
            color="error"
            @click="deleteTiny(outputTask)"
          >删除残缺输出</v-btn>
          <v-spacer />
          <v-btn variant="text" @click="copyOutputText(outputTask)">复制输出</v-btn>
          <v-btn variant="flat" color="primary" @click="outputTask = null">关闭</v-btn>
        </v-card-actions>
      </v-card>
    </v-dialog>
  </div>
</template>

<style scoped>
.m-output-box {
  margin: 0;
  max-height: 240px;
  overflow: auto;
  padding: 10px;
  background: #101014;
  border: 1px solid rgba(255, 255, 255, 0.1);
  color: #c8c8d2;
  font-size: 12px;
  line-height: 18px;
  white-space: pre-wrap;
  word-break: break-all;
}
</style>
