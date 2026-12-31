<script setup lang="ts">
import { computed, reactive, ref } from 'vue';
import { call } from '../bridge';
import type { ChartEntry, ConfigState, FieldDef, SectionDef } from '../types';
import {
  applyChartToConfig,
  errText,
  navigate,
  setClipboard,
  store,
  toast,
} from '../store';
import { fieldEnabled, fieldVisible } from '../configUtil';
import ChartHero from '../components/ChartHero.vue';
import ConfigField from '../components/ConfigField.vue';
import ExportSpecDialog from '../components/ExportSpecDialog.vue';

const collapsed = reactive<Record<string, boolean>>({});
const heroOpen = ref(true);
const presetName = ref('默认');
const showSavePreset = ref(false);
const presetInput = ref('');
const showImportPreset = ref(false);
const importText = ref('');
const showExportDialog = ref(false);
const picking = ref(false);

const meta = computed(() => store.configMeta);
const state = computed(() => store.configState);
const values = computed<Record<string, unknown>>(() => state.value?.values ?? {});
const settings = computed(() => store.settings);

const renderSections = computed<SectionDef[]>(() => {
  const all = meta.value?.renderSections ?? [];
  const player = all.find((s) => s.id === 'sec-player');
  const list = all.filter((s) => ['sec-preset', 'sec-respack', 'sec-params', 'sec-audio'].includes(s.id));
  return list;
});

const chartSections = computed<SectionDef[]>(() => {
  const all = meta.value?.renderSections ?? [];
  const byId = new Map((meta.value?.chartSections ?? []).map((s) => [s.id, s]));
  const out: SectionDef[] = [];
  const push = (id: string) => {
    const s = byId.get(id);
    if (s) out.push(s);
  };
  push('sec-render-item');
  push('sec-chart-bg');
  const player = all.find((s) => s.id === 'sec-player');
  if (player) out.push(player);
  push('sec-chart-key');
  push('sec-chart-line');
  push('sec-block-area');
  push('sec-chart-mod');
  push('sec-more-chart');
  return out;
});

const chart = computed(() => store.renderChart);

function visibleFields(section: SectionDef): FieldDef[] {
  return section.fields.filter((f) => fieldVisible(f.key, state.value));
}

async function setValue(key: string, value: unknown) {
  try {
    store.configState = await call<ConfigState>('config.set', { key, value });
  } catch (e) {
    toast(errText(e), 'error');
  }
}

async function pickChart(): Promise<ChartEntry | null> {
  if (picking.value) return null;
  picking.value = true;
  try {
    const picked = await call<ChartEntry | null>('pick.chart');
    if (!picked) return null;
    store.renderChart = picked;
    await applyChartToConfig(picked);
    toast(`已载入谱面：${picked.name}`, 'success');
    return picked;
  } catch (e) {
    toast(errText(e), 'error');
    return null;
  } finally {
    picking.value = false;
  }
}

async function startPlay() {
  const c = store.renderChart ?? (await pickChart());
  if (!c) return;
  try {
    await call('play.start', { chart: c, preview: false });
  } catch (e) {
    toast(errText(e), 'error');
  }
}

async function startPreview() {
  const c = store.renderChart ?? (await pickChart());
  if (!c) return;
  try {
    await call('play.start', { chart: c, preview: true });
  } catch (e) {
    toast(errText(e), 'error');
  }
}

async function confirmRender(format: { width: number; height: number; fps: number }) {
  const c = store.renderChart ?? (await pickChart());
  if (!c) return;
  try {
    store.configState = await call<ConfigState>('config.setExportFormat', format);
    const res = await call<{ pendingCount: number; state: typeof store.tasks }>('export.enqueue', {
      chart: c,
      width: format.width,
      height: format.height,
      fps: format.fps,
    });
    store.tasks = res.state;
    toast(`已加入渲染队列（${res.pendingCount} 份待渲染）`, 'success');
  } catch (e) {
    toast(errText(e), 'error');
  }
}

async function applyPreset(name: string) {
  try {
    store.configState = await call<ConfigState>('config.applyPreset', { name });
    presetName.value = name;
    toast(`已应用预设：${name}`, 'success');
  } catch (e) {
    toast(errText(e), 'error');
  }
}

async function savePreset() {
  const name = presetInput.value.trim();
  try {
    const res = await call<{ ok: boolean; state: ConfigState }>('config.savePreset', { name });
    store.configState = res.state;
    if (res.ok) {
      presetName.value = name;
      showSavePreset.value = false;
      toast(`已保存预设：${name}`, 'success');
    } else {
      toast('名字不能为空，也不能叫「默认」', 'warning');
    }
  } catch (e) {
    toast(errText(e), 'error');
  }
}

async function deletePreset() {
  if (presetName.value === '默认') return;
  try {
    const res = await call<{ ok: boolean; state: ConfigState }>('config.deletePreset', { name: presetName.value });
    store.configState = res.state;
    if (res.ok) {
      presetName.value = '默认';
      store.configState = await call<ConfigState>('config.applyPreset', { name: '默认' });
      toast('已删除预设', 'success');
    }
  } catch (e) {
    toast(errText(e), 'error');
  }
}

async function exportPresets() {
  try {
    const res = await call<{ json: string }>('config.exportPresets');
    await setClipboard(res.json);
    toast('已复制预设到剪贴板', 'success');
  } catch (e) {
    toast(errText(e), 'error');
  }
}

async function importPresets() {
  try {
    const res = await call<{ count: number; state: ConfigState }>('config.importPresets', { text: importText.value });
    store.configState = res.state;
    if (res.count > 0) {
      showImportPreset.value = false;
      importText.value = '';
      toast(`已导入 ${res.count} 个预设`, 'success');
    } else {
      toast('没有可导入的预设', 'warning');
    }
  } catch (e) {
    toast(errText(e), 'error');
  }
}

async function readClipboardForImport() {
  try {
    const res = await call<{ text: string }>('clipboard.get');
    importText.value = res.text ?? '';
  } catch (e) {
    toast(`读取剪贴板失败：${errText(e)}`, 'warning');
  }
}
</script>

<template>
  <div class="m-page">
    <div class="m-topbar">
      <div class="m-topbar__title">渲染</div>
      <div class="m-topbar__spacer" />
      <v-btn size="small" variant="tonal" :loading="picking" @click="pickChart">选择谱面</v-btn>
    </div>

    <div class="m-scroll">
      <ChartHero :chart="chart" @pick="pickChart" />

      <div v-if="chart" class="m-card mb-3">
        <div class="m-row mb-1" style="cursor: pointer" @click="heroOpen = !heroOpen">
          <b class="text-body-2">谱面信息</b>
          <v-spacer />
          <v-icon size="18">{{ heroOpen ? 'mdi-chevron-up' : 'mdi-chevron-down' }}</v-icon>
        </div>
        <div v-if="heroOpen" class="m-grid">
          <ConfigField
            v-for="f in meta?.chartInfoFields ?? []"
            :key="f.key"
            :field="f"
            :model-value="values[f.key] ?? f.default"
            :values="values"
            @update:model-value="(v) => setValue(f.key, v)"
          />
        </div>
        <div v-if="chart.warnings?.length" class="m-hint" style="color: #f59e0b">
          ⚠ {{ chart.warnings.join('；') }}
        </div>
      </div>

      <template v-for="group in [
        { title: '渲染', sections: renderSections },
        { title: '谱面', sections: chartSections },
      ]" :key="group.title">
        <div class="m-row my-2">
          <div style="width: 3px; height: 16px; background: #8b5cf6" />
          <b class="text-body-2">{{ group.title }}</b>
        </div>
        <div v-for="sec in group.sections" :key="sec.id" class="m-section">
          <div class="m-section__head" @click="collapsed[sec.id] = !collapsed[sec.id]">
            <div class="m-section__title">{{ sec.title }}</div>
            <v-icon size="16" color="grey">{{ collapsed[sec.id] ? 'mdi-chevron-down' : 'mdi-chevron-up' }}</v-icon>
          </div>

          <div v-if="!collapsed[sec.id]" class="m-section__body">
            <template v-if="sec.id === 'sec-preset'">
              <div class="m-row m-row--wrap">
                <v-select
                  :model-value="presetName"
                  :items="state?.presets ?? ['默认']"
                  density="compact"
                  variant="outlined"
                  hide-details
                  style="max-width: 220px"
                  @update:model-value="applyPreset(String($event))"
                />
                <v-btn size="small" variant="tonal" color="primary" @click="presetInput = presetName === '默认' ? '' : presetName; showSavePreset = true">保存</v-btn>
                <v-btn size="small" variant="text" :disabled="presetName === '默认'" @click="deletePreset">删除</v-btn>
                <v-btn size="small" variant="text" @click="exportPresets">导出到剪贴板</v-btn>
                <v-btn size="small" variant="text" @click="importText = ''; showImportPreset = true">从剪贴板导入</v-btn>
              </div>
            </template>

            <div class="m-grid">
              <ConfigField
                v-for="f in visibleFields(sec)"
                :key="f.key + ':' + (state?.revision ?? 0)"
                :field="f"
                :model-value="values[f.key] ?? f.default"
                :values="values"
                :skins="state?.skins ?? []"
                :disabled="!fieldEnabled(f.key, values)"
                @update:model-value="(v) => setValue(f.key, v)"
                @update-child="(k, v) => setValue(k, v)"
              />
            </div>
          </div>
        </div>
      </template>

      <div class="m-hint">
        导出分辨率 / 帧率在点「渲染」时单独选择；画面上所有开关都会实时保存到本机配置。
      </div>
    </div>

    <div class="m-bottom">
      <v-btn size="small" variant="text" @click="navigate('settings')">调整延时</v-btn>
      <v-spacer />
      <template v-if="settings?.enablePlayButton !== false">
        <v-btn size="small" variant="tonal" @click="startPlay">游玩</v-btn>
      </template>
      <v-btn size="small" variant="tonal" @click="startPreview">预览</v-btn>
      <v-btn size="small" variant="flat" color="primary" @click="showExportDialog = true">渲染</v-btn>
    </div>

    <ExportSpecDialog
      v-model="showExportDialog"
      :initial="state?.exportFormat ?? { width: 1920, height: 1080, fps: 60 }"
      @confirm="confirmRender"
    />

    <v-dialog v-model="showSavePreset" max-width="420">
      <v-card class="m-dialog-card">
        <v-card-title class="text-body-1 py-2 px-3">保存预设</v-card-title>
        <v-card-text class="pa-3">
          <div class="m-hint mb-2">把当前渲染参数存为一个命名预设。</div>
          <v-text-field v-model="presetInput" density="compact" variant="outlined" hide-details autofocus />
        </v-card-text>
        <v-card-actions class="px-3 pb-3">
          <v-spacer />
          <v-btn variant="text" @click="showSavePreset = false">取消</v-btn>
          <v-btn variant="flat" color="primary" @click="savePreset">保存</v-btn>
        </v-card-actions>
      </v-card>
    </v-dialog>

    <v-dialog v-model="showImportPreset" max-width="520">
      <v-card class="m-dialog-card">
        <v-card-title class="text-body-1 py-2 px-3">从剪贴板导入预设</v-card-title>
        <v-card-text class="pa-3">
          <div class="m-hint mb-2">粘贴桌面端「导出到剪贴板」得到的预设 JSON。</div>
          <v-textarea v-model="importText" rows="5" density="compact" variant="outlined" hide-details />
        </v-card-text>
        <v-card-actions class="px-3 pb-3">
          <v-btn variant="text" @click="readClipboardForImport">读取剪贴板</v-btn>
          <v-spacer />
          <v-btn variant="text" @click="showImportPreset = false">取消</v-btn>
          <v-btn variant="flat" color="primary" @click="importPresets">导入</v-btn>
        </v-card-actions>
      </v-card>
    </v-dialog>
  </div>
</template>
