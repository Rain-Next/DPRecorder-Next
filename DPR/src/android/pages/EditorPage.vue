<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue';
import { call } from '../bridge';
import type { DraftLane, DraftMedia, EditorDraft } from '../types';
import { ensureStorage, errText, formatSeconds, loadImageDataUrl, navigate, store, toast } from '../store';
import NumField from '../components/NumField.vue';

const draft = ref<EditorDraft | null>(null);
const duration = ref(0);
const status = ref('');
const selected = ref<string>('music');
const tab = ref<'media' | 'info'>('media');
const coverUrl = ref('');
const loading = ref(true);
const exporting = ref(false);
const targetMenu = ref<{ media: DraftMedia; targets: { label: string; next: EditorDraft }[] } | null>(null);
let saveTimer: number | undefined;
let saving = false;

const KIND_LABEL: Record<string, string> = { chart: '谱面', music: '音乐', cover: '曲绘', lyric: '歌词' };

function kindLabel(kind: string): string {
  return KIND_LABEL[kind] ?? '素材';
}

const info = computed(() => draft.value?.info ?? { name: '', difficulty: '', charter: '', composer: '' });

const rows = computed(() => {
  const d = draft.value;
  if (!d) return [];
  const total = Math.max(duration.value, 10);
  const list: {
    id: string;
    label: string;
    detail: string;
    start: number;
    length: number;
    lane: DraftLane | null;
  }[] = [
    { id: 'music', label: '音乐', detail: d.music?.name ?? '（空）', start: 0, length: d.music ? duration.value : 0, lane: null },
    { id: 'chart', label: '谱面', detail: d.chart?.name ?? '（空）', start: 0, length: d.chart ? duration.value : 0, lane: null },
    { id: 'cover', label: '曲绘', detail: d.cover?.name ?? '（空）', start: 0, length: d.cover ? duration.value : 0, lane: null },
  ];
  d.lanes.forEach((lane) => {
    list.push({
      id: lane.id,
      label: lane.name || '轨道',
      detail: lane.media?.name ?? (lane.text || '（空）'),
      start: lane.start,
      length: lane.length > 0 ? lane.length : duration.value,
      lane,
    });
  });
  return list.map((r) => ({
    ...r,
    startFrac: Math.min(1, Math.max(0, r.start / total)),
    lenFrac: r.length > 0 ? Math.min(1 - Math.min(1, Math.max(0, r.start / total)), Math.max(0.02, r.length / total)) : 0,
  }));
});

const selectedLane = computed(() => draft.value?.lanes.find((l) => l.id === selected.value) ?? null);
const selectedMainKind = computed<'music' | 'chart' | 'cover' | null>(() => {
  if (selected.value === 'music') return 'music';
  if (selected.value === 'chart') return 'chart';
  if (selected.value === 'cover') return 'cover';
  return null;
});

const rulerStep = computed(() => {
  const total = Math.max(duration.value, 10);
  const target = total / 10;
  if (target <= 1) return 1;
  if (target <= 2) return 2;
  if (target <= 5) return 5;
  if (target <= 10) return 10;
  if (target <= 30) return 30;
  return 60;
});

const rulerTicks = computed(() => {
  const total = Math.max(duration.value, 10);
  const ticks: number[] = [];
  for (let t = 0; t <= total + 0.001; t += rulerStep.value) ticks.push(t);
  return ticks;
});

async function refreshCover() {
  coverUrl.value = await loadImageDataUrl(draft.value?.cover?.path ?? null);
}

async function saveNow() {
  if (!draft.value) return;
  if (saving) {
    if (!saveTimer) {
      saveTimer = window.setTimeout(() => {
        saveTimer = undefined;
        void saveNow();
      }, 160);
    }
    return;
  }
  saving = true;
  try {
    await call('editor.save', { draft: draft.value });
  } catch (e) {
    status.value = `保存失败：${errText(e)}`;
  } finally {
    saving = false;
  }
}

function apply(next: EditorDraft) {
  const prevMusic = draft.value?.music?.path;
  const prevCover = draft.value?.cover?.path ?? null;
  draft.value = next;
  if ((next.cover?.path ?? null) !== prevCover) void refreshCover();
  if (next.music?.path !== prevMusic) {
    if (next.music?.path) {
      void call<{ duration: number }>('editor.duration', { path: next.music.path })
        .then((r) => { duration.value = r.duration || 0; })
        .catch(() => { duration.value = 0; });
    } else {
      duration.value = 0;
    }
  }
  if (saveTimer) window.clearTimeout(saveTimer);
  saveTimer = window.setTimeout(() => {
    saveTimer = undefined;
    void saveNow();
  }, 280);
}

function withMedia(d: EditorDraft, m: DraftMedia): EditorDraft {
  const library = d.media.some((x) => x.path === m.path) ? d.media : [...d.media, m];
  const next = { ...d, media: library };
  if (m.kind === 'chart') next.chart = m;
  else if (m.kind === 'music') next.music = m;
  else if (m.kind === 'cover') next.cover = m;
  return next;
}

function forgetMedia(d: EditorDraft, path: string): EditorDraft {
  return {
    ...d,
    chart: d.chart?.path === path ? null : d.chart,
    music: d.music?.path === path ? null : d.music,
    cover: d.cover?.path === path ? null : d.cover,
    media: d.media.filter((m) => m.path !== path),
    lanes: d.lanes.map((lane) => (lane.media?.path === path ? { ...lane, media: null } : lane)),
  };
}

function setMainTrack(d: EditorDraft, kind: string, m: DraftMedia | null): EditorDraft {
  if (kind === 'music') return { ...d, music: m };
  if (kind === 'chart') return { ...d, chart: m };
  if (kind === 'cover') return { ...d, cover: m };
  return d;
}

function addLane(kind: 'image' | 'text' | 'audio') {
  const d = draft.value;
  if (!d) return;
  const n = d.lanes.filter((l) => l.kind === kind).length + 1;
  const name = kind === 'text' ? `文字 ${n}` : kind === 'audio' ? `音频 ${n}` : `轨道 ${n}`;
  const lane: DraftLane = {
    id: `lane-${Date.now().toString(36)}-${d.lanes.length}`,
    name,
    media: null,
    start: 0,
    length: 0,
    kind,
    text: '',
    clips: [],
  };
  apply({ ...d, lanes: [...d.lanes, lane] });
  selected.value = lane.id;
}

function replaceLane(d: EditorDraft, next: DraftLane): EditorDraft {
  return { ...d, lanes: d.lanes.map((l) => (l.id === next.id ? next : l)) };
}

function setLaneField(lane: DraftLane | null, key: 'start' | 'length', value: number) {
  const d = draft.value;
  if (!d || !lane) return;
  apply(replaceLane(d, { ...lane, [key]: Math.max(0, value) }));
}

function removeLane(id: string) {
  const d = draft.value;
  if (!d) return;
  apply({ ...d, lanes: d.lanes.filter((l) => l.id !== id) });
  selected.value = '';
}

function targetsForMedia(media: DraftMedia): { label: string; next: EditorDraft }[] {
  const d = draft.value;
  if (!d) return [];
  const out: { label: string; next: EditorDraft }[] = [];
  if (media.kind === 'chart' || media.kind === 'music' || media.kind === 'cover') {
    out.push({ label: `放到${kindLabel(media.kind)}主轨`, next: withMedia(d, media) });
  }
  const inLibrary = d.media.some((x) => x.path === media.path) ? d : { ...d, media: [...d.media, media] };
  d.lanes.forEach((lane) => {
    const accepts =
      (lane.kind === 'image' && media.kind === 'cover') ||
      (lane.kind === 'audio' && media.kind === 'music') ||
      (lane.kind === 'text' && media.kind === 'lyric');
    if (accepts) {
      out.push({
        label: `放到「${lane.name || '轨道'}」`,
        next: replaceLane(inLibrary, { ...lane, media }),
      });
    }
  });
  return out;
}

function clickMedia(media: DraftMedia) {
  const targets = targetsForMedia(media);
  const only = targets[0];
  if (targets.length === 1 && only) {
    apply(only.next);
    status.value = `已把「${media.name}」${only.label.replace(/^放到/, '')}`;
  } else if (targets.length > 1) {
    targetMenu.value = { media, targets };
  }
}

function pickTarget(index: number) {
  const menu = targetMenu.value;
  targetMenu.value = null;
  if (!menu) return;
  const t = menu.targets[index];
  if (!t) return;
  apply(t.next);
  status.value = `已把「${menu.media.name}」${t.label.replace(/^放到/, '')}`;
}

function isOnTrack(media: DraftMedia): boolean {
  const d = draft.value;
  if (!d) return false;
  if (media.kind === 'chart') return d.chart?.path === media.path;
  if (media.kind === 'music') return d.music?.path === media.path;
  if (media.kind === 'cover') return d.cover?.path === media.path;
  return d.lanes.some((l) => l.media?.path === media.path);
}

async function importMedia() {
  const d = draft.value;
  if (!d) return;
  try {
    if (saveTimer) {
      window.clearTimeout(saveTimer);
      saveTimer = undefined;
      await saveNow();
    }
    const res = await call<{ draft: EditorDraft; status: string }>('pick.editorMedia', { draft: d });
    if (res?.draft) {
      draft.value = res.draft;
      status.value = res.status;
      await refreshCover();
    }
  } catch (e) {
    status.value = errText(e);
  }
}

function setDraftName(name: string) {
  if (draft.value) apply({ ...draft.value, name });
}

function setInfo(patch: Partial<typeof info.value>) {
  if (draft.value) apply({ ...draft.value, info: { ...draft.value.info, ...patch } });
}

function clearMainTrack() {
  const d = draft.value;
  const kind = selectedMainKind.value;
  if (!d || !kind) return;
  apply(setMainTrack(d, kind, null));
}

async function doExport() {
  const d = draft.value;
  if (!d || exporting.value) return;
  if (saveTimer) {
    window.clearTimeout(saveTimer);
    saveTimer = undefined;
  }
  await saveNow();
  if (!(await ensureStorage())) {
    status.value = '需要授予「所有文件访问权限」才能导出';
    return;
  }
  exporting.value = true;
  try {
    const res = await call<{ path: string; name: string; outDir: string }>('editor.export', { id: d.id });
    status.value = `已导出：${res.name} → ${res.outDir}`;
    toast(`已导出 ${res.name}`, 'success');
  } catch (e) {
    status.value = `导出失败：${errText(e)}`;
  } finally {
    exporting.value = false;
  }
}

async function closeEditor() {
  if (saveTimer) {
    window.clearTimeout(saveTimer);
    saveTimer = undefined;
  }
  await saveNow();
  navigate('chart-edit');
}

async function loadDraft(id: string) {
  loading.value = true;
  draft.value = null;
  status.value = '';
  selected.value = 'music';
  tab.value = 'media';
  try {
    const res = await call<{ draft: EditorDraft; duration: number }>('editor.load', { id });
    draft.value = res.draft;
    duration.value = res.duration || 0;
    await refreshCover();
  } catch (e) {
    status.value = errText(e);
  } finally {
    loading.value = false;
  }
}

watch(
  () => store.editorDraftId,
  (id) => {
    if (store.route === 'editor' && id) void loadDraft(id);
  },
);

onMounted(() => {
  const id = store.editorDraftId;
  if (id) void loadDraft(id);
  else loading.value = false;
});

onUnmounted(() => {
  if (saveTimer) {
    window.clearTimeout(saveTimer);
    saveTimer = undefined;
    void saveNow();
  }
});
</script>

<template>
  <div class="m-page">
    <div class="m-topbar">
      <v-btn icon="mdi-arrow-left" size="small" variant="text" @click="closeEditor" />
      <div class="m-topbar__title" style="max-width: 38%">{{ draft?.name || '编辑窗口' }}</div>
      <div class="m-topbar__spacer" />
      <v-btn size="small" variant="tonal" @click="closeEditor">关闭</v-btn>
      <v-btn size="small" variant="flat" color="primary" :loading="exporting" :disabled="!draft" @click="doExport">导出 .pez</v-btn>
    </div>

    <div v-if="loading" class="m-scroll">
      <div class="m-card m-muted" style="text-align: center; padding: 28px 12px">加载草稿中…</div>
    </div>

    <div v-else-if="!draft" class="m-scroll">
      <div class="m-card m-muted" style="text-align: center; padding: 28px 12px">
        {{ status || '草稿不存在或读不出来' }}
        <div class="mt-3">
          <v-btn size="small" variant="tonal" @click="navigate('chart-edit')">返回编辑窗口</v-btn>
        </div>
      </div>
    </div>

    <div v-else class="m-scroll">
      <div class="m-muted mb-2" style="word-break: break-all">
        {{ status || draft.dir }}
      </div>

      <!-- 预览 -->
      <div class="m-editor-preview">
        <div
          v-if="coverUrl"
          class="m-editor-preview__blur"
          :style="{ backgroundImage: `url('${coverUrl}')` }"
        />
        <img v-if="coverUrl" :src="coverUrl" alt="" class="m-editor-preview__cover" />
        <div v-else class="m-editor-preview__empty">
          <v-icon size="36" color="grey-darken-1">mdi-image-outline</v-icon>
          <span class="m-muted mt-1">还没有曲绘</span>
        </div>
        <div class="m-editor-preview__meta">
          <div class="text-body-2" style="font-weight: 700">{{ info.name || '（还没写曲名）' }}</div>
          <div class="m-muted">
            {{ [info.difficulty, info.charter, info.composer].filter(Boolean).join('  ·  ') || '难度 / 谱师 / 曲师 还没填' }}
          </div>
        </div>
      </div>

      <!-- 素材 / 信息 -->
      <div class="m-section">
        <div class="m-section__head m-section__head--tabs" style="gap: 0; padding: 0; cursor: default">
          <button
            type="button"
            class="m-editor-tab"
            :class="{ 'm-editor-tab--on': tab === 'media' }"
            @click="tab = 'media'"
          >素材</button>
          <button
            type="button"
            class="m-editor-tab"
            :class="{ 'm-editor-tab--on': tab === 'info' }"
            @click="tab = 'info'"
          >信息</button>
        </div>

        <div v-if="tab === 'media'" class="m-section__body">
          <div class="m-btn-row mb-2">
            <span class="m-muted">素材库 {{ draft.media.length }}</span>
            <v-spacer />
            <v-btn size="x-small" variant="tonal" color="primary" @click="importMedia">+ 导入</v-btn>
          </div>
          <div v-if="!draft.media.length" class="m-muted" style="padding: 10px 0">
            点「导入」挑谱面 / 音频 / 曲绘 / 歌词（.lrc、.txt）。
          </div>
          <div v-for="m in draft.media" :key="m.path" class="m-list-row" style="cursor: pointer" @click="clickMedia(m)">
            <span class="text-caption" style="color: #a78bfa; font-weight: 700; width: 16px">{{ kindLabel(m.kind).slice(0, 1) }}</span>
            <div style="flex: 1; min-width: 0">
              <div class="text-body-2" style="overflow: hidden; text-overflow: ellipsis; white-space: nowrap">{{ m.name }}</div>
              <div class="m-muted">{{ kindLabel(m.kind) }}</div>
            </div>
            <span v-if="isOnTrack(m)" style="color: #a78bfa">●</span>
            <v-btn size="x-small" variant="text" color="error" @click.stop="apply(forgetMedia(draft, m.path))">×</v-btn>
          </div>
          <div class="m-hint">
            点素材会放到它对应的主轨；一张图既能当曲绘又属于某条图片轨时，会弹出可选位置。移除素材会同时清空它所在的轨道。
          </div>
        </div>

        <div v-else class="m-section__body">
          <div class="m-grid">
            <div class="m-field m-field--wide">
              <div class="m-field__label">草稿名</div>
              <div class="m-field__control m-field__control--grow">
                <v-text-field :model-value="draft.name" density="compact" variant="outlined" hide-details @update:model-value="(v) => setDraftName(String(v ?? ''))" />
              </div>
            </div>
            <div class="m-field m-field--wide">
              <div class="m-field__label">曲名</div>
              <div class="m-field__control m-field__control--grow">
                <v-text-field :model-value="info.name" density="compact" variant="outlined" hide-details @update:model-value="(v) => setInfo({ name: String(v ?? '') })" />
              </div>
            </div>
            <div class="m-field m-field--wide">
              <div class="m-field__label">难度（如 IN Lv.15）</div>
              <div class="m-field__control m-field__control--grow">
                <v-text-field :model-value="info.difficulty" density="compact" variant="outlined" hide-details @update:model-value="(v) => setInfo({ difficulty: String(v ?? '') })" />
              </div>
            </div>
            <div class="m-field">
              <div class="m-field__label">谱师</div>
              <div class="m-field__control m-field__control--grow">
                <v-text-field :model-value="info.charter" density="compact" variant="outlined" hide-details @update:model-value="(v) => setInfo({ charter: String(v ?? '') })" />
              </div>
            </div>
            <div class="m-field">
              <div class="m-field__label">曲师</div>
              <div class="m-field__control m-field__control--grow">
                <v-text-field :model-value="info.composer" density="compact" variant="outlined" hide-details @update:model-value="(v) => setInfo({ composer: String(v ?? '') })" />
              </div>
            </div>
          </div>
          <div class="m-hint">草稿名、曲名会自动保存；曲名和音乐是导出的必需项。</div>
        </div>
      </div>

      <!-- 时间轴 -->
      <div class="m-section">
        <div class="m-section__head" style="cursor: default">
          <div class="m-section__title">时间轴 · {{ formatSeconds(Math.max(duration, 10)) }}</div>
          <div class="m-btn-row" style="gap: 2px">
            <v-btn size="x-small" variant="text" @click="addLane('image')">+ 图片轨</v-btn>
            <v-btn size="x-small" variant="text" @click="addLane('text')">+ 文字轨</v-btn>
            <v-btn size="x-small" variant="text" @click="addLane('audio')">+ 音频轨</v-btn>
          </div>
        </div>
        <div class="m-section__body" style="padding: 8px 10px">
          <div class="m-timeline">
            <div class="m-timeline__ruler">
              <span
                v-for="t in rulerTicks"
                :key="t"
                class="m-timeline__tick"
                :style="{ left: `${(t / Math.max(duration, 10)) * 100}%` }"
              >{{ t === 0 ? '0s' : t === rulerTicks[rulerTicks.length - 1] ? formatSeconds(t) : '' }}</span>
            </div>
            <div
              v-for="row in rows"
              :key="row.id"
              class="m-timeline__row"
              :class="{ 'm-timeline__row--active': selected === row.id }"
              @click="selected = selected === row.id ? '' : row.id"
            >
              <div class="m-timeline__label">
                <span class="m-timeline__name">{{ row.label }}</span>
                <span class="m-timeline__detail">{{ row.detail }}</span>
              </div>
              <div class="m-timeline__track">
                <div
                  v-if="row.lenFrac > 0"
                  class="m-timeline__clip"
                  :class="{ 'm-timeline__clip--active': selected === row.id }"
                  :style="{ left: `${row.startFrac * 100}%`, width: `${row.lenFrac * 100}%` }"
                >
                  {{ row.label }}
                </div>
              </div>
            </div>
          </div>

          <div v-if="selected" class="m-timeline__sel">
            <template v-if="selectedLane">
              <span class="text-caption" style="max-width: 80px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap">{{ selectedLane.name }}</span>
              <span class="m-muted">起点</span>
              <div style="width: 68px">
                <NumField :model-value="selectedLane.start" @update:model-value="(v) => setLaneField(selectedLane, 'start', v)" />
              </div>
              <span class="m-muted">长度</span>
              <div style="width: 68px">
                <NumField :model-value="selectedLane.length" @update:model-value="(v) => setLaneField(selectedLane, 'length', v)" />
              </div>
              <v-spacer />
              <v-btn size="x-small" variant="text" color="error" @click="removeLane(selectedLane.id)">删除轨</v-btn>
            </template>
            <template v-else-if="selectedMainKind">
              <span class="m-muted" style="flex: 1">长度跟着音乐走（{{ formatSeconds(duration) }}）</span>
              <v-btn
                v-if="draft[selectedMainKind]"
                size="x-small"
                variant="text"
                color="error"
                @click="clearMainTrack"
              >清空这条轨</v-btn>
            </template>
          </div>
        </div>
      </div>
    </div>

    <!-- 素材放置位置菜单 -->
    <v-dialog :model-value="targetMenu !== null" max-width="420" @update:model-value="targetMenu = null">
      <v-card v-if="targetMenu" class="m-dialog-card">
        <v-card-title class="text-body-1 py-2 px-3">选择放置位置</v-card-title>
        <v-card-text class="pa-2">
          <div class="m-muted px-2 pb-2">「{{ targetMenu.media.name }}」可以放到：</div>
          <v-list density="compact" bg-color="transparent">
            <v-list-item
              v-for="(t, i) in targetMenu.targets"
              :key="i"
              :title="t.label"
              @click="pickTarget(i)"
            />
          </v-list>
        </v-card-text>
      </v-card>
    </v-dialog>
  </div>
</template>

<style scoped>
.m-editor-preview {
  position: relative;
  width: 100%;
  aspect-ratio: 16 / 9;
  background: #0b0b0e;
  border: 1px solid rgba(255, 255, 255, 0.12);
  overflow: hidden;
  margin-bottom: 10px;
  display: flex;
  align-items: center;
  justify-content: center;
}
.m-editor-preview__blur {
  position: absolute;
  inset: -10%;
  background-size: cover;
  background-position: center;
  filter: blur(18px) brightness(0.45);
}
.m-editor-preview__cover {
  position: relative;
  max-width: 100%;
  max-height: 100%;
  object-fit: contain;
}
.m-editor-preview__empty {
  display: flex;
  flex-direction: column;
  align-items: center;
}
.m-editor-preview__meta {
  position: absolute;
  left: 0;
  right: 0;
  bottom: 0;
  padding: 8px 10px;
  background: linear-gradient(transparent, rgba(0, 0, 0, 0.78));
}
.m-editor-tab {
  flex: 1;
  height: 38px;
  background: transparent;
  border: none;
  color: #8d8d98;
  font-size: 13px;
  cursor: pointer;
}
.m-editor-tab--on {
  color: #fff;
  background: #1e1e24;
  font-weight: 600;
}
.m-timeline {
  background: #101014;
  border: 1px solid rgba(255, 255, 255, 0.08);
  padding: 4px 6px 4px 8px;
}
.m-timeline__ruler {
  position: relative;
  height: 16px;
  margin-left: 104px;
  border-bottom: 1px solid rgba(255, 255, 255, 0.08);
}
.m-timeline__tick {
  position: absolute;
  bottom: 0;
  height: 100%;
  border-left: 1px solid rgba(255, 255, 255, 0.18);
  font-size: 8px;
  color: #6f6f7a;
  line-height: 10px;
  white-space: nowrap;
  padding-left: 2px;
}
.m-timeline__row {
  display: flex;
  align-items: center;
  height: 28px;
  cursor: pointer;
  border-bottom: 1px solid rgba(255, 255, 255, 0.04);
}
.m-timeline__row--active {
  background: rgba(109, 40, 217, 0.16);
}
.m-timeline__label {
  width: 104px;
  flex: none;
  display: flex;
  align-items: center;
  gap: 4px;
  overflow: hidden;
}
.m-timeline__name {
  font-size: 10px;
  color: #b9b9c6;
  width: 40px;
  flex: none;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.m-timeline__detail {
  font-size: 9px;
  color: #777784;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.m-timeline__track {
  position: relative;
  flex: 1;
  height: 100%;
  border-left: 1px solid rgba(255, 255, 255, 0.1);
}
.m-timeline__clip {
  position: absolute;
  top: 5px;
  height: 18px;
  background: #262632;
  border: 1px solid rgba(255, 255, 255, 0.16);
  font-size: 9px;
  color: #c8c8d4;
  line-height: 16px;
  padding: 0 4px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  box-sizing: border-box;
}
.m-timeline__clip--active {
  background: #4c1d95;
  border-color: #a78bfa;
  color: #fff;
}
.m-timeline__sel {
  display: flex;
  align-items: center;
  gap: 6px;
  padding-top: 8px;
  flex-wrap: wrap;
}
</style>
