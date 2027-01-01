<script setup lang="ts">
/**
 * 链接分享页：浏览器直接打开 `http://<主机IP>:1016/s/<token>`，
 * 上传谱面 → 自动渲染 → 下载成片。纯浏览器 Vue 3 + Vuetify，不依赖 Tauri API。
 */
import { computed, onMounted, onUnmounted, ref } from 'vue';

interface ShareConfig {
  token: string;
  port: number;
  autoRender: boolean;
  maxBytes: number;
  deviceAlias: string;
}

interface ShareTask {
  id: string;
  fileName: string;
  status: string;
  progress: number;
  message: string;
  output: string;
  createdAt: number;
}

const token = ref('');
const config = ref<ShareConfig | null>(null);
const tasks = ref<ShareTask[]>([]);
const error = ref('');
const uploading = ref(false);
const uploadPercent = ref(0);
const dragOver = ref(false);
const fileInput = ref<HTMLInputElement | null>(null);
let timer: number | null = null;

const statusText: Record<string, string> = {
  receiving: '接收中',
  received: '已接收',
  queued: '排队中',
  rendering: '渲染中',
  done: '已完成',
  failed: '失败',
};

const canUpload = computed(() => !!token.value && !uploading.value);

function extractToken(): string {
  const m = location.pathname.match(/^\/s\/([A-Za-z0-9_-]+)/);
  return m ? m[1] : '';
}

async function loadConfig() {
  try {
    const r = await fetch('/api/share/config');
    if (!r.ok) throw new Error(`HTTP ${r.status}`);
    config.value = await r.json();
    if (!token.value) token.value = config.value.token;
  } catch (e) {
    error.value = `取不到分享服务配置：${(e as Error).message}`;
  }
}

async function loadTasks() {
  if (!token.value) return;
  try {
    const r = await fetch(`/api/share/tasks?token=${encodeURIComponent(token.value)}`);
    if (!r.ok) return;
    const d = await r.json();
    tasks.value = Array.isArray(d.tasks) ? d.tasks : [];
  } catch {
    // 轮询偶发失败不弹错，下一轮再试
  }
}

function upload(file: File) {
  if (!canUpload.value) return;
  error.value = '';
  uploading.value = true;
  uploadPercent.value = 0;
  const xhr = new XMLHttpRequest();
  xhr.open('POST', `/api/share/upload?token=${encodeURIComponent(token.value)}&name=${encodeURIComponent(file.name)}`);
  xhr.upload.onprogress = (e) => {
    if (e.lengthComputable) uploadPercent.value = Math.round((e.loaded / e.total) * 100);
  };
  xhr.onload = () => {
    uploading.value = false;
    if (xhr.status >= 200 && xhr.status < 300) {
      uploadPercent.value = 100;
      void loadTasks();
    } else {
      let msg = `上传失败（HTTP ${xhr.status}）`;
      try {
        const d = JSON.parse(xhr.responseText);
        if (d.message) msg = d.message;
      } catch { /* ignore */ }
      error.value = msg;
    }
  };
  xhr.onerror = () => {
    uploading.value = false;
    error.value = '上传中断，请检查局域网连接';
  };
  xhr.send(file);
}

function onPick(e: Event) {
  const input = e.target as HTMLInputElement;
  const file = input.files?.[0];
  if (file) upload(file);
  input.value = '';
}

function onDrop(e: DragEvent) {
  dragOver.value = false;
  const file = e.dataTransfer?.files?.[0];
  if (file) upload(file);
}

function downloadUrl(id: string): string {
  return `/api/share/video/${encodeURIComponent(id)}?token=${encodeURIComponent(token.value)}`;
}

function formatSize(n: number): string {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  return `${(n / (1024 * 1024)).toFixed(1)} MB`;
}

onMounted(async () => {
  token.value = extractToken();
  await loadConfig();
  await loadTasks();
  timer = window.setInterval(loadTasks, 1500);
});

onUnmounted(() => {
  if (timer) window.clearInterval(timer);
});
</script>

<template>
  <div class="share-page">
    <header class="share-head">
      <i class="mdi mdi-lan-connect"></i>
      <div>
        <div class="share-title">DPRecorder-Next · 链接分享渲染</div>
        <div class="share-sub">
          {{ config?.deviceAlias || '局域网渲染服务' }} · 支持 .pez / .zip / .json / .pec
          <span v-if="config"> · 单文件上限 {{ formatSize(config.maxBytes) }}</span>
        </div>
      </div>
    </header>

    <div v-if="error" class="share-error">{{ error }}</div>

    <section
      class="share-drop"
      :class="{ 'share-drop--over': dragOver, 'share-drop--busy': uploading }"
      @dragover.prevent="dragOver = true"
      @dragleave.prevent="dragOver = false"
      @drop.prevent="onDrop"
    >
      <i class="mdi mdi-cloud-upload-outline"></i>
      <div class="share-drop__title">拖入谱面，或点此选择文件</div>
      <div class="share-drop__hint">
        {{ config?.autoRender ? '上传后自动渲染，完成后在下方下载成片' : '上传后等待服务端手动开始渲染' }}
      </div>
      <input ref="fileInput" type="file" accept=".pez,.zip,.json,.pec" hidden @change="onPick" />
      <button class="share-btn" type="button" :disabled="!canUpload" @click="fileInput?.click()">
        {{ uploading ? `上传中 ${uploadPercent}%` : '选择谱面' }}
      </button>
      <div v-if="uploading" class="share-progress"><span :style="{ width: `${uploadPercent}%` }"></span></div>
    </section>

    <section class="share-list">
      <div class="share-list__head">渲染任务</div>
      <div v-if="!tasks.length" class="share-empty">还没有任务。上传一份谱面开始吧。</div>
      <div v-for="t in tasks" :key="t.id" class="share-item">
        <div class="share-item__main">
          <div class="share-item__name">{{ t.fileName }}</div>
          <div class="share-item__msg">{{ t.message || statusText[t.status] || t.status }}</div>
        </div>
        <div class="share-item__status" :class="{ 'share-item__status--done': t.status === 'done', 'share-item__status--fail': t.status === 'failed' }">
          {{ statusText[t.status] || t.status }}
        </div>
        <a v-if="t.status === 'done' && t.output" class="share-btn share-btn--link" :href="downloadUrl(t.id)" download>
          <i class="mdi mdi-download"></i> 下载成片
        </a>
      </div>
    </section>
  </div>
</template>
