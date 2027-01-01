<!-- SPDX-License-Identifier: Apache-2.0 -->
<script setup lang="ts">
/**
 * 网上渲染：用 LocalSend 协议在局域网里接收谱面，自动调用桌面渲染器出片并回传给发送方。
 *
 * 版式沿用 DPR 原生页面骨架：`render-view`（滚动内容 + 底部操作条）、PhiGroup / PhiSection
 * 分区、cfg-grid 里的 CfgField / CfgSwitch，任务列表用和「Riztime 合并」输出列表一样的表格。
 */
import { computed, onMounted, onUnmounted, reactive, ref } from 'vue';
import { useI18n } from 'vue-i18n';
import { invoke } from '@tauri-apps/api/core';
import { toast, toastError } from '@/common';
import { finishPageLoad } from '@/pageLoad';
import CfgField from '@/components/CfgField.vue';
import CfgSwitch from '@/components/CfgSwitch.vue';
import PhiGroup from '@/components/PhiGroup.vue';
import PhiSection from '@/components/PhiSection.vue';

const { t } = useI18n();

interface NetRenderConfig {
  alias: string;
  port: number;
  autoRender: boolean;
  autoSendBack: boolean;
  outputDir: string;
  inboxDir: string;
  pin: string;
}

interface NetTask {
  id: string;
  fileName: string;
  chartPath: string;
  deviceAlias: string;
  deviceIp: string;
  status: 'receiving' | 'received' | 'queued' | 'rendering' | 'sending' | 'done' | 'failed' | 'ignored';
  progress: number;
  message: string;
  output: string;
  size: number;
  received: number;
  sentBack: boolean;
  sendBackMessage: string;
  createdAt: number;
  updatedAt: number;
}

interface NetRenderView {
  running: boolean;
  config: NetRenderConfig;
  fingerprint: string;
  deviceModel: string;
  addresses: string[];
  port: number;
  tasks: NetTask[];
  error: string;
  inboxDir: string;
  resolvedOutputDir: string;
  shareToken: string;
  shareUrls: string[];
}

const DEFAULT_PORT = 1016;

const view = ref<NetRenderView | null>(null);
const busy = ref(false);
const saving = ref(false);
/** 用户改过配置输入框后，轮询不再回填，避免覆盖正在输入的内容 */
const dirty = ref(false);
const form = reactive<NetRenderConfig>({
  alias: '',
  port: DEFAULT_PORT,
  autoRender: true,
  autoSendBack: true,
  outputDir: '',
  inboxDir: '',
  pin: '',
});

let timer: number | undefined;

function applyView(next: NetRenderView) {
  view.value = next;
  form.alias = next.config.alias;
  form.port = next.config.port;
  form.autoRender = next.config.autoRender;
  form.autoSendBack = next.config.autoSendBack;
  form.outputDir = next.config.outputDir;
  form.inboxDir = next.config.inboxDir;
  form.pin = next.config.pin;
  dirty.value = false;
}

async function refresh() {
  try {
    const next = await invoke<NetRenderView>('netrender_state');
    if (!next) return;
    view.value = next;
    if (!dirty.value) {
      form.alias = next.config.alias;
      form.port = next.config.port;
      form.autoRender = next.config.autoRender;
      form.autoSendBack = next.config.autoSendBack;
      form.outputDir = next.config.outputDir;
      form.inboxDir = next.config.inboxDir;
      form.pin = next.config.pin;
    }
  } catch {
    // 忽略轮询错误
  }
}

function markDirty() {
  dirty.value = true;
}

async function regenShare() {
  try {
    applyView(await invoke<NetRenderView>('netrender_share_regen'));
    toast(t('nr-share-regen-toast'), 'success');
  } catch (e) {
    toastError(e);
  }
}

async function copyShare(url: string) {
  try {
    await navigator.clipboard.writeText(url);
    toast(t('nr-share-copied'), 'success');
  } catch (e) {
    toastError(e);
  }
}

async function toggleServer() {
  if (!view.value) return;
  busy.value = true;
  try {
    if (view.value.running) {
      applyView(await invoke<NetRenderView>('netrender_stop'));
      toast(t('nr-stopped-toast'), 'info');
    } else {
      applyView(await invoke<NetRenderView>('netrender_start'));
      toast(t('nr-started'), 'success');
    }
  } catch (e) {
    toastError(e);
    await refresh();
  } finally {
    busy.value = false;
  }
}

async function saveConfig() {
  saving.value = true;
  try {
    applyView(
      await invoke<NetRenderView>('netrender_set_config', {
        config: {
          alias: form.alias.trim(),
          port: Number(form.port) || DEFAULT_PORT,
          autoRender: form.autoRender,
          autoSendBack: form.autoSendBack,
          outputDir: form.outputDir.trim(),
          inboxDir: form.inboxDir.trim(),
          pin: form.pin.trim(),
        },
      }),
    );
    toast(t('nr-config-saved'), 'success');
  } catch (e) {
    toastError(e);
  } finally {
    saving.value = false;
  }
}

async function renderTask(task: NetTask) {
  try {
    applyView(await invoke<NetRenderView>('netrender_render_task', { id: task.id }));
  } catch (e) {
    toastError(e);
  }
}

async function sendBack(task: NetTask) {
  try {
    applyView(await invoke<NetRenderView>('netrender_send_back_task', { id: task.id }));
  } catch (e) {
    toastError(e);
  }
}

async function removeTask(task: NetTask) {
  try {
    applyView(await invoke<NetRenderView>('netrender_remove_task', { id: task.id }));
  } catch (e) {
    toastError(e);
  }
}

async function clearTasks() {
  try {
    applyView(await invoke<NetRenderView>('netrender_clear_tasks'));
  } catch (e) {
    toastError(e);
  }
}

async function openOutput(task: NetTask) {
  if (!task.output) return;
  try {
    await invoke('reveal_in_dir', { path: task.output });
  } catch (e) {
    toastError(e);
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

function statusColor(task: NetTask): string {
  switch (task.status) {
    case 'done':
      return 'success';
    case 'failed':
      return 'error';
    case 'rendering':
    case 'sending':
    case 'queued':
      return 'primary';
    case 'receiving':
    case 'received':
      return 'info';
    default:
      return 'default';
  }
}

function statusText(task: NetTask): string {
  return t(`nr-status-${task.status}`);
}

function formatSize(bytes: number): string {
  if (!bytes || bytes <= 0) return '0 B';
  const units = ['B', 'KB', 'MB', 'GB'];
  let value = bytes;
  let i = 0;
  while (value >= 1024 && i < units.length - 1) {
    value /= 1024;
    i++;
  }
  return `${value.toFixed(i === 0 ? 0 : 1)} ${units[i]}`;
}

function isActive(task: NetTask): boolean {
  return ['receiving', 'queued', 'rendering', 'sending'].includes(task.status);
}

const tasks = computed(() => view.value?.tasks ?? []);
const addresses = computed(() => view.value?.addresses ?? []);
const running = computed(() => view.value?.running ?? false);
const summaryText = computed(() => {
  const list = tasks.value;
  const receiving = list.filter((task) => task.status === 'receiving').length;
  const rendering = list.filter((task) => task.status === 'rendering' || task.status === 'queued').length;
  const done = list.filter((task) => task.status === 'done').length;
  const failed = list.filter((task) => task.status === 'failed').length;
  return t('nr-summary', { receiving, rendering, done, failed });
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
        <PhiSection id="sec-nr-hero" class="nr-hero" variant="hero" :collapsible="false">
          <template #head>
            <div class="nr-hero__inner">
              <div class="nr-hero__icon">
                <i class="mdi mdi-lan-connect"></i>
              </div>
              <div class="nr-hero__text">
                <div class="nr-hero__title">{{ t('nr-title') }}</div>
                <div class="nr-hero__sub">{{ t('nr-subtitle') }}</div>
                <div class="nr-hero__chips">
                  <span class="nr-chip" :class="{ 'nr-chip--on': running }">
                    {{ running ? t('nr-running') : t('nr-stopped') }}
                  </span>
                  <span v-for="addr in addresses" :key="addr" class="nr-chip nr-chip--mono">
                    http://{{ addr }}:{{ view?.port }}
                  </span>
                  <span class="nr-chip nr-chip--mono">
                    {{ t('nr-fingerprint') }} {{ view?.fingerprint?.slice(0, 10) }}…
                  </span>
                </div>
                <div v-if="view?.error" class="nr-error">{{ view?.error }}</div>
              </div>
            </div>
          </template>
        </PhiSection>

        <PhiGroup id="grp-nr-share" :title="t('nr-share-title')" :disabled="false">
          <PhiSection id="sec-nr-share-links" :title="t('nr-share-links')">
            <div class="cfg-grid">
              <CfgField :label="t('nr-share-mode')" :tip="t('nr-share-mode-tip')" :default="''" full>
                <div class="nr-share-note">{{ t('nr-share-note') }}</div>
              </CfgField>
              <CfgField :label="t('nr-share-urls')" :tip="t('nr-share-urls-tip')" :default="''" full>
                <div v-if="running" class="nr-share-list">
                  <div v-for="url in view?.shareUrls || []" :key="url" class="nr-share-row">
                    <a class="nr-share-url" :href="url" target="_blank" rel="noopener">{{ url }}</a>
                    <v-btn variant="tonal" size="small" @click="copyShare(url)">{{ t('nr-share-copy') }}</v-btn>
                  </div>
                </div>
                <div v-else class="nr-share-note">{{ t('nr-share-need-start') }}</div>
              </CfgField>
            </div>
            <div class="nr-share-actions">
              <v-btn variant="tonal" size="small" :disabled="!running" @click="regenShare">
                {{ t('nr-share-regen') }}
              </v-btn>
            </div>
          </PhiSection>
        </PhiGroup>

        <PhiGroup id="grp-nr-config" :title="t('nr-config')" :disabled="false">
          <PhiSection id="sec-nr-service" :title="t('nr-service')">
            <div class="cfg-grid">
              <CfgField :label="t('nr-alias')" :tip="t('nr-alias-tip')" :default="''">
                <v-text-field
                  density="compact"
                  hide-details="auto"
                  v-model="form.alias"
                  :disabled="running"
                  @update:model-value="markDirty"
                ></v-text-field>
              </CfgField>
              <CfgField :label="t('nr-port')" :tip="t('nr-port-tip')" :default="DEFAULT_PORT">
                <v-text-field
                  density="compact"
                  hide-details="auto"
                  type="number"
                  v-model.number="form.port"
                  :disabled="running"
                  @update:model-value="markDirty"
                ></v-text-field>
              </CfgField>
              <CfgSwitch
                v-model="form.autoRender"
                :label="t('nr-auto-render')"
                :tip="t('nr-auto-render-tip')"
                :default="true"
                @update:model-value="markDirty"
              ></CfgSwitch>
              <CfgSwitch
                v-model="form.autoSendBack"
                :label="t('nr-auto-send-back')"
                :tip="t('nr-auto-send-back-tip')"
                :default="true"
                @update:model-value="markDirty"
              ></CfgSwitch>
              <CfgField :label="t('nr-output-dir')" :tip="t('nr-output-dir-tip')" :default="''" full>
                <v-text-field
                  density="compact"
                  hide-details="auto"
                  v-model="form.outputDir"
                  :placeholder="view?.resolvedOutputDir"
                  @update:model-value="markDirty"
                ></v-text-field>
              </CfgField>
              <CfgField :label="t('nr-inbox-dir-input')" :tip="t('nr-inbox-dir-tip')" :default="''" full>
                <v-text-field
                  density="compact"
                  hide-details="auto"
                  v-model="form.inboxDir"
                  :placeholder="view?.inboxDir"
                  @update:model-value="markDirty"
                ></v-text-field>
              </CfgField>
              <CfgField :label="t('nr-pin')" :tip="t('nr-pin-tip')" :default="''">
                <v-text-field
                  density="compact"
                  hide-details="auto"
                  v-model="form.pin"
                  @update:model-value="markDirty"
                ></v-text-field>
              </CfgField>
            </div>
            <div class="nr-hint">
              {{ t('nr-current-dirs', { inbox: view?.inboxDir ?? '', output: view?.resolvedOutputDir ?? '' }) }}
            </div>
          </PhiSection>

          <PhiSection id="sec-nr-help" :title="t('nr-usage')">
            <div class="nr-help">
              <ol>
                <li>{{ t('nr-usage-1') }}</li>
                <li>{{ t('nr-usage-2') }}</li>
                <li>{{ t('nr-usage-3') }}</li>
              </ol>
              <div class="nr-hint">{{ t('nr-usage-note') }}</div>
            </div>
          </PhiSection>
        </PhiGroup>

        <PhiGroup
          id="grp-nr-tasks"
          :title="t('nr-tasks-title', { count: tasks.length })"
          :disabled="!tasks.length"
        >
          <PhiSection id="sec-nr-tasks">
            <div v-if="!tasks.length" class="nr-empty">{{ t('nr-empty') }}</div>
            <v-table v-else class="nr-table" density="compact">
              <thead>
                <tr>
                  <th class="nr-col-file">{{ t('nr-col-file') }}</th>
                  <th class="nr-col-device">{{ t('nr-col-device') }}</th>
                  <th class="nr-col-status">{{ t('nr-col-status') }}</th>
                  <th class="nr-col-output">{{ t('nr-col-output') }}</th>
                  <th class="nr-col-act">{{ t('nr-col-act') }}</th>
                </tr>
              </thead>
              <tbody>
                <tr v-for="task in tasks" :key="task.id">
                  <td class="nr-col-file">
                    <div class="nr-file-name" :title="task.fileName">{{ task.fileName }}</div>
                    <div class="nr-file-sub">
                      {{ formatSize(task.size) }}
                      <template v-if="task.message"> · {{ task.message }}</template>
                    </div>
                    <v-progress-linear
                      v-if="isActive(task)"
                      :model-value="task.progress"
                      :indeterminate="task.status === 'rendering' || task.status === 'sending'"
                      height="4"
                      color="primary"
                      class="mt-1"
                    />
                  </td>
                  <td class="nr-col-device">
                    <div class="nr-device-alias">{{ task.deviceAlias || t('nr-unknown-device') }}</div>
                    <div class="nr-file-sub">{{ task.deviceIp }}</div>
                  </td>
                  <td class="nr-col-status">
                    <v-chip size="x-small" :color="statusColor(task)" variant="flat">
                      {{ statusText(task) }}
                    </v-chip>
                  </td>
                  <td class="nr-col-output">
                    <template v-if="task.output">
                      <button
                        type="button"
                        class="nr-link"
                        :title="task.output"
                        @click="openOutput(task)"
                      >
                        {{ task.output.split(/[\\/]/).pop() }}
                      </button>
                      <div v-if="task.sentBack" class="nr-file-sub nr-ok">{{ t('nr-sent-back') }}</div>
                      <div v-else-if="task.sendBackMessage" class="nr-file-sub">{{ task.sendBackMessage }}</div>
                    </template>
                    <span v-else class="nr-file-sub">—</span>
                  </td>
                  <td class="nr-col-act">
                    <v-btn
                      v-if="task.status === 'received'"
                      size="small"
                      variant="text"
                      color="primary"
                      @click="renderTask(task)"
                      >{{ t('nr-render-now') }}</v-btn
                    >
                    <v-btn
                      v-if="task.status === 'done' && task.output && !task.sentBack"
                      size="small"
                      variant="text"
                      @click="sendBack(task)"
                      >{{ t('nr-retry-send') }}</v-btn
                    >
                    <v-btn
                      size="small"
                      variant="text"
                      color="error"
                      :disabled="isActive(task)"
                      @click="removeTask(task)"
                      >{{ t('nr-remove') }}</v-btn
                    >
                  </td>
                </tr>
              </tbody>
            </v-table>
          </PhiSection>
        </PhiGroup>
      </div>
    </div>

    <div class="render-view__actions">
      <span class="nr-status">{{ summaryText }}</span>
      <v-spacer></v-spacer>
      <v-btn variant="text" size="small" :disabled="!tasks.length" @click="clearTasks">
        {{ t('nr-clear') }}
      </v-btn>
      <v-btn variant="text" size="small" @click="openDir(view?.inboxDir)">{{ t('nr-open-inbox') }}</v-btn>
      <v-btn variant="text" size="small" @click="openDir(view?.resolvedOutputDir)">
        {{ t('nr-open-output-dir') }}
      </v-btn>
      <v-btn variant="tonal" size="small" :loading="saving" @click="saveConfig">{{ t('nr-save') }}</v-btn>
      <v-btn variant="tonal" class="gradient-primary" :loading="busy" @click="toggleServer">
        {{ running ? t('nr-stop') : t('nr-start') }}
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

.render-view .nr-hero {
  margin-bottom: var(--phi-space-4);
}

.nr-hero__inner {
  display: flex;
  align-items: center;
  gap: var(--phi-space-4);
  padding: var(--phi-space-5) var(--phi-space-6);
}

.nr-hero__icon {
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

.nr-hero__text {
  min-width: 0;
  flex: 1;
}

.nr-hero__title {
  font-size: 1.4rem;
  font-weight: 600;
  color: var(--phi-label-primary);
  line-height: 1.3;
}

.nr-hero__sub {
  margin-top: 2px;
  font-size: 0.82rem;
  color: var(--phi-label-caption);
}

.nr-hero__chips {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  margin-top: 10px;
}

.nr-chip {
  display: inline-flex;
  align-items: center;
  height: 22px;
  padding: 0 8px;
  border: 0.5px solid var(--phi-border-l3);
  background: var(--phi-bg-layer-1);
  font-size: 0.72rem;
  color: var(--phi-label-secondary);
}

.nr-chip--mono {
  font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
  user-select: text;
}

.nr-chip--on {
  border-color: var(--phi-accent);
  color: var(--phi-accent);
}

.nr-error {
  margin-top: 8px;
  font-size: 0.78rem;
  color: var(--phi-error, #e5484d);
}

.nr-hint {
  margin-top: var(--phi-space-3);
  font-size: 0.75rem;
  color: var(--phi-label-tertiary);
  line-height: 1.6;
  user-select: text;
  word-break: break-all;
}

.nr-help {
  padding: 4px 2px 8px;
  font-size: 0.84rem;
  line-height: 1.8;
  color: var(--phi-label-secondary);
}

.nr-help ol {
  margin: 0;
  padding-left: 1.4em;
}

.nr-empty {
  padding: 14px 4px;
  font-size: 0.82rem;
  color: var(--phi-label-tertiary);
}

.nr-table {
  width: 100%;
  table-layout: fixed;
  background: transparent;
  font-size: 0.85rem;
  font-variant-numeric: tabular-nums;
}

.nr-table :deep(th) {
  height: 34px;
  font-size: 0.8rem;
  font-weight: 500;
  color: var(--phi-label-tertiary);
  border-bottom: 0.5px solid var(--phi-border-l3);
}

.nr-table :deep(td) {
  padding-top: 6px;
  padding-bottom: 6px;
  vertical-align: top;
  border-bottom: 0.5px solid var(--phi-border-l3);
}

.nr-table :deep(tbody tr:hover) {
  background: var(--phi-interactive-hover);
}

.nr-col-file {
  width: 29%;
}

.nr-col-device {
  width: 19%;
}

.nr-col-status {
  width: 88px;
}

.nr-col-output {
  width: 22%;
}

.nr-col-act {
  width: 118px;
  text-align: right;
  white-space: nowrap;
}

.nr-file-name,
.nr-device-alias {
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
  color: var(--phi-label-primary);
}

.nr-file-sub {
  margin-top: 2px;
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
  font-size: 0.74rem;
  color: var(--phi-label-caption);
}

.nr-file-sub.nr-ok {
  color: var(--phi-accent);
}

.nr-link {
  display: block;
  overflow: hidden;
  max-width: 100%;
  padding: 0;
  border: none;
  background: none;
  font: inherit;
  color: var(--phi-label-primary);
  white-space: nowrap;
  text-overflow: ellipsis;
  cursor: pointer;
}

.nr-link:hover {
  text-decoration: underline;
}

.nr-status {
  font-size: 0.8rem;
  color: var(--phi-label-tertiary);
}

.nr-share-note {
  font-size: 0.78rem;
  color: var(--phi-label-caption);
  line-height: 1.5;
}

.nr-share-list {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.nr-share-row {
  display: flex;
  align-items: center;
  gap: 8px;
}

.nr-share-url {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
  font-size: 0.78rem;
  color: var(--phi-accent);
  text-decoration: none;
  white-space: nowrap;
  text-overflow: ellipsis;
  user-select: text;
}

.nr-share-url:hover {
  text-decoration: underline;
}

.nr-share-actions {
  margin-top: var(--phi-space-3);
}
</style>
