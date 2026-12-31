<script setup lang="ts">
import { computed, ref } from 'vue';
import { call } from '../bridge';
import type { PickedPath } from '../types';
import { ensureStorage, errText, store } from '../store';
import OutList from './OutList.vue';

const props = defineProps<{ kind: 'berry' | 'pjsk' }>();

interface PackageEntry {
  index: number;
  title: string;
  artist: string;
  charter: string;
  difficulty: string;
  level: number;
  notes: number;
  duration: number;
  bpm: number;
}

const lineY = ref('0.12');
const speed = ref('2.7');
const width = ref('1');
const dragWidth = ref('1');
const level = ref('0');
const delay = ref('0');

const inputPath = ref('');
const inputName = ref('');
const charts = ref<PackageEntry[]>([]);
const selected = ref(0);
const message = ref('');
const busy = ref(false);
const picking = ref(false);
const outRef = ref<InstanceType<typeof OutList> | null>(null);

const title = computed(() => (props.kind === 'berry' ? 'Berry 导入' : 'Pjsk 导入'));
const hint = computed(() =>
  props.kind === 'berry'
    ? '把 Berry Melody 的谱面文本 / 谱面包转成 Phira 谱面（chart.pec + info.yml）'
    : '把 Project SEKAI 的谱面包（manifest.json + score.json）转成 Phira 谱面',
);
const target = computed(() => charts.value[selected.value] ?? null);

async function pickFile() {
  if (picking.value || busy.value) return;
  picking.value = true;
  try {
    const res = await call<PickedPath | null>('pick.any', {
      subdir: props.kind === 'berry' ? 'dpe/berry' : 'dpe/pjsk',
    });
    if (res) await open(res.path, res.name);
  } catch (e) {
    message.value = errText(e);
  } finally {
    picking.value = false;
  }
}

async function open(path: string, name: string) {
  inputPath.value = path;
  inputName.value = name;
  charts.value = [];
  selected.value = 0;
  message.value = '';
  busy.value = true;
  try {
    const o = await call<Record<string, any>>('tools.package.probe', { kind: props.kind, path });
    if (o.error) {
      message.value = `解析失败：${String(o.error).slice(0, 160)}`;
      return;
    }
    const arr = Array.isArray(o.charts) ? o.charts : [];
    charts.value = arr.map((e: any, i: number) => ({
      index: Number(e.index ?? i),
      title: String(e.title || e.file || ''),
      artist: String(e.artist ?? ''),
      charter: String(e.charter ?? ''),
      difficulty: String(e.difficulty ?? ''),
      level: Number(e.level ?? 0),
      notes: Number(e.notes ?? 0),
      duration: Number(e.duration ?? 0),
      bpm: Number(e.bpm ?? 0),
    }));
    if (!charts.value.length) message.value = '这个文件里没有能转换的谱面';
  } catch (e) {
    message.value = `读不出这份谱面：${errText(e)}`;
  } finally {
    busy.value = false;
  }
}

async function convert() {
  if (!inputPath.value || !target.value || busy.value) return;
  if (!(await ensureStorage())) {
    message.value = '需要授予「所有文件访问权限」才能写入 .pez（可到设置页授权）';
    return;
  }
  busy.value = true;
  message.value = '';
  try {
    const args: Record<string, unknown> = {
      kind: props.kind,
      path: inputPath.value,
      chart: target.value.index,
      lineY: Number(lineY.value) || 0.12,
      speed: Number(speed.value) || 2.7,
      width: Number(width.value) || 1,
      level: Number(level.value) || 0,
      delay: Number(delay.value) || 0,
    };
    if (props.kind === 'pjsk') args.dragWidth = Number(dragWidth.value) || 1;
    const res = await call<{ result: Record<string, any>; outDir: string }>('tools.package.convert', args);
    const r = res.result ?? {};
    message.value = r.error
      ? `转换失败：${String(r.error).slice(0, 160)}`
      : `已生成 ${r.name}.pez（${r.notes} 键）→ ${res.outDir}`;
    await outRef.value?.refresh();
  } catch (e) {
    message.value = `转换失败：${errText(e)}`;
  } finally {
    busy.value = false;
  }
}
</script>

<template>
  <div class="m-page">
    <div class="m-topbar">
      <div class="m-topbar__title">{{ title }}</div>
      <div class="m-topbar__spacer" />
      <v-btn size="small" variant="tonal" color="primary" :loading="picking || busy" @click="pickFile">选择谱面文件</v-btn>
    </div>

    <div class="m-scroll">
      <div class="m-hint">{{ hint }}，产物统一落到 {{ (store.chartOutDir || store.outDir) }}。</div>
      <div v-if="inputName" class="m-muted mb-2">{{ inputName }}</div>

      <template v-if="charts.length">
        <div class="m-section">
          <div class="m-section__head"><div class="m-section__title">谱面（{{ charts.length }} 张）</div></div>
          <div class="m-section__body">
            <div
              v-for="(e, i) in charts"
              :key="i"
              class="m-list-row"
              :class="{ 'm-list-row--active': i === selected }"
              style="cursor: pointer"
              @click="selected = i"
            >
              <div style="flex: 1; min-width: 0">
                <div class="text-body-2">{{ e.title }}</div>
                <div class="m-muted">
                  <template v-if="e.artist">{{ e.artist }} · </template>
                  {{ e.difficulty || '—' }}<template v-if="e.level > 0"> {{ e.level }}</template>
                  · {{ e.notes }} 键 · {{ e.duration.toFixed(0) }}s · BPM {{ e.bpm.toFixed(0) }}
                </div>
              </div>
            </div>
          </div>
        </div>

        <div class="m-section">
          <div class="m-section__head"><div class="m-section__title">转换参数</div></div>
          <div class="m-section__body m-grid">
            <div class="m-field">
              <div class="m-field__label">判定线高度</div>
              <div class="m-field__control"><v-text-field v-model="lineY" density="compact" variant="outlined" hide-details inputmode="decimal" /></div>
            </div>
            <div class="m-field">
              <div class="m-field__label">按键流速</div>
              <div class="m-field__control"><v-text-field v-model="speed" density="compact" variant="outlined" hide-details inputmode="decimal" /></div>
            </div>
            <div class="m-field">
              <div class="m-field__label">按键宽度</div>
              <div class="m-field__control"><v-text-field v-model="width" density="compact" variant="outlined" hide-details inputmode="decimal" /></div>
            </div>
            <div v-if="kind === 'pjsk'" class="m-field">
              <div class="m-field__label">Drag 宽度</div>
              <div class="m-field__control"><v-text-field v-model="dragWidth" density="compact" variant="outlined" hide-details inputmode="decimal" /></div>
            </div>
            <div class="m-field">
              <div class="m-field__label">等级覆盖（0 不覆盖）</div>
              <div class="m-field__control"><v-text-field v-model="level" density="compact" variant="outlined" hide-details inputmode="decimal" /></div>
            </div>
            <div class="m-field">
              <div class="m-field__label">延迟（秒）</div>
              <div class="m-field__control"><v-text-field v-model="delay" density="compact" variant="outlined" hide-details inputmode="decimal" /></div>
            </div>
          </div>
        </div>
      </template>

      <div v-if="message" class="m-hint" style="color: #a78bfa">{{ message }}</div>

      <OutList ref="outRef" kind="pez" hint="转换过的谱面会出现在这里" />
    </div>

    <div class="m-bottom">
      <span class="m-muted" style="flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap">
        {{ busy && !charts.length ? '读取中…' : message || (target ? `已选：${target.title}` : '先选择谱面文件') }}
      </span>
      <v-btn size="small" variant="flat" color="primary" :disabled="!target || busy" :loading="busy" @click="convert">
        转换并生成 .pez
      </v-btn>
    </div>
  </div>
</template>
