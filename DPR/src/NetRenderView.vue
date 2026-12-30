<script setup lang="ts">
/**
 * 网上渲染：用 LocalSend 协议在局域网里接收谱面，自动调用桌面渲染器出片并回传给发送方。
 */
import { computed, onMounted, onUnmounted, reactive, ref } from 'vue';
import { useI18n } from 'vue-i18n';
import { invoke } from '@tauri-apps/api/core';
import { toast, toastError } from '@/common';
import { finishPageLoad } from '@/pageLoad';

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
}

const view = ref<NetRenderView | null>(null);
const busy = ref(false);
const saving = ref(false);
const form = reactive<NetRenderConfig>({
  alias: '',
  port: 53317,
  autoRender: true,
  autoSendBack: true,
  outputDir: '',
  inboxDir: '',
  pin: '',
});

let timer: number | undefined;
/** 用户改过配置输入框后，轮询不再回填，避免覆盖正在输入的内容 */
const dirty = ref(false);

function applyView(next: NetRenderView) {
  view.value = next;
  form.alias = next.config.alias;
  form.port = next.config.port;
  form.autoRender = next.config.autoRender;
  form.autoSendBack = next.config.autoSendBack;
  form.outputDir = next.config.outputDir;
  form.inboxDir = next.config.inboxDir;
  form.pin = next.config.pin;
}

async function refresh() {
  try {
    const next = await invoke<NetRenderView>('netrender_state');
    if (next) {
      view.value = next;
      // 配置输入框只在没改动时跟随，避免轮询覆盖用户正在输入的内容
      if (!dirty.value) {
        form.alias = next.config.alias;
        form.port = next.config.port;
        form.autoRender = next.config.autoRender;
        form.autoSendBack = next.config.autoSendBack;
        form.outputDir = next.config.outputDir;
        form.inboxDir = next.config.inboxDir;
        form.pin = next.config.pin;
      }
    }
  } catch {
    // 忽略轮询错误
  }
}

function markDirty() {
  dirty.value = true;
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
          port: Number(form.port) || 53317,
          autoRender: form.autoRender,
          autoSendBack: form.autoSendBack,
          outputDir: form.outputDir.trim(),
          inboxDir: form.inboxDir.trim(),
          pin: form.pin.trim(),
        },
      }),
    );
    dirty.value = false;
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

function statusIcon(task: NetTask): string {
  switch (task.status) {
    case 'done':
      return 'mdi-check-circle-outline';
    case 'failed':
      return 'mdi-alert-circle-outline';
    case 'rendering':
      return 'mdi-filmstrip';
    case 'sending':
      return 'mdi-upload-network-outline';
    case 'queued':
      return 'mdi-timer-sand';
    case 'receiving':
      return 'mdi-download-network-outline';
    case 'received':
      return 'mdi-inbox-arrow-down-outline';
    default:
      return 'mdi-file-outline';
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
  <v-container fluid class="net-render pa-6" max-width="1400">
    <div class="d-flex align-center mb-4">
      <i class="mdi mdi-lan-connect text-h4 mr-3 text-primary"></i>
      <div>
        <div class="text-h5 font-weight-medium">{{ t('nr-title') }}</div>
        <div class="text-body-2 text-medium-emphasis">{{ t('nr-subtitle') }}</div>
      </div>
      <v-spacer />
      <v-btn
        :color="running ? 'error' : 'primary'"
        :prepend-icon="running ? 'mdi-stop-circle-outline' : 'mdi-play-circle-outline'"
        :loading="busy"
        variant="flat"
        @click="toggleServer"
      >
        {{ running ? t('nr-stop') : t('nr-start') }}
      </v-btn>
    </div>

    <v-alert v-if="view?.error" type="error" variant="tonal" class="mb-4" density="compact">
      {{ view?.error }}
    </v-alert>

    <v-row>
      <v-col cols="12" md="5">
        <v-card variant="tonal" rounded="lg">
          <v-card-title class="text-subtitle-1 d-flex align-center">
            <i class="mdi mdi-access-point mr-2"></i>
            {{ t('nr-status') }}
          </v-card-title>
          <v-card-text>
            <div class="d-flex align-center ga-2 mb-3">
              <v-chip :color="running ? 'success' : 'default'" size="small" variant="flat">
                {{ running ? t('nr-running') : t('nr-stopped') }}
              </v-chip>
              <span class="text-caption text-medium-emphasis">{{ t('nr-device') }}：{{ view?.config.alias }}</span>
            </div>
            <div class="d-flex flex-wrap ga-2 mb-2">
              <v-chip
                v-for="addr in addresses"
                :key="addr"
                size="small"
                variant="outlined"
                prepend-icon="mdi-ip-network"
              >
                http://{{ addr }}:{{ view?.port }}
              </v-chip>
            </div>
            <div class="text-caption text-medium-emphasis mb-2">
              {{ t('nr-fingerprint') }}：{{ view?.fingerprint?.slice(0, 12) }}…
            </div>
            <div class="text-caption text-medium-emphasis break-all">
              {{ t('nr-inbox-dir') }}：{{ view?.inboxDir }}
            </div>

            <v-divider class="my-4" />

            <div class="text-subtitle-2 mb-2">{{ t('nr-config') }}</div>
            <v-text-field
              v-model="form.alias"
              :label="t('nr-alias')"
              density="compact"
              variant="outlined"
              hide-details
              class="mb-3"
              :disabled="running"
              @input="markDirty"
            />
            <v-text-field
              v-model.number="form.port"
              :label="t('nr-port')"
              type="number"
              density="compact"
              variant="outlined"
              hide-details
              class="mb-3"
              :disabled="running"
              @input="markDirty"
            />
            <v-switch
              v-model="form.autoRender"
              :label="t('nr-auto-render')"
              color="primary"
              density="compact"
              hide-details
              class="mb-2"
              @update:model-value="markDirty"
            />
            <v-switch
              v-model="form.autoSendBack"
              :label="t('nr-auto-send-back')"
              color="primary"
              density="compact"
              hide-details
              class="mb-3"
              @update:model-value="markDirty"
            />
            <v-text-field
              v-model="form.outputDir"
              :label="t('nr-output-dir')"
              :placeholder="view?.resolvedOutputDir"
              density="compact"
              variant="outlined"
              hide-details
              class="mb-3"
              @input="markDirty"
            />
            <v-text-field
              v-model="form.inboxDir"
              :label="t('nr-inbox-dir-input')"
              :placeholder="view?.inboxDir"
              density="compact"
              variant="outlined"
              hide-details
              class="mb-3"
              @input="markDirty"
            />
            <v-text-field
              v-model="form.pin"
              :label="t('nr-pin')"
              density="compact"
              variant="outlined"
              hide-details
              class="mb-3"
              @input="markDirty"
            />
            <v-btn variant="tonal" :loading="saving" prepend-icon="mdi-content-save-outline" @click="saveConfig">
              {{ t('nr-save') }}
            </v-btn>
          </v-card-text>
        </v-card>

        <v-card variant="tonal" rounded="lg" class="mt-4">
          <v-card-title class="text-subtitle-1 d-flex align-center">
            <i class="mdi mdi-help-circle-outline mr-2"></i>
            {{ t('nr-usage') }}
          </v-card-title>
          <v-card-text class="text-body-2">
            <ol class="pl-4 mb-2">
              <li>{{ t('nr-usage-1') }}</li>
              <li>{{ t('nr-usage-2') }}</li>
              <li>{{ t('nr-usage-3') }}</li>
            </ol>
            <div class="text-caption text-medium-emphasis">{{ t('nr-usage-note') }}</div>
          </v-card-text>
        </v-card>
      </v-col>

      <v-col cols="12" md="7">
        <v-card variant="tonal" rounded="lg">
          <v-card-title class="text-subtitle-1 d-flex align-center">
            <i class="mdi mdi-format-list-checks mr-2"></i>
            {{ t('nr-tasks') }}（{{ tasks.length }}）
            <v-spacer />
            <v-btn
              size="small"
              variant="text"
              prepend-icon="mdi-broom"
              :disabled="!tasks.length"
              @click="clearTasks"
            >
              {{ t('nr-clear') }}
            </v-btn>
          </v-card-title>
          <v-card-text>
            <v-alert v-if="!tasks.length" variant="outlined" density="compact" class="text-body-2">
              {{ t('nr-empty') }}
            </v-alert>

            <div
              v-for="task in tasks"
              :key="task.id"
              class="nr-task pa-3 mb-3 rounded-lg"
              :class="task.status"
            >
              <div class="d-flex align-center ga-2">
                <i class="mdi" :class="statusIcon(task)"></i>
                <div class="text-subtitle-2 text-truncate flex-grow-1" :title="task.fileName">
                  {{ task.fileName }}
                </div>
                <v-chip size="x-small" :color="statusColor(task)" variant="flat">{{ statusText(task) }}</v-chip>
              </div>
              <div class="text-caption text-medium-emphasis mt-1">
                {{ task.deviceAlias || t('nr-unknown-device') }} · {{ task.deviceIp }} · {{ formatSize(task.size) }}
              </div>
              <v-progress-linear
                v-if="isActive(task)"
                :model-value="task.progress"
                :indeterminate="task.status === 'rendering' || task.status === 'sending'"
                height="6"
                rounded
                color="primary"
                class="mt-2"
              />
              <div v-if="task.message" class="text-caption mt-1">{{ task.message }}</div>
              <div v-if="task.output" class="text-caption mt-1 break-all">
                {{ t('nr-output') }}：{{ task.output }}
                <span v-if="task.sentBack" class="text-success"> · {{ t('nr-sent-back') }}</span>
                <span v-else-if="task.sendBackMessage" class="text-medium-emphasis"> · {{ task.sendBackMessage }}</span>
              </div>
              <div class="d-flex flex-wrap ga-1 mt-2">
                <v-btn
                  v-if="task.status === 'received'"
                  size="x-small"
                  variant="tonal"
                  color="primary"
                  prepend-icon="mdi-play"
                  @click="renderTask(task)"
                >
                  {{ t('nr-render-now') }}
                </v-btn>
                <v-btn
                  v-if="task.status === 'done' && task.output"
                  size="x-small"
                  variant="tonal"
                  prepend-icon="mdi-folder-open-outline"
                  @click="openOutput(task)"
                >
                  {{ t('nr-open-output') }}
                </v-btn>
                <v-btn
                  v-if="task.status === 'done' && task.output && !task.sentBack"
                  size="x-small"
                  variant="tonal"
                  prepend-icon="mdi-upload-network-outline"
                  @click="sendBack(task)"
                >
                  {{ t('nr-retry-send') }}
                </v-btn>
                <v-btn
                  size="x-small"
                  variant="text"
                  color="error"
                  :disabled="isActive(task)"
                  @click="removeTask(task)"
                >
                  {{ t('nr-remove') }}
                </v-btn>
              </div>
            </div>
          </v-card-text>
        </v-card>
      </v-col>
    </v-row>
  </v-container>
</template>

<style scoped>
.net-render .nr-task {
  border: 1px solid rgba(255, 255, 255, 0.1);
  background: rgba(255, 255, 255, 0.03);
}
.net-render .nr-task.done {
  border-color: rgba(76, 175, 80, 0.35);
}
.net-render .nr-task.failed {
  border-color: rgba(244, 67, 54, 0.35);
}
.break-all {
  word-break: break-all;
}
</style>
