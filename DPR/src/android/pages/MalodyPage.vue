<script setup lang="ts">
import { computed, onMounted, ref } from 'vue';
import { call } from '../bridge';
import type { PickedPath } from '../types';
import { ensureStorage, errText, store } from '../store';
import OutList from './OutList.vue';

interface MalodyEntry {
  index: number;
  file: string;
  title: string;
  version: string;
  mode: number;
  modeName: string;
  column: number;
  notes: number;
  duration: number;
  bpm: number;
}

const lineY = ref('0.12');
const gap = ref('0.18');
const speed = ref('2.7');
const width = ref('1');

const inputPath = ref('');
const inputName = ref('');
const charts = ref<MalodyEntry[]>([]);
const selected = ref(0);
const message = ref('');
const busy = ref(false);
const picking = ref(false);
const outRef = ref<InstanceType<typeof OutList> | null>(null);

const target = computed(() => charts.value[selected.value] ?? null);
const supported = computed(() => !!target.value && (target.value.mode === 0 || target.value.mode === 7));

async function pickFile() {
  if (picking.value || busy.value) return;
  picking.value = true;
  try {
    const res = await call<PickedPath | null>('pick.malody');
    if (res) await open(res.path, res.name);
  } catch (e) {
    message.value = errText(e);
  } finally {
    picking.value = false;
  }
}

onMounted(() => {
  const path = store.malodyIncoming;
  if (path) {
    store.malodyIncoming = '';
    void open(path, path.split('/').pop() ?? 'malody');
  }
});

async function open(path: string, name: string) {
  inputPath.value = path;
  inputName.value = name;
  charts.value = [];
  selected.value = 0;
  message.value = '';
  busy.value = true;
  try {
    const o = await call<Record<string, any>>('tools.malody.probe', { path });
    if (o.error) {
      message.value = String(o.error).slice(0, 160);
      return;
    }
    const arr = Array.isArray(o.charts) ? o.charts : [];
    charts.value = arr.map((e: any, i: number) => ({
      index: Number(e.index ?? i),
      file: String(e.file ?? ''),
      title: String(e.title || e.file || ''),
      version: String(e.version ?? ''),
      mode: Number(e.mode ?? 0),
      modeName: String(e.mode_name ?? e.modeName ?? ''),
      column: Number(e.column ?? 0),
      notes: Number(e.notes ?? 0),
      duration: Number(e.duration ?? 0),
      bpm: Number(e.bpm ?? 0),
    }));
    if (!charts.value.length) message.value = '这个文件里没有可转换的谱面';
  } catch (e) {
    message.value = `读不出这份 Malody 谱面：${errText(e)}`;
  } finally {
    busy.value = false;
  }
}

async function convert() {
  if (!inputPath.value || !target.value || busy.value) return;
  if (!supported.value) {
    message.value = '这张谱面的模式暂不支持（仅支持 Key 模式与 Ring 模式）';
    return;
  }
  if (!(await ensureStorage())) {
    message.value = '需要授予「所有文件访问权限」才能写入 .pez（可到设置页授权）';
    return;
  }
  busy.value = true;
  message.value = '';
  try {
    const res = await call<{ result: Record<string, any>; outDir: string }>('tools.malody.convert', {
      path: inputPath.value,
      chart: target.value.index,
      lineY: Number(lineY.value) || 0.12,
      gap: Number(gap.value) || 0.18,
      speed: Number(speed.value) || 2.7,
      width: Number(width.value) || 1,
    });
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
      <div class="m-topbar__title">Malody 导入</div>
      <div class="m-topbar__spacer" />
      <v-btn size="small" variant="tonal" color="primary" :loading="picking || busy" @click="pickFile">选择 .mc / .mcz</v-btn>
    </div>

    <div class="m-scroll">
      <div class="m-hint">把 Malody 谱面（.mc / .mcz）转成 Phira 谱面（.pez），产物统一落到 {{ (store.chartOutDir || store.outDir) }}。</div>

      <div v-if="inputName" class="m-muted mb-2">{{ inputName }}</div>

      <template v-if="charts.length">
        <div class="m-section">
          <div class="m-section__head"><div class="m-section__title">谱面（{{ charts.length }} 张）</div></div>
          <div class="m-section__body">
            <div
              v-for="(entry, i) in charts"
              :key="i"
              class="m-list-row"
              :class="{ 'm-list-row--active': i === selected }"
              style="cursor: pointer"
              @click="selected = i"
            >
              <div style="flex: 1; min-width: 0">
                <div class="text-body-2">{{ entry.title }} [{{ entry.version }}]</div>
                <div class="m-muted">
                  {{ entry.modeName }}<template v-if="entry.column > 0"> {{ entry.column }}K</template>
                  · {{ entry.notes }} 键 · {{ entry.duration.toFixed(0) }}s · BPM {{ entry.bpm.toFixed(0) }}
                </div>
              </div>
              <span v-if="entry.mode !== 0 && entry.mode !== 7" class="text-error text-caption">不支持</span>
            </div>
          </div>
        </div>

        <div class="m-section">
          <div class="m-section__head"><div class="m-section__title">排版参数</div></div>
          <div class="m-section__body m-grid">
            <div class="m-field">
              <div class="m-field__label">判定线高度</div>
              <div class="m-field__control"><v-text-field v-model="lineY" density="compact" variant="outlined" hide-details inputmode="decimal" /></div>
            </div>
            <div class="m-field">
              <div class="m-field__label">轨道间距</div>
              <div class="m-field__control"><v-text-field v-model="gap" density="compact" variant="outlined" hide-details inputmode="decimal" /></div>
            </div>
            <div class="m-field">
              <div class="m-field__label">按键流速</div>
              <div class="m-field__control"><v-text-field v-model="speed" density="compact" variant="outlined" hide-details inputmode="decimal" /></div>
            </div>
            <div class="m-field">
              <div class="m-field__label">按键宽度</div>
              <div class="m-field__control"><v-text-field v-model="width" density="compact" variant="outlined" hide-details inputmode="decimal" /></div>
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
      <v-btn size="small" variant="flat" color="primary" :disabled="!target || !supported || busy" :loading="busy" @click="convert">
        转换并生成 .pez
      </v-btn>
    </div>
  </div>
</template>
