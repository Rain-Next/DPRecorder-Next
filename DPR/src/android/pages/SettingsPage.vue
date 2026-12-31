<script setup lang="ts">
import { computed, onMounted, reactive, ref, watch } from 'vue';
import { call } from '../bridge';
import type { GameSettings, Pack } from '../types';
import {
  errText,
  openUrl,
  refreshConfigState,
  refreshPacks,
  requestStorage,
  saveSettings,
  store,
  toast,
} from '../store';

const busy = ref(false);
const confirmReset = ref(false);
const pendingDelete = ref<Pack | null>(null);
let saveTimer: number | undefined;

const s = computed(() => store.settings);

const switches: { key: keyof GameSettings; label: string }[] = [
  { key: 'printStderr', label: '输出日志到控制台' },
  { key: 'printPreviewStats', label: '输出预览性能到控制台' },
  { key: 'listExpand', label: '列表默认展开' },
  { key: 'previewFullscreen', label: '预览全屏' },
  { key: 'enablePlayButton', label: '启用游玩按钮' },
  { key: 'showFps', label: '显示帧率' },
  { key: 'lowResolution', label: '低分辨率模式' },
  { key: 'showJudgeRange', label: '显示判定范围' },
  { key: 'autoTweakOffset', label: '自动调整偏移' },
  { key: 'doubleClickToPause', label: '双击暂停' },
];
const windowTexts = reactive<string[]>(Array.from({ length: 16 }, () => '0'));

const judgePresetNames = ['宽判', '严判（课题模式）', '自定义'];
const judgeModeNames = ['常规判定', '全屏判定', '扫键允许'];
const windowLabels = [
  'TAP 提前 BAD', 'TAP 提前 GOOD', 'TAP 提前 PERFECT', 'TAP 延后 PERFECT', 'TAP 延后 GOOD', 'TAP 延后 BAD',
  'HOLD 提前 BAD', 'HOLD 提前 GOOD', 'HOLD 提前 PERFECT', 'HOLD 延后 PERFECT', 'HOLD 延后 GOOD', 'HOLD 延后 BAD',
  'FLICK 提前 PERFECT', 'FLICK 延后 PERFECT',
  'DRAG 提前 PERFECT', 'DRAG 延后 PERFECT',
];

function judgeWindowValues(): number[] {
  const cur = s.value;
  const parsed = (cur?.judgeWindows ?? '').split(',').map((x) => Number(x.trim())).filter((x) => Number.isFinite(x));
  if (parsed.length === 16) return parsed;
  if (cur?.judgePreset === 1) {
    return [-140, -90, -40, 40, 90, 140, -140, -90, -40, 40, 90, 140, -70, 70, -100, 100];
  }
  return [-220, -180, -80, 80, 180, 220, -220, -180, -80, 80, 180, 220, -140, 140, -100, 100];
}

function trimNum(n: number): string {
  return Number.isInteger(n) ? String(n) : String(n);
}

async function flushSave() {
  if (!store.settings) return;
  try {
    await saveSettings({ ...store.settings });
  } catch (e) {
    toast(errText(e), 'error');
  }
}

function patch(partial: Partial<GameSettings>, delay = 180) {
  if (!store.settings) return;
  Object.assign(store.settings, partial);
  if (saveTimer) window.clearTimeout(saveTimer);
  saveTimer = window.setTimeout(() => void flushSave(), delay);
}

watch(
  () => `${s.value?.judgePreset ?? 0}|${s.value?.judgeWindows ?? ''}`,
  () => {
    const vals = judgeWindowValues();
    for (let i = 0; i < 16; i++) windowTexts[i] = trimNum(vals[i] ?? 0);
  },
  { immediate: true },
);

function getSwitch(key: keyof GameSettings): boolean {
  return s.value ? Boolean(s.value[key]) : false;
}

function toggleSwitch(key: keyof GameSettings) {
  patch({ [key]: !getSwitch(key) } as Partial<GameSettings>, 0);
}

function onWindowInput(index: number, raw: string) {
  windowTexts[index] = raw;
  const v = Number(raw.trim());
  if (raw.trim() === '' || !Number.isFinite(v)) return;
  const arr = judgeWindowValues();
  arr[index] = v;
  patch({ judgeWindows: arr.join(',') }, 250);
}

function onEncoderInput(key: 'encoderAvc' | 'encoderHevc', raw: string) {
  patch({ [key]: raw } as Partial<GameSettings>, 300);
}

async function importPacks() {
  busy.value = true;
  try {
    const res = await call<{ count: number; packs: Pack[] }>('pick.respack');
    if (res.count > 0) {
      store.packs = res.packs;
      await refreshConfigState();
      toast(`已导入 ${res.count} 个资源包`, 'success');
    }
  } catch (e) {
    toast(errText(e), 'error');
  } finally {
    busy.value = false;
  }
}

async function deletePack(pack: Pack) {
  pendingDelete.value = null;
  try {
    await call('packs.remove', { path: pack.path });
    await refreshPacks();
    await refreshConfigState();
    toast(`已删除资源包：${pack.name}`, 'success');
  } catch (e) {
    toast(errText(e), 'error');
  }
}

async function grantStorage() {
  await requestStorage();
}

async function resetSettings() {
  confirmReset.value = false;
  try {
    store.settings = await call<GameSettings>('settings.reset');
    await Promise.all([refreshConfigState(), refreshPacks()]);
    toast('已恢复全部默认设置', 'success');
  } catch (e) {
    toast(errText(e), 'error');
  }
}

onMounted(() => {
  void refreshPacks();
  void refreshConfigState();
});
</script>

<template>
  <div class="m-page">
    <div class="m-topbar">
      <div class="m-topbar__title">设置</div>
      <div class="m-topbar__spacer" />
      <v-btn size="small" variant="text" @click="confirmReset = true">重置</v-btn>
    </div>

    <div v-if="s" class="m-scroll">
      <!-- 通用 -->
      <div class="m-section">
        <div class="m-section__head"><div class="m-section__title">设置</div></div>
        <div class="m-section__body m-grid">
          <div v-for="item in switches" :key="item.key" class="m-field">
            <div class="m-field__label">{{ item.label }}</div>
            <div class="m-field__control">
              <button
                type="button"
                class="m-toggle"
                :class="{ 'm-toggle--on': getSwitch(item.key) }"
                @click="toggleSwitch(item.key)"
              >
                {{ getSwitch(item.key) ? '✓' : '×' }}
              </button>
            </div>
          </div>
        </div>
        <div class="m-section__body" style="padding-top: 0">
          <div class="m-field">
            <div class="m-field__label">音乐音量</div>
            <div class="m-field__control m-field__control--grow">
              <v-slider :model-value="s.musicVolume" :min="0" :max="1" :step="0.01" hide-details density="compact" @update:model-value="(v: number) => patch({ musicVolume: v })" />
              <span class="m-muted" style="width: 38px; text-align: right">{{ Math.round(s.musicVolume * 100) }}%</span>
            </div>
          </div>
          <div class="m-field">
            <div class="m-field__label">音效音量</div>
            <div class="m-field__control m-field__control--grow">
              <v-slider :model-value="s.sfxVolume" :min="0" :max="1" :step="0.01" hide-details density="compact" @update:model-value="(v: number) => patch({ sfxVolume: v })" />
              <span class="m-muted" style="width: 38px; text-align: right">{{ Math.round(s.sfxVolume * 100) }}%</span>
            </div>
          </div>
          <div class="m-field">
            <div class="m-field__label">谱面偏移</div>
            <div class="m-field__control m-field__control--grow">
              <v-slider :model-value="s.offsetMs" :min="-200" :max="200" :step="1" hide-details density="compact" @update:model-value="(v: number) => patch({ offsetMs: v })" />
              <span class="m-muted" style="width: 60px; text-align: right">{{ s.offsetMs > 0 ? '+' : '' }}{{ Math.round(s.offsetMs) }} ms</span>
            </div>
          </div>
          <div class="m-field">
            <div class="m-field__label">下落速度</div>
            <div class="m-field__control m-field__control--grow">
              <v-slider :model-value="s.speed" :min="0.5" :max="2" :step="0.05" hide-details density="compact" @update:model-value="(v: number) => patch({ speed: v })" />
              <span class="m-muted" style="width: 60px; text-align: right">{{ s.speed.toFixed(2) }}x</span>
            </div>
          </div>
          <div class="m-field">
            <div class="m-field__label">任务条宽度</div>
            <div class="m-field__control m-field__control--grow">
              <v-slider :model-value="s.stripWidth" :min="15" :max="100" :step="1" hide-details density="compact" @update:model-value="(v: number) => patch({ stripWidth: Math.round(v) })" />
              <span class="m-muted" style="width: 42px; text-align: right">{{ s.stripWidth }}%</span>
            </div>
          </div>
        </div>
      </div>

      <!-- 判定机制 -->
      <div class="m-section">
        <div class="m-section__head"><div class="m-section__title">判定机制</div></div>
        <div class="m-section__body">
          <div class="m-grid">
            <div class="m-field">
              <div class="m-field__label">判定宽度</div>
              <div class="m-field__control">
                <v-select
                  :model-value="s.judgePreset"
                  :items="judgePresetNames.map((label, value) => ({ title: label, value }))"
                  density="compact"
                  variant="outlined"
                  hide-details
                  @update:model-value="(v: number) => patch({ judgePreset: Number(v) }, 0)"
                />
              </div>
            </div>
            <div class="m-field">
              <div class="m-field__label">判定模式</div>
              <div class="m-field__control">
                <v-select
                  :model-value="s.judgeMode"
                  :items="judgeModeNames.map((label, value) => ({ title: label, value }))"
                  density="compact"
                  variant="outlined"
                  hide-details
                  @update:model-value="(v: number) => patch({ judgeMode: Number(v) }, 0)"
                />
              </div>
            </div>
            <template v-if="s.judgePreset === 2">
              <div v-for="(label, i) in windowLabels" :key="label" class="m-field">
                <div class="m-field__label">{{ label }}</div>
                <div class="m-field__control">
                  <v-text-field
                    :model-value="windowTexts[i]"
                    density="compact"
                    variant="outlined"
                    hide-details
                    inputmode="decimal"
                    @update:model-value="(v) => onWindowInput(i, String(v ?? ''))"
                  />
                </div>
              </div>
            </template>
          </div>
          <div class="m-hint">
            判定宽度与判定模式只作用于手动游玩（预览与渲染照旧宽判）。自定义边界单位毫秒：提前为负、延后为正；TAP / HOLD 依次是 BAD-、GOOD-、PERFECT-、PERFECT+、GOOD+、BAD+，FLICK / DRAG 只有 PERFECT 两侧。改完自动保存。
          </div>
        </div>
      </div>

      <!-- DPR 编码器 -->
      <div class="m-section">
        <div class="m-section__head"><div class="m-section__title">DPR</div></div>
        <div class="m-section__body m-grid">
          <div class="m-field">
            <div class="m-field__label">FFmpeg 路径</div>
            <div class="m-field__control"><span class="m-muted">系统内置 MediaCodec（无需 FFmpeg）</span></div>
          </div>
          <div class="m-field">
            <div class="m-field__label">AVC 编码器</div>
            <div class="m-field__control"><span class="m-muted">{{ store.codecs.avc ? '系统 MediaCodec（可用）' : '不可用' }}</span></div>
          </div>
          <div class="m-field">
            <div class="m-field__label">HEVC 编码器</div>
            <div class="m-field__control"><span class="m-muted">{{ store.codecs.hevc ? '系统 MediaCodec（可用）' : '不可用' }}</span></div>
          </div>
          <div class="m-field">
            <div class="m-field__label">MPEG-4 编码器</div>
            <div class="m-field__control"><span class="m-muted">{{ store.codecs.mpeg4 ? '系统 MediaCodec（可用）' : '不可用' }}</span></div>
          </div>
        </div>
      </div>

      <!-- 资源包 -->
      <div class="m-section">
        <div class="m-section__head">
          <div class="m-section__title">资源包</div>
          <v-btn size="x-small" variant="tonal" color="primary" :loading="busy" @click="importPacks">导入 zip</v-btn>
        </div>
        <div class="m-section__body">
          <div v-if="!store.packs.length" class="m-muted">还没有资源包</div>
          <div v-for="pack in store.packs" :key="pack.path" class="m-list-row">
            <div style="flex: 1; min-width: 0">
              <div class="m-row" style="gap: 6px">
                <span class="text-body-2" style="overflow: hidden; text-overflow: ellipsis; white-space: nowrap">{{ pack.display }}</span>
                <v-chip size="x-small" :color="pack.kind === 'skin' ? 'primary' : 'grey'" variant="outlined">{{ pack.kindLabel }}</v-chip>
                <span v-if="!pack.complete" class="text-error text-caption">缺 {{ pack.missing.length }} 项</span>
              </div>
              <div class="m-muted">{{ pack.name }} · {{ pack.fileCount }} 项{{ pack.complete ? '' : ' · 缺 ' + pack.missing.join('、') }}</div>
            </div>
            <v-btn size="x-small" variant="text" color="error" @click="pendingDelete = pack">删除</v-btn>
          </div>
          <div class="m-hint">
            支持 appendant.outline / official / old / retri / rr / milthm（皮肤包）与 lava / spas / qzk / cp / message（演出包）。导入后皮肤在「渲染 → 资源包 → 资源包路径」里选，演出包按谱面自动取用；演出贴图是启动时缓存的，换包后重启应用生效。
          </div>
          <div class="m-hint">也可以直接把 zip 拷到 {{ store.dataRoot }}/appendant，文件名必须是 appendant.&lt;名字&gt;.zip。</div>
        </div>
      </div>

      <!-- 输出与权限 -->
      <div class="m-section">
        <div class="m-section__head"><div class="m-section__title">输出与存储权限</div></div>
        <div class="m-section__body">
          <div class="m-row m-row--wrap">
            <div style="flex: 1; min-width: 200px">
              <div class="text-caption">成片 / 网上渲染回传（video，应用专属外部目录，无需额外存储权限）：</div>
              <div class="text-caption" style="color: #a78bfa; word-break: break-all">{{ store.videoOutDir || store.outDir }}</div>
              <div class="text-caption mt-1">转谱 / 分数计算器 / 谱面修改 / 噪域 / 编辑器导出（chart）：</div>
              <div class="text-caption" style="color: #a78bfa; word-break: break-all">{{ store.chartOutDir || store.outDir }}</div>
              <div class="text-caption" :class="store.storage.granted ? 'm-muted' : 'text-error'">
                目录状态：{{ store.storage.granted ? '可写' : '不可写，请检查应用存储空间' }}
              </div>
            </div>
            <v-btn size="small" variant="tonal" @click="refreshConfigState">刷新目录状态</v-btn>
          </div>
        </div>
      </div>

      <!-- 调试 -->
      <div class="m-section">
        <div class="m-section__head"><div class="m-section__title">调试</div></div>
        <div class="m-section__body">
          <div class="m-field">
            <div class="m-field__label">显示调试项</div>
            <div class="m-field__control">
              <button type="button" class="m-toggle" :class="{ 'm-toggle--on': s.debugEnabled }" @click="patch({ debugEnabled: !s.debugEnabled }, 0)">
                {{ s.debugEnabled ? '✓' : '×' }}
              </button>
            </div>
          </div>
          <template v-if="s.debugEnabled">
            <div class="m-field">
              <div class="m-field__label">AVC 编码器名称</div>
              <div class="m-field__control m-field__control--grow">
                <v-text-field :model-value="s.encoderAvc" density="compact" variant="outlined" hide-details @update:model-value="(v) => onEncoderInput('encoderAvc', String(v ?? ''))" />
              </div>
            </div>
            <div class="m-field">
              <div class="m-field__label">HEVC 编码器名称</div>
              <div class="m-field__control m-field__control--grow">
                <v-text-field :model-value="s.encoderHevc" density="compact" variant="outlined" hide-details @update:model-value="(v) => onEncoderInput('encoderHevc', String(v ?? ''))" />
              </div>
            </div>
          </template>
          <div class="m-hint">留空自动选择系统编码器。</div>
        </div>
      </div>

      <!-- 关于 -->
      <div class="m-section">
        <div class="m-section__head"><div class="m-section__title">关于</div></div>
        <div class="m-section__body">
          <div class="m-grid">
            <div class="m-field"><div class="m-field__label">项目</div><div class="m-field__control"><span class="m-muted">DPRecorder-Next Android 移植 (v{{ store.version }})</span></div></div>
            <div class="m-field"><div class="m-field__label">作者</div><div class="m-field__control"><span class="m-muted">DaogeMM</span></div></div>
            <div class="m-field"><div class="m-field__label">上游</div><div class="m-field__control"><span class="m-muted">github.com/DaogeMM/DPRecorder</span></div></div>
            <div class="m-field">
              <div class="m-field__label">仓库</div>
              <div class="m-field__control"><v-btn size="x-small" variant="text" color="primary" @click="openUrl('https://github.com/DaogeMM/DPRecorder')">查看仓库 ›</v-btn></div>
            </div>
            <div class="m-field">
              <div class="m-field__label">上游项目</div>
              <div class="m-field__control"><v-btn size="x-small" variant="text" color="primary" @click="openUrl('https://github.com/Phira-Pro/Phira-Pro')">Phira-Pro ›</v-btn></div>
            </div>
            <div class="m-field">
              <div class="m-field__label">许可证</div>
              <div class="m-field__control"><v-btn size="x-small" variant="text" color="primary" @click="openUrl('https://github.com/DaogeMM/DPRecorder/blob/master/LICENSE')">GPL-3.0 ›</v-btn></div>
            </div>
            <div class="m-field m-field--wide"><div class="m-field__label">声明</div><div class="m-field__control"><span class="m-muted">本项目为非官方移植，资源与谱面版权归各自作者所有。</span></div></div>
          </div>
        </div>
      </div>
    </div>

    <v-dialog v-model="confirmReset" max-width="420">
      <v-card class="m-dialog-card">
        <v-card-title class="text-body-1 py-2 px-3">重置设置</v-card-title>
        <v-card-text class="pa-3">恢复全部默认值？渲染面板的参数不会重置。</v-card-text>
        <v-card-actions class="px-3 pb-3">
          <v-spacer />
          <v-btn variant="text" @click="confirmReset = false">取消</v-btn>
          <v-btn variant="flat" color="primary" @click="resetSettings">重置</v-btn>
        </v-card-actions>
      </v-card>
    </v-dialog>

    <v-dialog :model-value="pendingDelete !== null" max-width="420" @update:model-value="pendingDelete = null">
      <v-card v-if="pendingDelete" class="m-dialog-card">
        <v-card-title class="text-body-1 py-2 px-3">删除资源包</v-card-title>
        <v-card-text class="pa-3">从 appendant/ 里删除 {{ pendingDelete.name }}.zip？原文件不在别处，删掉就得重新导入。</v-card-text>
        <v-card-actions class="px-3 pb-3">
          <v-spacer />
          <v-btn variant="text" @click="pendingDelete = null">取消</v-btn>
          <v-btn variant="flat" color="error" @click="deletePack(pendingDelete)">删除</v-btn>
        </v-card-actions>
      </v-card>
    </v-dialog>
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
