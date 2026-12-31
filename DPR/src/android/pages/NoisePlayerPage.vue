<script setup lang="ts">
import { computed, onUnmounted, ref } from 'vue';
import { call } from '../bridge';
import type { PickedPath } from '../types';
import { ensureStorage, errText, store, toast } from '../store';
import OutList from './OutList.vue';

const density = ref('50');
const rate = ref('8');
const tolerance = ref('6');
const aspect = ref('跟视频');
const aspectOptions = ['跟视频', '16:9', '9:16', '1:1', '4:3'];
const start = ref('0');
const end = ref('0');
const keepAudio = ref(true);
const name = ref('');

const videoPath = ref('');
const videoName = ref('');
const meta = ref<{ width: number; height: number; duration: number; fps: number } | null>(null);
const message = ref('');
const busy = ref(false);
const progress = ref('');
const picking = ref(false);
const outRef = ref<InstanceType<typeof OutList> | null>(null);
let poller: number | undefined;

const cols = computed(() => {
  const srcW = meta.value?.width || 640;
  const pct = Math.min(100, Math.max(1, Number(density.value) || 50));
  return Math.min(256, Math.max(2, Math.floor((srcW * pct) / 100)));
});

function aspectToRatio(label: string): number {
  switch (label) {
    case '16:9': return 16 / 9;
    case '9:16': return 9 / 16;
    case '1:1': return 1;
    case '4:3': return 4 / 3;
    default: return 0;
  }
}

async function pickVideo() {
  if (picking.value || busy.value) return;
  picking.value = true;
  try {
    const res = await call<PickedPath | null>('pick.video');
    if (!res) return;
    videoPath.value = res.path;
    videoName.value = res.name;
    meta.value = null;
    message.value = '';
    try {
      const p = await call<{ result: Record<string, any> }>('tools.noise.probe', { path: res.path });
      const r = p.result ?? {};
      if (r.error) message.value = String(r.error).slice(0, 160);
      else meta.value = { width: r.width ?? 0, height: r.height ?? 0, duration: r.duration ?? 0, fps: r.fps ?? 0 };
    } catch (e) {
      message.value = `读取视频信息失败：${errText(e)}`;
    }
  } catch (e) {
    toast(errText(e), 'error');
  } finally {
    picking.value = false;
  }
}

async function generate() {
  if (!videoPath.value) {
    message.value = '先选一段视频';
    return;
  }
  if (busy.value) return;
  if (!(await ensureStorage())) {
    message.value = '需要授予「所有文件访问权限」才能写入 .pez（可到设置页授权）';
    return;
  }
  busy.value = true;
  message.value = '';
  progress.value = '正在抽帧…';
  poller = window.setInterval(async () => {
    try {
      const p = await call<Record<string, string | number>>('tools.noise.progress');
      if (p && p.stage != null) progress.value = `阶段 ${p.stage} ${p.frame}/${p.frames}`;
    } catch {
      /* 忽略进度读取失败 */
    }
  }, 400);
  try {
    const res = await call<{ result: Record<string, any>; outDir: string }>('tools.noise.convert', {
      video: videoPath.value,
      cols: cols.value,
      rows: 0,
      rate: Number(rate.value) || 8,
      start: Number(start.value) || 0,
      end: Number(end.value) || 0,
      tolerance: Number(tolerance.value) || 6,
      keepAudio: keepAudio.value,
      aspect: aspectToRatio(aspect.value),
      name: name.value,
    });
    const r = res.result ?? {};
    if (r.error) {
      message.value = `生成失败：${String(r.error).slice(0, 160)}`;
    } else {
      message.value = `已生成 ${String(r.file ?? '').split('/').pop()}（${r.entries ?? 0} 条目 / ${r.frames ?? 0} 帧）→ ${res.outDir}`;
    }
    await outRef.value?.refresh();
  } catch (e) {
    message.value = `生成失败：${errText(e)}`;
  } finally {
    if (poller) window.clearInterval(poller);
    poller = undefined;
    busy.value = false;
    progress.value = '';
  }
}

onUnmounted(() => {
  if (poller) window.clearInterval(poller);
});
</script>

<template>
  <div class="m-page">
    <div class="m-topbar">
      <div class="m-topbar__title">噪域播放器</div>
      <div class="m-topbar__spacer" />
      <v-btn size="small" variant="tonal" color="primary" :loading="picking" :disabled="busy" @click="pickVideo">选择视频</v-btn>
    </div>

    <div class="m-scroll">
      <div class="m-hint">把视频逐格取色，写成一张只有噪域的谱面（生成 .pez）。产物统一落到 {{ (store.chartOutDir || store.outDir) }}。</div>

      <div
        class="m-card"
        style="text-align: center; cursor: pointer; padding: 18px 12px"
        @click="pickVideo"
      >
        <div class="text-body-2">{{ videoName || '（点此选择视频）' }}</div>
        <div v-if="meta" class="m-muted mt-1">
          {{ meta.width }}×{{ meta.height }} · {{ meta.duration.toFixed(1) }}s · {{ meta.fps.toFixed(0) }} fps
        </div>
      </div>

      <div class="m-section">
        <div class="m-section__head"><div class="m-section__title">噪域网格</div></div>
        <div class="m-section__body m-grid">
          <div class="m-field">
            <div class="m-field__label">采样密度（%）</div>
            <div class="m-field__control">
              <v-text-field v-model="density" density="compact" variant="outlined" hide-details inputmode="numeric" />
            </div>
          </div>
          <div class="m-field">
            <div class="m-field__label">噪域频率</div>
            <div class="m-field__control">
              <v-text-field v-model="rate" density="compact" variant="outlined" hide-details inputmode="decimal" />
            </div>
          </div>
          <div class="m-field">
            <div class="m-field__label">颜色容量</div>
            <div class="m-field__control">
              <v-text-field v-model="tolerance" density="compact" variant="outlined" hide-details inputmode="numeric" />
            </div>
          </div>
        </div>
      </div>

      <div class="m-section">
        <div class="m-section__head"><div class="m-section__title">输出配置</div></div>
        <div class="m-section__body">
          <div class="m-grid">
            <div class="m-field">
              <div class="m-field__label">视频比例</div>
              <div class="m-field__control">
                <v-select v-model="aspect" :items="aspectOptions" density="compact" variant="outlined" hide-details />
              </div>
            </div>
            <div class="m-field">
              <div class="m-field__label">起点（秒）</div>
              <div class="m-field__control">
                <v-text-field v-model="start" density="compact" variant="outlined" hide-details inputmode="decimal" />
              </div>
            </div>
            <div class="m-field">
              <div class="m-field__label">终点（秒）</div>
              <div class="m-field__control">
                <v-text-field v-model="end" density="compact" variant="outlined" hide-details inputmode="decimal" />
              </div>
            </div>
            <div class="m-field">
              <div class="m-field__label">谱面名称</div>
              <div class="m-field__control">
                <v-text-field v-model="name" density="compact" variant="outlined" hide-details />
              </div>
            </div>
            <div class="m-field">
              <div class="m-field__label">保留原声</div>
              <div class="m-field__control">
                <button type="button" class="m-toggle" :class="{ 'm-toggle--on': keepAudio }" @click="keepAudio = !keepAudio">
                  {{ keepAudio ? '✓' : '×' }}
                </button>
              </div>
            </div>
          </div>
          <div class="m-hint">横向格数按视频宽度 × 采样密度：{{ cols }} 列（范围 2~256）。</div>
          <div v-if="message" class="m-hint" style="color: #a78bfa">{{ message }}</div>
        </div>
      </div>

      <OutList ref="outRef" kind="pez" hint="生成过的噪域谱面会出现在这里" />
    </div>

    <div class="m-bottom">
      <span class="m-muted" style="flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap">
        {{ progress || (videoPath ? '抽帧后生成 .pez' : '先选择一段视频') }}
      </span>
      <v-btn size="small" variant="flat" color="primary" :disabled="busy || !videoPath" :loading="busy" @click="generate">
        生成谱面
      </v-btn>
    </div>
  </div>
</template>

<style scoped>
.m-toggle {
  width: 44px;
  height: 28px;
  border: 1px solid rgba(255, 255, 255, 0.22);
  background: #232329;
  color: #8d8d98;
  font-size: 14px;
  font-weight: 700;
  cursor: pointer;
  border-radius: 2px;
}
.m-toggle--on {
  background: #6d28d9;
  border-color: #a78bfa;
  color: #fff;
}
</style>
