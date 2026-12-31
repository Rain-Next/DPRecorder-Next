<script setup lang="ts">
import { computed, reactive, ref } from 'vue';
import { call } from '../bridge';
import type { ChartEntry } from '../types';
import { ensureStorage, errText, store, toast } from '../store';
import OutList from './OutList.vue';
import NumField from '../components/NumField.vue';

interface ParamSpec {
  key: string;
  label: string;
  default: unknown;
  options?: string[];
  isBool?: boolean;
}

interface ModSpec {
  key: string;
  label: string;
  flag: string;
  params: ParamSpec[];
}

const noteTypes = ['tap', 'drag', 'hold', 'flick'];

const MOD_SPECS: ModSpec[] = [
  {
    key: 'replace',
    label: '按键替换',
    flag: 'chartModReplace',
    params: [
      { key: 'chartModReplaceTap', label: 'TAP →', default: 'tap', options: noteTypes },
      { key: 'chartModReplaceDrag', label: 'DRAG →', default: 'drag', options: noteTypes },
      { key: 'chartModReplaceHold', label: 'HOLD →', default: 'hold', options: noteTypes },
      { key: 'chartModReplaceFlick', label: 'FLICK →', default: 'flick', options: noteTypes },
    ],
  },
  { key: 'random', label: '随机按键', flag: 'chartModRandom', params: [] },
  {
    key: 'random_speed',
    label: '随机流速',
    flag: 'chartModRandomSpeed',
    params: [
      { key: 'chartModRandomSpeedMin', label: '最小倍率', default: 0.8 },
      { key: 'chartModRandomSpeedMax', label: '最大倍率', default: 1.2 },
    ],
  },
  {
    key: 'random_pos',
    label: '随机位置',
    flag: 'chartModRandomPos',
    params: [{ key: 'chartModRandomPosRange', label: '位置范围', default: 0.5 }],
  },
  {
    key: 'spread',
    label: '长条填充',
    flag: 'chartModSpreadHold',
    params: [
      { key: 'chartModSpreadHoldNoteType', label: '填充键型', default: 'tap', options: noteTypes },
      { key: 'chartModSpreadHoldInterval', label: '间隔（拍）', default: 0.25 },
    ],
  },
  {
    key: 'extend',
    label: '长条延长',
    flag: 'chartModExtendHold',
    params: [{ key: 'chartModExtendHoldBlank', label: '尾部留白（秒）', default: 0.5 }],
  },
  {
    key: 'copy',
    label: '复制音符',
    flag: 'chartModCopy',
    params: [
      { key: 'chartModCopyTimes', label: '复制次数', default: 2 },
      { key: 'chartModCopyOffset', label: '间隔（秒）', default: 0.5 },
    ],
  },
];

const PURE_PARAMS: ParamSpec[] = [
  { key: 'pureConfigChartLineY', label: '判定线高度', default: 0.1 },
  { key: 'pureConfigChartSpeed', label: '按键流速', default: 3.0 },
  { key: 'pureConfigChartSideLines', label: '竖判定线', default: false, isBool: true },
  { key: 'pureConfigChartSideX', label: '竖线 X', default: 0.4 },
  { key: 'pureConfigChartAngle', label: '竖线角度', default: 60.0 },
  { key: 'pureConfigChartNoise', label: '按键噪域', default: false, isBool: true },
  { key: 'pureConfigChartNoiseHeight', label: '噪域高度', default: 0.2 },
  { key: 'pureConfigChartNoiseWidth', label: '噪域宽度', default: 1.9 },
  { key: 'pureConfigChartNoiseTime', label: '时间窗', default: 3.0 },
  { key: 'pureConfigChartNoiseDelay', label: '延后视窗', default: 0.3 },
];
const PURE_NOISE = new Set([
  'pureConfigChartNoiseHeight',
  'pureConfigChartNoiseWidth',
  'pureConfigChartNoiseTime',
  'pureConfigChartNoiseDelay',
]);

const ROTARY_PARAMS: ParamSpec[] = [
  { key: 'rotaryChartSpeed', label: '角速度', default: 150.0 },
  { key: 'rotaryChartRadius', label: '圆半径', default: 0.35 },
  { key: 'rotaryChartOverlap', label: '重叠按键', default: true, isBool: true },
  { key: 'rotaryChartOffset', label: '多押偏移', default: 0.06 },
  { key: 'rotaryChartArc', label: '弧线长条', default: true, isBool: true },
];

const SWEEP_PARAMS: ParamSpec[] = [
  { key: 'sweepChartSpeed', label: '扫动速度', default: 0.55 },
  { key: 'sweepChartSafe', label: '安全区', default: 0.28 },
  { key: 'sweepChartWindow', label: '浮现结束', default: 0.4 },
  { key: 'sweepChartFade', label: '浮现开始', default: 0.5 },
  { key: 'sweepChartEarlyAlpha', label: '未轮到透明度', default: 1.0 },
  { key: 'sweepChartHintDirection', label: '双押提示方向', default: true, isBool: true },
];

const ARRANGE_PARAMS: ParamSpec[] = [
  { key: 'chartModArrangeGap', label: '间距', default: 0.1 },
  { key: 'chartModArrangeLineY', label: '基准线', default: 0.1 },
  { key: 'chartModArrangeSpeed', label: '流速', default: 3.0 },
];

const charts = ref<ChartEntry[]>([]);
const selected = ref<Set<string>>(new Set());
const listOpen = ref(true);
const picking = ref(false);
const generating = ref(false);
const info = ref('');
const outRef = ref<InstanceType<typeof OutList> | null>(null);

const pureConfig = ref(false);
const hide = ref(false);
const rotary = ref(false);
const sweep = ref(false);
const arrange = ref(false);
const merge = ref(false);
const modOn = reactive<Record<string, boolean>>({});
const order = ref<string[]>([]);
const expanded = reactive<Record<string, boolean>>({});

const params = reactive<Record<string, any>>({});
[...MOD_SPECS.flatMap((s) => s.params), ...PURE_PARAMS, ...ROTARY_PARAMS, ...SWEEP_PARAMS, ...ARRANGE_PARAMS].forEach(
  (p) => { params[p.key] = p.default; },
);

const activeKeys = computed(() => {
  const enabled = MOD_SPECS.filter((s) => modOn[s.key] === true).map((s) => s.key);
  return [...order.value.filter((k) => enabled.includes(k)), ...enabled.filter((k) => !order.value.includes(k))];
});

const canGenerate = computed(
  () =>
    selected.value.size > 0 &&
    (pureConfig.value || hide.value || rotary.value || sweep.value || arrange.value || merge.value || activeKeys.value.length > 0),
);

function exclusive(which: string) {
  if (which === 'pure') { hide.value = false; rotary.value = false; sweep.value = false; arrange.value = false; merge.value = false; modOnClear(); }
  else if (which === 'hide') { pureConfig.value = false; rotary.value = false; sweep.value = false; arrange.value = false; merge.value = false; modOnClear(); }
  else if (which === 'rotary') { pureConfig.value = false; hide.value = false; sweep.value = false; arrange.value = false; merge.value = false; modOnClear(); }
  else if (which === 'sweep') { pureConfig.value = false; hide.value = false; rotary.value = false; arrange.value = false; merge.value = false; modOnClear(); }
  else if (which === 'arrange') { pureConfig.value = false; hide.value = false; rotary.value = false; sweep.value = false; merge.value = false; modOnClear(); }
  else if (which === 'merge') { pureConfig.value = false; hide.value = false; rotary.value = false; sweep.value = false; arrange.value = false; modOnClear(); }
  else {
    pureConfig.value = false; hide.value = false; rotary.value = false; sweep.value = false; arrange.value = false; merge.value = false;
  }
}

function modOnClear() {
  Object.keys(modOn).forEach((k) => { modOn[k] = false; });
  order.value = [];
}

function toggleMod(spec: ModSpec, on: boolean) {
  if (on) {
    exclusive('mod');
    modOn[spec.key] = true;
    if (!order.value.includes(spec.key)) order.value = [...order.value, spec.key];
  } else {
    modOn[spec.key] = false;
    order.value = order.value.filter((k) => k !== spec.key);
  }
}

function toggleSimple(which: string, next: boolean) {
  const refs: Record<string, { value: boolean }> = { pure: pureConfig, hide, rotary, sweep, arrange, merge };
  if (!refs[which]) return;
  if (next) exclusive(which);
  refs[which].value = next;
}

function pureDisabled(key: string): boolean {
  if (key === 'pureConfigChartSideX' || key === 'pureConfigChartAngle') return params.pureConfigChartSideLines !== true;
  if (PURE_NOISE.has(key)) return params.pureConfigChartNoise !== true;
  return false;
}

async function pickCharts() {
  if (picking.value) return;
  picking.value = true;
  try {
    const res = await call<{ entries: ChartEntry[]; rejected: { name: string; error: string }[] }>('pick.charts');
    if (res.entries.length) {
      const known = new Set(charts.value.map((c) => c.path));
      const added = res.entries.filter((c) => !known.has(c.path));
      charts.value = [...charts.value, ...added];
      const next = new Set(selected.value);
      added.forEach((c) => next.add(c.path));
      selected.value = next;
      const first = res.rejected[0];
      info.value = res.rejected.length
        ? `已加入 ${res.entries.length} 张，拒绝 ${res.rejected.length} 张：${first?.name ?? ''}：${first?.error ?? ''}`
        : `已加入 ${res.entries.length} 张`;
    } else if (res.rejected.length) {
      const first = res.rejected[0];
      info.value = (first?.name ?? '') + '：' + (first?.error ?? '');
    }
  } catch (e) {
    info.value = errText(e);
  } finally {
    picking.value = false;
  }
}

function toggleChart(path: string) {
  const next = new Set(selected.value);
  if (next.has(path)) next.delete(path);
  else next.add(path);
  selected.value = next;
}

function toggleAll() {
  if (selected.value.size === charts.value.length) selected.value = new Set();
  else selected.value = new Set(charts.value.map((c) => c.path));
}

function buildLabels(): string[] {
  if (pureConfig.value) return ['纯配置谱面'];
  if (merge.value) return ['谱面融合'];
  if (hide.value) return ['隐藏按键'];
  if (rotary.value) return ['旋转式谱面'];
  if (sweep.value) return ['扫线式谱面'];
  if (arrange.value) return ['陈列按键'];
  return activeKeys.value.map((key) => MOD_SPECS.find((s) => s.key === key)?.label ?? key);
}

function buildEntries(): Record<string, unknown> {
  const o: Record<string, unknown> = {};
  if (pureConfig.value) {
    o.pureConfigChart = true;
    PURE_PARAMS.forEach((p) => { o[p.key] = params[p.key]; });
    return o;
  }
  if (hide.value) { o.chartModHide = true; return o; }
  if (rotary.value) {
    o.rotaryChart = true;
    ROTARY_PARAMS.forEach((p) => { o[p.key] = params[p.key]; });
    return o;
  }
  if (sweep.value) {
    o.sweepChart = true;
    SWEEP_PARAMS.forEach((p) => { o[p.key] = params[p.key]; });
    return o;
  }
  if (arrange.value) {
    o.chartModArrange = true;
    ARRANGE_PARAMS.forEach((p) => { o[p.key] = params[p.key]; });
    return o;
  }
  activeKeys.value.forEach((key) => {
    const spec = MOD_SPECS.find((s) => s.key === key);
    if (!spec) return;
    o[spec.flag] = true;
    spec.params.forEach((p) => { o[p.key] = params[p.key]; });
  });
  o.chartModOrder = activeKeys.value;
  return o;
}

async function generate() {
  if (!canGenerate.value || generating.value) {
    info.value = '先勾谱面，再选至少一类修改';
    return;
  }
  if (!(await ensureStorage())) {
    info.value = '需要授予「所有文件访问权限」才能生成谱面（可到设置页授权）';
    return;
  }
  generating.value = true;
  info.value = '';
  try {
    const res = await call<{ made: string[]; firstError: string | null; outDir: string }>('chartmod.generate', {
      charts: [...selected.value].map((path) => ({ path })),
      labels: buildLabels(),
      entries: buildEntries(),
    });
    const made = res.made ?? [];
    if (made.length) info.value = `已生成 ${made.length} 份到 ${res.outDir}：${made.join('、')}`;
    else if (res.firstError) info.value = `生成失败：${res.firstError}`;
    else info.value = '没有生成任何文件';
    await outRef.value?.refresh();
  } catch (e) {
    info.value = `生成失败：${errText(e)}`;
  } finally {
    generating.value = false;
  }
}

function resetParams() {
  [...MOD_SPECS.flatMap((s) => s.params), ...PURE_PARAMS, ...ROTARY_PARAMS, ...SWEEP_PARAMS, ...ARRANGE_PARAMS].forEach(
    (p) => { params[p.key] = p.default; },
  );
  toast('已恢复参数默认值', 'info');
}
</script>

<template>
  <div class="m-page">
    <div class="m-topbar">
      <div class="m-topbar__title">谱面修改</div>
      <div class="m-topbar__spacer" />
      <v-btn size="small" variant="text" @click="resetParams">参数默认</v-btn>
      <v-btn size="small" variant="tonal" color="primary" :loading="picking" @click="pickCharts">选择谱面</v-btn>
    </div>

    <div class="m-scroll">
      <div class="m-hint">
        不改原谱面文件，而是生成一份新谱面包并在其 config.toml 里写入修改开关。多类整谱重排互斥；按键类六项可以同时开，按勾选先后依次生效。
      </div>

      <!-- 谱面 -->
      <div class="m-section">
        <div class="m-section__head" style="cursor: pointer" @click="listOpen = !listOpen">
          <div class="m-section__title">谱面{{ charts.length ? `（${charts.length}）` : '' }}</div>
          <v-icon size="16" color="grey">{{ listOpen ? 'mdi-chevron-up' : 'mdi-chevron-down' }}</v-icon>
        </div>
        <div v-if="listOpen" class="m-section__body">
          <div class="m-btn-row">
            <v-btn size="small" variant="tonal" :color="charts.length ? undefined : 'primary'" :loading="picking" @click="pickCharts">
              选择谱面
            </v-btn>
            <span class="m-muted">{{ charts.length ? `已勾 ${selected.size} / ${charts.length}` : '选 .pez / .zip，可多选' }}</span>
            <v-btn v-if="charts.length" size="x-small" variant="text" @click="toggleAll">
              {{ selected.size === charts.length ? '全不选' : '全选' }}
            </v-btn>
          </div>
          <div v-if="charts.length" class="mt-2">
            <div v-for="c in charts" :key="c.path" class="m-list-row" style="cursor: pointer" @click="toggleChart(c.path)">
              <input type="checkbox" :checked="selected.has(c.path)" style="width: 16px; height: 16px" @click.stop="toggleChart(c.path)" />
              <div style="flex: 1; min-width: 0; margin-left: 6px">
                <div class="text-body-2">{{ c.name }}</div>
                <div class="m-muted">{{ c.diff || c.difficulty }} · Lv.{{ c.lvl }} · {{ c.notes }} 键</div>
              </div>
            </div>
          </div>
        </div>
      </div>

      <!-- 互斥整谱类 -->
      <div class="m-section">
        <div class="m-section__head" style="cursor: default"><div class="m-section__title">谱面修改</div></div>
        <div class="m-section__body">
          <template v-for="item in [
            { key: 'pure', label: '纯配置谱面', params: PURE_PARAMS, on: pureConfig },
            { key: 'hide', label: '隐藏按键', params: [], on: hide },
            { key: 'rotary', label: '旋转式谱面', params: ROTARY_PARAMS, on: rotary },
            { key: 'sweep', label: '扫线式谱面', params: SWEEP_PARAMS, on: sweep },
            { key: 'arrange', label: '陈列按键', params: ARRANGE_PARAMS, on: arrange },
            { key: 'merge', label: '谱面融合', params: [], on: merge },
          ]" :key="item.key">
            <div class="m-row" style="padding: 6px 0">
              <button
                type="button"
                class="m-toggle"
                :class="{ 'm-toggle--on': item.on }"
                @click="toggleSimple(item.key, !item.on)"
              >
                {{ item.on ? '✓' : '×' }}
              </button>
              <span class="text-body-2" style="flex: 1">{{ item.label }}</span>
              <v-btn
                v-if="item.params.length"
                size="x-small"
                variant="text"
                :disabled="!item.on"
                @click="expanded[item.key] = !expanded[item.key]"
              >
                {{ expanded[item.key] ? '收起参数' : '展开参数' }}
              </v-btn>
            </div>
            <div v-if="item.on && item.params.length && expanded[item.key]" class="m-grid" style="padding: 4px 0 10px">
              <div v-for="p in item.params" :key="p.key" class="m-field" :class="{ 'm-field--wide': p.isBool }">
                <div class="m-field__label">{{ p.label }}</div>
                <div class="m-field__control" :class="{ 'm-field__control--grow': p.isBool }">
                  <button
                    v-if="p.isBool"
                    type="button"
                    class="m-toggle"
                    :class="{ 'm-toggle--on': params[p.key] === true }"
                    :disabled="item.key === 'pure' && pureDisabled(p.key)"
                    @click="params[p.key] = !(params[p.key] === true)"
                  >
                    {{ params[p.key] === true ? '✓' : '×' }}
                  </button>
                  <v-select
                    v-else-if="p.options"
                    :model-value="params[p.key]"
                    :items="p.options"
                    density="compact"
                    variant="outlined"
                    hide-details
                    @update:model-value="(v) => params[p.key] = v"
                  />
                  <NumField
                    v-else
                    :model-value="params[p.key] ?? 0"
                    :disabled="item.key === 'pure' && pureDisabled(p.key)"
                    @update:model-value="(v) => params[p.key] = v"
                  />
                </div>
              </div>
            </div>
          </template>
        </div>
      </div>

      <!-- 按键类 -->
      <div class="m-section">
        <div class="m-section__head" style="cursor: default"><div class="m-section__title">按键修改（可叠加，按勾选顺序生效）</div></div>
        <div class="m-section__body">
          <template v-for="spec in MOD_SPECS" :key="spec.key">
            <div class="m-row" style="padding: 6px 0">
              <button
                type="button"
                class="m-toggle"
                :class="{ 'm-toggle--on': modOn[spec.key] === true }"
                @click="toggleMod(spec, !(modOn[spec.key] === true))"
              >
                {{ modOn[spec.key] === true ? '✓' : '×' }}
              </button>
              <span class="text-body-2" style="flex: 1">
                {{ spec.label }}
                <template v-if="activeKeys.indexOf(spec.key) >= 0">
                  <v-chip size="x-small" color="primary" variant="flat" class="ml-1">#{{ activeKeys.indexOf(spec.key) + 1 }}</v-chip>
                </template>
              </span>
              <v-btn
                v-if="spec.params.length"
                size="x-small"
                variant="text"
                :disabled="modOn[spec.key] !== true"
                @click="expanded[spec.key] = !expanded[spec.key]"
              >
                {{ expanded[spec.key] ? '收起参数' : '展开参数' }}
              </v-btn>
            </div>
            <div v-if="modOn[spec.key] === true && spec.params.length && expanded[spec.key]" class="m-grid" style="padding: 4px 0 10px">
              <div v-for="p in spec.params" :key="p.key" class="m-field">
                <div class="m-field__label">{{ p.label }}</div>
                <div class="m-field__control">
                  <v-select
                    v-if="p.options"
                    :model-value="params[p.key]"
                    :items="p.options"
                    density="compact"
                    variant="outlined"
                    hide-details
                    @update:model-value="(v) => params[p.key] = v"
                  />
                  <NumField
                    v-else
                    :model-value="params[p.key] ?? 0"
                    @update:model-value="(v) => params[p.key] = v"
                  />
                </div>
              </div>
            </div>
          </template>
          <div class="m-hint">按键替换 / 长条填充里的类型下拉可选 tap、drag、hold、flick；随机位置范围按屏宽比例，0.5 表示左右各 ±50%。</div>
        </div>
      </div>

      <div v-if="info" class="m-hint" style="color: #a78bfa">{{ info }}</div>

      <OutList ref="outRef" kind="dirs" hint="生成过的谱面会出现在这里" />
    </div>

    <div class="m-bottom">
      <span class="m-muted">已选 {{ selected.size }} 张</span>
      <v-spacer />
      <v-btn size="small" variant="flat" color="primary" :disabled="!canGenerate || generating" :loading="generating" @click="generate">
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
  flex: none;
}
.m-toggle--on {
  background: #6d28d9;
  border-color: #a78bfa;
  color: #fff;
}
.m-toggle:disabled {
  opacity: 0.4;
  cursor: not-allowed;
}
</style>
