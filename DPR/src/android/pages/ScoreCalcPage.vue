<script setup lang="ts">
import { computed, onMounted, ref } from 'vue';
import { call } from '../bridge';
import type { PickedPath } from '../types';
import { ensureStorage, errText, store } from '../store';
import OutList from './OutList.vue';

interface StrategyRow {
  name: string;
  displayed: number;
  counts: number[];
  maxCombo: number;
  noteCount: number;
  accuracy: number;
  notes: unknown[];
}

const inputPath = ref('');
const inputName = ref('');
const infoName = ref('');
const infoDifficulty = ref('');
const counts = ref<number[]>([0, 0, 0, 0]);
const totalNotes = ref(0);
const totalScore = ref('1000000');
const targetScore = ref('900000');
const limit = ref('8');
const strategies = ref<StrategyRow[]>([]);
const selected = ref(-1);
const computedTotal = ref(1000000);
const computedTarget = ref(900000);
const probing = ref(false);
const computing = ref(false);
const writing = ref(false);
const message = ref('');
const outRef = ref<InstanceType<typeof OutList> | null>(null);

const current = computed(() => strategies.value[selected.value] ?? null);

async function pick() {
  try {
    const res = await call<PickedPath | null>('pick.any', { subdir: 'dpe_in' });
    if (!res) return;
    inputPath.value = res.path;
    inputName.value = res.name;
    await probe(res.path);
  } catch (e) {
    message.value = errText(e);
  }
}

async function probe(path: string) {
  probing.value = true;
  strategies.value = [];
  selected.value = -1;
  message.value = '';
  try {
    const o = await call<Record<string, any>>('tools.score.probe', { path });
    if (o.error) {
      message.value = `读取失败：${String(o.error).slice(0, 160)}`;
      inputPath.value = '';
      return;
    }
    const info = o.info ?? {};
    infoName.value = info.name || path.split('/').pop() || '';
    infoDifficulty.value =
      info.difficulty || [info.diff, info.level].filter(Boolean).join(' ').trim();
    counts.value = [o.tap ?? 0, o.hold ?? 0, o.drag ?? 0, o.flick ?? 0];
    totalNotes.value = o.total > 0 ? o.total : counts.value.reduce((a, b) => a + b, 0);
    const declared = info.scoreTotal > 0 ? info.scoreTotal : 1000000;
    totalScore.value = String(declared);
    targetScore.value = String(Math.round(declared * 0.9));
    computedTotal.value = declared;
    computedTarget.value = Math.round((declared * 9) / 10);
  } catch (e) {
    message.value = `读不出这份谱面：${errText(e)}`;
    inputPath.value = '';
  } finally {
    probing.value = false;
  }
}

async function compute() {
  if (!inputPath.value || computing.value) return;
  const total = Math.max(1, Number(totalScore.value) || 1000000);
  const target = Math.max(0, Number(targetScore.value) || 900000);
  const lim = Math.min(24, Math.max(1, Number(limit.value) || 8));
  computing.value = true;
  message.value = '';
  selected.value = -1;
  try {
    const raw = await call<any>('tools.score.plan', {
      path: inputPath.value,
      total,
      target,
      limit: lim,
    });
    computedTotal.value = total;
    computedTarget.value = target;
    let list: any[];
    if (Array.isArray(raw)) list = raw;
    else {
      message.value = `计算失败：${String(raw?.error ?? '未知错误').slice(0, 160)}`;
      return;
    }
    strategies.value = list.map((o) => ({
      name: String(o.name ?? ''),
      displayed: Number(o.displayed ?? 0),
      counts: Array.isArray(o.counts) ? o.counts.map(Number) : [0, 0, 0, 0],
      maxCombo: Number(o.maxCombo ?? 0),
      noteCount: Number(o.noteCount ?? 0),
      accuracy: Number(o.accuracy ?? 0),
      notes: Array.isArray(o.notes) ? o.notes : [],
    }));
    if (!strategies.value.length) message.value = '这组目标分算不出候选策略，换个目标分试试';
    else selected.value = 0;
  } catch (e) {
    message.value = `计算失败：${errText(e)}`;
  } finally {
    computing.value = false;
  }
}

async function write() {
  const s = current.value;
  if (!inputPath.value || !s || writing.value) return;
  if (!(await ensureStorage())) {
    message.value = '需要授予「所有文件访问权限」才能写入谱面（可到设置页授权）';
    return;
  }
  writing.value = true;
  message.value = '';
  try {
    const res = await call<{ raw: string; path: string; outDir: string }>('tools.score.write', {
      source: inputPath.value,
      name: s.name,
      noteCount: s.noteCount,
      perfect: s.counts[0],
      good: s.counts[1],
      bad: s.counts[2],
      miss: s.counts[3],
      maxCombo: s.maxCombo,
      notesJson: JSON.stringify(s.notes),
      scoreTotal: computedTotal.value,
      targetScore: computedTarget.value,
    });
    if (res.raw.trim().startsWith('{') && res.raw.includes('"error"')) {
      message.value = `写入失败：${String(res.raw).slice(0, 160)}`;
    } else {
      message.value = `已写入 ${res.path.split('/').pop()} → ${res.outDir}`;
    }
    await outRef.value?.refresh();
  } catch (e) {
    message.value = `写入失败：${errText(e)}`;
  } finally {
    writing.value = false;
  }
}

onMounted(() => {
  void outRef.value?.refresh();
});
</script>

<template>
  <div class="m-page">
    <div class="m-topbar">
      <div class="m-topbar__title">分数计算器</div>
      <div class="m-topbar__spacer" />
      <v-btn size="small" variant="tonal" color="primary" :loading="probing" @click="pick">选择谱面</v-btn>
    </div>

    <div class="m-scroll">
      <div class="m-hint">导入一张谱面，按指定分数反推判定策略，写成新谱面包。产物统一落到 {{ (store.chartOutDir || store.outDir) }}。</div>

      <div class="m-section">
        <div class="m-section__head"><div class="m-section__title">输入</div></div>
        <div class="m-section__body">
          <div class="m-row m-row--wrap">
            <v-btn size="small" variant="tonal" :color="inputPath ? undefined : 'primary'" :loading="probing" @click="pick">选择谱面</v-btn>
            <span class="m-muted">{{ inputName || '未选择' }}</span>
          </div>
          <template v-if="inputPath">
            <div class="m-row mt-2 m-row--wrap">
              <b class="text-body-2">{{ infoName }}</b>
              <v-chip size="x-small" color="primary" variant="tonal">{{ infoDifficulty || '—' }}</v-chip>
            </div>
            <div class="m-muted mt-1">
              {{ totalNotes }} 键 · TAP {{ counts[0] }} / HOLD {{ counts[1] }} / DRAG {{ counts[2] }} / FLICK {{ counts[3] }}
            </div>
          </template>
        </div>
      </div>

      <div v-if="inputPath" class="m-section">
        <div class="m-section__head"><div class="m-section__title">目标分与策略</div></div>
        <div class="m-section__body">
          <div class="m-grid">
            <div class="m-field">
              <div class="m-field__label">总分</div>
              <div class="m-field__control"><v-text-field v-model="totalScore" density="compact" variant="outlined" hide-details inputmode="numeric" /></div>
            </div>
            <div class="m-field">
              <div class="m-field__label">目标分</div>
              <div class="m-field__control"><v-text-field v-model="targetScore" density="compact" variant="outlined" hide-details inputmode="numeric" /></div>
            </div>
            <div class="m-field">
              <div class="m-field__label">候选数上限</div>
              <div class="m-field__control"><v-text-field v-model="limit" density="compact" variant="outlined" hide-details inputmode="numeric" /></div>
            </div>
          </div>
          <div class="m-btn-row mt-2">
            <v-btn size="small" variant="flat" color="primary" :loading="computing" @click="compute">计算候选策略</v-btn>
            <v-btn size="small" variant="tonal" :disabled="!current || writing" :loading="writing" @click="write">写入选中策略</v-btn>
          </div>

          <div v-if="strategies.length" class="mt-2">
            <div
              v-for="(s, i) in strategies"
              :key="i"
              class="m-list-row"
              :class="{ 'm-list-row--active': i === selected }"
              style="cursor: pointer"
              @click="selected = i"
            >
              <div style="flex: 1; min-width: 0">
                <div class="text-body-2">{{ s.name }}</div>
                <div class="m-muted">
                  P {{ s.counts[0] }} / G {{ s.counts[1] }} / B {{ s.counts[2] }} / M {{ s.counts[3] }}
                  · 最大连击 {{ s.maxCombo }} · {{ (s.accuracy * 100).toFixed(2) }}%
                </div>
              </div>
              <v-chip v-if="i === selected" size="x-small" color="primary" variant="flat">已选</v-chip>
            </div>
          </div>
          <div v-if="message" class="m-hint" style="color: #a78bfa">{{ message }}</div>
        </div>
      </div>

      <OutList ref="outRef" kind="pez" hint="写好的谱面包会出现在这里" />
    </div>

    <div class="m-bottom">
      <span class="m-muted" style="flex: 1; overflow: hidden; text-overflow: ellipsis; white-space: nowrap">
        {{ probing ? '读取谱面中…' : computing ? '计算中…' : writing ? '写入中…' : message || '选择谱面并设定目标分' }}
      </span>
      <v-btn size="small" variant="tonal" :disabled="!inputPath" :loading="probing" @click="inputPath && probe(inputPath)">重新读取</v-btn>
      <v-btn size="small" variant="flat" color="primary" :disabled="!current || writing" :loading="writing" @click="write">
        写入谱面
      </v-btn>
    </div>
  </div>
</template>
