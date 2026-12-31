<script setup lang="ts">
/**
 * 集群渲染：主节点把谱面任务分发给局域网内多个工作节点（桌面端 DPRecorder-Next / 安卓 DPRecorder-Next），
 * 各节点用本机引擎渲染后回传成片，主节点汇总落盘。版式沿用 DPR 原生页面骨架。
 */
import { computed, onMounted, onUnmounted, reactive, ref } from 'vue';
import { useI18n } from 'vue-i18n';
import { invoke } from '@tauri-apps/api/core';
import { toast, toastError } from '@/common';
import { finishPageLoad } from '@/pageLoad';
import CfgField from '@/components/CfgField.vue';
import PhiGroup from '@/components/PhiGroup.vue';
import PhiSection from '@/components/PhiSection.vue';

const { t } = useI18n();

interface ClusterConfig {
  name: string;
  port: number;
  outputDir: string;
}

interface ClusterTask {
  id: string;
  name: string;
  chartPath: string;
  status: string;
  workerId: string;
  workerName: string;
  progress: number;
  output: string;
  message: string;
  attempts: number;
}

interface ClusterWorker {
  id: string;
  name: string;
  platform: string;
  online: boolean;
  taskId: string;
  taskName: string;
  progress: number;
  lastSeen: number;
}

interface ClusterView {
  masterRunning: boolean;
  workerRunning: boolean;
  config: ClusterConfig;
  port: number;
  addresses: string[];
  resolvedOutputDir: string;
  tasks: ClusterTask[];
  workers: ClusterWorker[];
  masterUrl: string;
  workerName: string;
  workerId: string;
  workerTask: ClusterTask | null;
  workerProgress: number;
  workerMessage: string;
  error: string;
}

const DEFAULT_PORT = 1017;

const view = ref<ClusterView | null>(null);
const busy = ref(false);
const dirty = ref(false);
const workerDirty = ref(false);
const form = reactive<ClusterConfig>({ name: '', port: DEFAULT_PORT, outputDir: '' });
const workerForm = reactive({ masterUrl: '', name: '' });
const newChart = ref('');

let timer: number | undefined;

function applyView(next: ClusterView) {
  view.value = next;
  if (!dirty.value) {
    form.name = next.config.name;
    form.port = next.config.port;
    form.outputDir = next.config.outputDir;
  }
  if (!workerDirty.value) {
    if (!workerForm.masterUrl) workerForm.masterUrl = next.masterUrl;
    workerForm.name = next.workerName;
  }
}

async function refresh() {
  try {
    const next = await invoke<ClusterView>('cluster_state');
    if (next) applyView(next);
  } catch {
    // 忽略轮询错误
  }
}

function markDirty() {
  dirty.value = true;
}

async function toggleMaster() {
  if (!view.value) return;
  busy.value = true;
  try {
    if (view.value.masterRunning) {
      applyView(await invoke<ClusterView>('cluster_stop_master'));
      toast(t('cl-master-stopped'), 'info');
    } else {
      applyView(
        await invoke<ClusterView>('cluster_start_master', {
          config: { name: form.name, port: Number(form.port) || DEFAULT_PORT, outputDir: form.outputDir },
        }),
      );
      dirty.value = false;
      toast(t('cl-master-started'), 'success');
    }
  } catch (e) {
    toastError(e);
    await refresh();
  } finally {
    busy.value = false;
  }
}

async function addTask() {
  const path = newChart.value.trim();
  if (!path) return;
  try {
    applyView(await invoke<ClusterView>('cluster_add_task', { path }));
    newChart.value = '';
    toast(t('cl-task-added'), 'success');
  } catch (e) {
    toastError(e);
  }
}

async function removeTask(task: ClusterTask) {
  try {
    applyView(await invoke<ClusterView>('cluster_remove_task', { id: task.id }));
  } catch (e) {
    toastError(e);
  }
}

async function clearTasks() {
  try {
    applyView(await invoke<ClusterView>('cluster_clear_tasks'));
  } catch (e) {
    toastError(e);
  }
}

async function toggleWorker() {
  if (!view.value) return;
  busy.value = true;
  try {
    if (view.value.workerRunning) {
      applyView(await invoke<ClusterView>('cluster_stop_worker'));
      toast(t('cl-worker-stopped'), 'info');
    } else {
      applyView(
        await invoke<ClusterView>('cluster_start_worker', {
          masterUrl: workerForm.masterUrl,
          name: workerForm.name,
        }),
      );
      toast(t('cl-worker-started'), 'success');
    }
  } catch (e) {
    toastError(e);
    await refresh();
  } finally {
    busy.value = false;
  }
}

async function openDir(path?: string) {
  if (!path) return;
  try {
    await invoke('open_dir', { path });
  } catch (e) {
    toastError(e);
  }
}

function statusColor(status: string): string {
  switch (status) {
    case 'done':
      return 'success';
    case 'failed':
      return 'error';
    case 'assigned':
    case 'rendering':
    case 'queued':
      return 'primary';
    default:
      return 'default';
  }
}

function statusText(status: string): string {
  return t(`cl-status-${status}`);
}

function isActive(task: ClusterTask): boolean {
  return ['queued', 'assigned', 'rendering'].includes(task.status);
}

const tasks = computed(() => view.value?.tasks ?? []);
const workers = computed(() => view.value?.workers ?? []);
const addresses = computed(() => view.value?.addresses ?? []);
const masterRunning = computed(() => view.value?.masterRunning ?? false);
const workerRunning = computed(() => view.value?.workerRunning ?? false);
const summaryText = computed(() => {
  const list = tasks.value;
  return t('cl-summary', {
    queued: list.filter((x) => x.status === 'queued').length,
    rendering: list.filter((x) => x.status === 'assigned' || x.status === 'rendering').length,
    done: list.filter((x) => x.status === 'done').length,
    failed: list.filter((x) => x.status === 'failed').length,
  });
});

onMounted(async () => {
  await refresh();
  finishPageLoad();
  timer = window.setInterval(refresh, 800);
});

onUnmounted(() => {
  if (timer) window.clearInterval(timer);
});
</script>

<template>
  <div class="render-view">
    <div class="render-view__scroll">
      <div class="config-root">
        <PhiSection id="sec-cl-hero" class="cl-hero" variant="hero" :collapsible="false">
          <template #head>
            <div class="cl-hero__inner">
              <div class="cl-hero__icon">
                <i class="mdi mdi-server-network"></i>
              </div>
              <div class="cl-hero__text">
                <div class="cl-hero__title">{{ t('cl-title') }}</div>
                <div class="cl-hero__sub">{{ t('cl-subtitle') }}</div>
                <div class="cl-hero__chips">
                  <span class="cl-chip" :class="{ 'cl-chip--on': masterRunning }">
                    {{ masterRunning ? t('cl-master-on') : t('cl-master-off') }}
                  </span>
                  <span class="cl-chip" :class="{ 'cl-chip--on': workerRunning }">
                    {{ workerRunning ? t('cl-worker-on') : t('cl-worker-off') }}
                  </span>
                  <span v-for="addr in addresses" :key="addr" class="cl-chip cl-chip--mono">
                    http://{{ addr }}:{{ view?.port }}
                  </span>
                </div>
                <div v-if="view?.error" class="cl-error">{{ view?.error }}</div>
              </div>
            </div>
          </template>
        </PhiSection>

        <PhiGroup id="grp-cl-master" :title="t('cl-master')" :disabled="false">
          <PhiSection id="sec-cl-master-cfg" :title="t('cl-master-config')">
            <div class="cfg-grid">
              <CfgField :label="t('cl-name')" :tip="t('cl-name-tip')" :default="''">
                <v-text-field
                  density="compact"
                  hide-details="auto"
                  v-model="form.name"
                  :disabled="masterRunning"
                  @update:model-value="markDirty"
                ></v-text-field>
              </CfgField>
              <CfgField :label="t('cl-port')" :tip="t('cl-port-tip')" :default="DEFAULT_PORT">
                <v-text-field
                  density="compact"
                  hide-details="auto"
                  type="number"
                  v-model.number="form.port"
                  :disabled="masterRunning"
                  @update:model-value="markDirty"
                ></v-text-field>
              </CfgField>
              <CfgField :label="t('cl-output-dir')" :tip="t('cl-output-dir-tip')" :default="''" full>
                <v-text-field
                  density="compact"
                  hide-details="auto"
                  v-model="form.outputDir"
                  :placeholder="view?.resolvedOutputDir"
                  @update:model-value="markDirty"
                ></v-text-field>
              </CfgField>
              <CfgField :label="t('cl-add-chart')" :tip="t('cl-add-chart-tip')" :default="''" full>
                <div class="cl-add-row">
                  <v-text-field
                    density="compact"
                    hide-details="auto"
                    v-model="newChart"
                    :placeholder="t('cl-add-chart-placeholder')"
                    @keyup.enter="addTask"
                  ></v-text-field>
                  <v-btn variant="tonal" size="small" :disabled="!newChart.trim()" @click="addTask">
                    {{ t('cl-add') }}
                  </v-btn>
                </div>
              </CfgField>
            </div>
            <div class="cl-hint">{{ t('cl-current-dir', { dir: view?.resolvedOutputDir ?? '' }) }}</div>
          </PhiSection>

          <PhiSection id="sec-cl-workers" :title="t('cl-workers-title', { count: workers.length })">
            <div v-if="!workers.length" class="cl-empty">{{ t('cl-workers-empty') }}</div>
            <v-table v-else class="cl-table" density="compact">
              <thead>
                <tr>
                  <th class="cl-col-name">{{ t('cl-col-worker') }}</th>
                  <th class="cl-col-platform">{{ t('cl-col-platform') }}</th>
                  <th class="cl-col-state">{{ t('cl-col-state') }}</th>
                  <th class="cl-col-task">{{ t('cl-col-task') }}</th>
                </tr>
              </thead>
              <tbody>
                <tr v-for="w in workers" :key="w.id">
                  <td class="cl-col-name">
                    <div class="cl-name-text">{{ w.name }}</div>
                    <div class="cl-sub">{{ w.id }}</div>
                  </td>
                  <td class="cl-col-platform">{{ w.platform || '—' }}</td>
                  <td class="cl-col-state">
                    <v-chip size="x-small" :color="w.online ? 'success' : 'error'" variant="flat">
                      {{ w.online ? t('cl-online') : t('cl-offline') }}
                    </v-chip>
                  </td>
                  <td class="cl-col-task">
                    <template v-if="w.taskId">
                      <div class="cl-name-text">{{ w.taskName || w.taskId }}</div>
                      <v-progress-linear :model-value="w.progress" height="4" color="primary" class="mt-1" />
                      <div class="cl-sub">{{ w.progress.toFixed(0) }}%</div>
                    </template>
                    <span v-else class="cl-sub">{{ t('cl-idle') }}</span>
                  </td>
                </tr>
              </tbody>
            </v-table>
          </PhiSection>
        </PhiGroup>

        <PhiGroup id="grp-cl-tasks" :title="t('cl-tasks-title', { count: tasks.length })" :disabled="!tasks.length">
          <PhiSection id="sec-cl-tasks">
            <div v-if="!tasks.length" class="cl-empty">{{ t('cl-tasks-empty') }}</div>
            <v-table v-else class="cl-table" density="compact">
              <thead>
                <tr>
                  <th class="cl-col-task">{{ t('cl-col-task') }}</th>
                  <th class="cl-col-worker">{{ t('cl-col-worker') }}</th>
                  <th class="cl-col-state">{{ t('cl-col-state') }}</th>
                  <th class="cl-col-output">{{ t('cl-col-output') }}</th>
                  <th class="cl-col-act">{{ t('cl-col-act') }}</th>
                </tr>
              </thead>
              <tbody>
                <tr v-for="task in tasks" :key="task.id">
                  <td class="cl-col-task">
                    <div class="cl-name-text" :title="task.chartPath">{{ task.name }}</div>
                    <div class="cl-sub">
                      {{ task.message }}
                      <template v-if="task.attempts"> · {{ t('cl-attempts', { n: task.attempts }) }}</template>
                    </div>
                    <v-progress-linear
                      v-if="isActive(task)"
                      :model-value="task.progress"
                      :indeterminate="task.status === 'rendering'"
                      height="4"
                      color="primary"
                      class="mt-1"
                    />
                  </td>
                  <td class="cl-col-worker">{{ task.workerName || '—' }}</td>
                  <td class="cl-col-state">
                    <v-chip size="x-small" :color="statusColor(task.status)" variant="flat">
                      {{ statusText(task.status) }}
                    </v-chip>
                  </td>
                  <td class="cl-col-output">
                    <button
                      v-if="task.output"
                      type="button"
                      class="cl-link"
                      :title="task.output"
                      @click="openDir(task.output.split(/[\\/]/).slice(0, -1).join('/'))"
                    >
                      {{ task.output.split(/[\\/]/).pop() }}
                    </button>
                    <span v-else class="cl-sub">—</span>
                  </td>
                  <td class="cl-col-act">
                    <v-btn
                      size="small"
                      variant="text"
                      color="error"
                      :disabled="task.status === 'rendering'"
                      @click="removeTask(task)"
                      >{{ t('cl-remove') }}</v-btn
                    >
                  </td>
                </tr>
              </tbody>
            </v-table>
          </PhiSection>
        </PhiGroup>

        <PhiGroup id="grp-cl-worker" :title="t('cl-worker')" :disabled="false">
          <PhiSection id="sec-cl-worker-cfg" :title="t('cl-worker-config')">
            <div class="cfg-grid">
              <CfgField :label="t('cl-master-url')" :tip="t('cl-master-url-tip')" :default="''" full>
                <v-text-field
                  density="compact"
                  hide-details="auto"
                  v-model="workerForm.masterUrl"
                  :disabled="workerRunning"
                  placeholder="http://192.168.1.10:1017"
                  @update:model-value="workerDirty = true"
                ></v-text-field>
              </CfgField>
              <CfgField :label="t('cl-worker-name')" :tip="t('cl-worker-name-tip')" :default="''">
                <v-text-field
                  density="compact"
                  hide-details="auto"
                  v-model="workerForm.name"
                  :disabled="workerRunning"
                  @update:model-value="workerDirty = true"
                ></v-text-field>
              </CfgField>
            </div>
            <div class="cl-hint">{{ view?.workerMessage || t('cl-worker-hint') }}</div>
            <div v-if="view?.workerTask" class="cl-worker-task">
              <div class="cl-name-text">{{ view.workerTask.name }}</div>
              <v-progress-linear :model-value="view.workerProgress" height="4" color="primary" class="mt-1" />
              <div class="cl-sub">{{ view.workerProgress.toFixed(0) }}% · {{ view.workerTask.message }}</div>
            </div>
          </PhiSection>
        </PhiGroup>
      </div>
    </div>

    <div class="render-view__actions">
      <span class="cl-status">{{ summaryText }}</span>
      <v-spacer></v-spacer>
      <v-btn variant="text" size="small" :disabled="!tasks.length" @click="clearTasks">
        {{ t('cl-clear') }}
      </v-btn>
      <v-btn variant="text" size="small" @click="openDir(view?.resolvedOutputDir)">
        {{ t('cl-open-output-dir') }}
      </v-btn>
      <v-btn variant="tonal" size="small" :loading="busy" @click="toggleMaster">
        {{ masterRunning ? t('cl-stop-master') : t('cl-start-master') }}
      </v-btn>
      <v-btn variant="tonal" class="gradient-primary" size="small" :loading="busy" @click="toggleWorker">
        {{ workerRunning ? t('cl-stop-worker') : t('cl-start-worker') }}
      </v-btn>
    </div>
  </div>
</template>

<style scoped>
.render-view {
  display: flex;
  flex: 1;
  flex-direction: column;
  min-height: 0;
  overflow: hidden;
}

.render-view__scroll {
  flex: 1;
  min-height: 0;
  overflow-x: hidden;
  overflow-y: auto;
  padding: var(--phi-space-6) var(--phi-space-6) 0;
}

.render-view__actions {
  display: flex;
  flex: none;
  align-items: center;
  gap: var(--phi-space-2);
  padding: var(--phi-space-2) var(--phi-space-6);
  border-top: 0.5px solid var(--phi-border-l3);
}

.render-view .cl-hero {
  margin-bottom: var(--phi-space-4);
}

.cl-hero__inner {
  display: flex;
  align-items: center;
  gap: var(--phi-space-4);
  padding: var(--phi-space-5) var(--phi-space-6);
}

.cl-hero__icon {
  display: flex;
  align-items: center;
  justify-content: center;
  width: 56px;
  height: 56px;
  flex: none;
  border: 0.5px solid var(--phi-border-l3);
  background: var(--phi-bg-layer-1);
  color: var(--phi-accent);
  font-size: 30px;
}

.cl-hero__text {
  min-width: 0;
  flex: 1;
}

.cl-hero__title {
  font-size: 1.4rem;
  font-weight: 600;
  color: var(--phi-label-primary);
  line-height: 1.3;
}

.cl-hero__sub {
  margin-top: 2px;
  font-size: 0.82rem;
  color: var(--phi-label-caption);
}

.cl-hero__chips {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  margin-top: 10px;
}

.cl-chip {
  display: inline-flex;
  align-items: center;
  height: 22px;
  padding: 0 8px;
  border: 0.5px solid var(--phi-border-l3);
  background: var(--phi-bg-layer-1);
  font-size: 0.72rem;
  color: var(--phi-label-secondary);
}

.cl-chip--mono {
  font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
  user-select: text;
}

.cl-chip--on {
  border-color: var(--phi-accent);
  color: var(--phi-accent);
}

.cl-error {
  margin-top: 8px;
  font-size: 0.78rem;
  color: var(--phi-error, #e5484d);
}

.cl-hint {
  margin-top: var(--phi-space-3);
  font-size: 0.75rem;
  color: var(--phi-label-tertiary);
  line-height: 1.6;
  user-select: text;
  word-break: break-all;
}

.cl-empty {
  padding: 14px 4px;
  font-size: 0.82rem;
  color: var(--phi-label-tertiary);
}

.cl-add-row {
  display: flex;
  align-items: center;
  gap: 8px;
}

.cl-table {
  width: 100%;
  table-layout: fixed;
  background: transparent;
  font-size: 0.85rem;
  font-variant-numeric: tabular-nums;
}

.cl-table :deep(th) {
  height: 34px;
  font-size: 0.8rem;
  font-weight: 500;
  color: var(--phi-label-tertiary);
  border-bottom: 0.5px solid var(--phi-border-l3);
}

.cl-table :deep(td) {
  padding-top: 6px;
  padding-bottom: 6px;
  vertical-align: top;
  border-bottom: 0.5px solid var(--phi-border-l3);
}

.cl-table :deep(tbody tr:hover) {
  background: var(--phi-interactive-hover);
}

.cl-col-name,
.cl-col-worker {
  width: 20%;
}

.cl-col-platform,
.cl-col-state {
  width: 14%;
}

.cl-col-task {
  width: 30%;
}

.cl-col-output {
  width: 18%;
}

.cl-col-act {
  width: 12%;
  text-align: right;
}

.cl-name-text {
  overflow: hidden;
  color: var(--phi-label-primary);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.cl-sub {
  margin-top: 2px;
  overflow: hidden;
  font-size: 0.74rem;
  color: var(--phi-label-tertiary);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.cl-link {
  max-width: 100%;
  overflow: hidden;
  padding: 0;
  border: 0;
  background: none;
  color: var(--phi-accent);
  font-size: 0.82rem;
  text-align: left;
  text-decoration: underline;
  text-overflow: ellipsis;
  white-space: nowrap;
  cursor: pointer;
}

.cl-status {
  font-size: 0.78rem;
  color: var(--phi-label-tertiary);
}

.cl-worker-task {
  margin-top: var(--phi-space-3);
  padding: 10px 12px;
  border: 0.5px solid var(--phi-border-l3);
  background: var(--phi-bg-layer-1);
}
</style>
