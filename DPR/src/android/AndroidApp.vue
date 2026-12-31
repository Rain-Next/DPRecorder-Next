<script setup lang="ts">
import './android.css';
import { computed, onMounted, onUnmounted, ref } from 'vue';
import { bootstrapStore, navigate, store, type RouteName } from './store';
import RenderPage from './pages/RenderPage.vue';
import BatchPage from './pages/BatchPage.vue';
import TasksPage from './pages/TasksPage.vue';
import SettingsPage from './pages/SettingsPage.vue';
import NetRenderPage from './pages/NetRenderPage.vue';
import ChartEditPage from './pages/ChartEditPage.vue';
import EditorPage from './pages/EditorPage.vue';
import ChartModPage from './pages/ChartModPage.vue';
import ScoreCalcPage from './pages/ScoreCalcPage.vue';
import NoisePlayerPage from './pages/NoisePlayerPage.vue';
import MalodyPage from './pages/MalodyPage.vue';
import PackagePage from './pages/PackagePage.vue';
import RiztimePage from './pages/RiztimePage.vue';
import ExtendPage from './pages/ExtendPage.vue';

const toolsOpen = ref(false);

const allTools = [
  { name: 'net', label: '网上渲染', icon: 'mdi-lan-connect', group: '渲染' },
  { name: 'chart-edit', label: '编辑窗口', icon: 'mdi-file-edit-outline', group: '编辑' },
  { name: 'chart-mod', label: '谱面修改', icon: 'mdi-wrench-outline', group: '编辑' },
  { name: 'score', label: '分数计算', icon: 'mdi-calculator-variant-outline', group: '工具' },
  { name: 'noise', label: '噪域播放器', icon: 'mdi-movie-open-star-outline', group: '工具' },
  { name: 'malody', label: 'Malody 导入', icon: 'mdi-file-import-outline', group: '工具' },
  { name: 'berry', label: 'Berry 导入', icon: 'mdi-file-import-outline', group: '工具' },
  { name: 'pjsk', label: 'Pjsk 导入', icon: 'mdi-file-import-outline', group: '工具' },
  { name: 'riztime', label: 'Riztime 合并', icon: 'mdi-merge', group: '工具' },
  { name: 'extend', label: '扩展功能', icon: 'mdi-tune-variant', group: '设置' },
] as const;

const tools = computed(() => allTools.filter((t) => t.name !== 'net' || store.extend.netRender));

const view = computed<{ comp: unknown; props: Record<string, unknown> }>(() => {
  switch (store.route) {
    case 'render': return { comp: RenderPage, props: {} };
    case 'batch': return { comp: BatchPage, props: {} };
    case 'tasks': return { comp: TasksPage, props: {} };
    case 'settings': return { comp: SettingsPage, props: {} };
    case 'net': return { comp: NetRenderPage, props: {} };
    case 'chart-edit': return { comp: ChartEditPage, props: {} };
    case 'editor': return { comp: EditorPage, props: {} };
    case 'chart-mod': return { comp: ChartModPage, props: {} };
    case 'score': return { comp: ScoreCalcPage, props: {} };
    case 'noise': return { comp: NoisePlayerPage, props: {} };
    case 'malody': return { comp: MalodyPage, props: {} };
    case 'berry': return { comp: PackagePage, props: { kind: 'berry' } };
    case 'pjsk': return { comp: PackagePage, props: { kind: 'pjsk' } };
    case 'riztime': return { comp: RiztimePage, props: {} };
    case 'extend': return { comp: ExtendPage, props: {} };
    default: return { comp: RenderPage, props: {} };
  }
});

const activeTab = computed(() => {
  const r = store.route;
  if (r === 'render' || r === 'batch' || r === 'tasks' || r === 'settings') return r;
  return 'tools';
});

const activeTask = computed(() => store.tasks.activeTask);
const pendingCount = computed(() => store.tasks.pendingCount ?? 0);
const isRunning = computed(() => !!activeTask.value && (activeTask.value.status === 'RUNNING' || activeTask.value.status === 'LOADING'));

const stripText = computed(() => {
  const t = activeTask.value;
  if (isRunning.value && t) {
    const pct = t.total > 0 ? (t.frame * 100) / t.total : 0;
    return `渲染中 ${t.chart.name} · ${pct.toFixed(1)}%（${t.frame}/${t.total}）`;
  }
  if (pendingCount.value > 0) return `${pendingCount.value} 份待渲染，点击查看任务`;
  return '';
});

function toastColor(color: string): string {
  switch (color) {
    case 'success': return '#16a34a';
    case 'error': return '#dc2626';
    case 'warning': return '#d97706';
    default: return '#6d28d9';
  }
}

function go(name: RouteName) {
  // 工具面板打开时压了一条历史；选中工具后用目标路由替换这一条，避免返回时还要多点一次。
  const fromTools = toolsOpen.value;
  toolsOpen.value = false;
  navigate(name, '', fromTools);
}

function onPopState() {
  // 返回键先收起工具面板；路由本身由 store.ts 的 popstate 处理恢复。
  if (toolsOpen.value) toolsOpen.value = false;
}

function openTools() {
  if (toolsOpen.value) {
    toolsOpen.value = false;
    return;
  }
  toolsOpen.value = true;
  try {
    const state = (window.history.state ?? {}) as Record<string, unknown>;
    window.history.pushState({ ...state, __dprOverlay: 'tools' }, '');
  } catch {
    /* 忽略 */
  }
}

function closeTools() {
  if (!toolsOpen.value) return;
  toolsOpen.value = false;
  try {
    const state = window.history.state as { __dprOverlay?: string } | null;
    if (state?.__dprOverlay === 'tools') window.history.back();
  } catch {
    /* 忽略 */
  }
}

onMounted(() => {
  window.addEventListener('popstate', onPopState);
  void bootstrapStore();
});

onUnmounted(() => {
  window.removeEventListener('popstate', onPopState);
});
</script>

<template>
  <v-app class="m-app">
    <div v-if="!store.ready" class="m-splash">
      <div class="m-splash__logo">DP</div>
      <div class="m-splash__title">DPRecorder-Next</div>
      <div class="m-splash__sub">正在初始化渲染引擎…</div>
      <v-progress-circular indeterminate color="primary" size="28" width="3" class="mt-4" />
    </div>

    <div v-else class="m-shell">
      <main class="m-main">
        <component :is="view.comp" v-bind="view.props" :key="store.route" />
      </main>

      <div v-if="stripText" class="m-strip" @click="go('tasks')">
        <v-icon size="14" color="primary">{{ isRunning ? 'mdi-progress-clock' : 'mdi-tray-full' }}</v-icon>
        <span style="flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap">{{ stripText }}</span>
        <v-progress-linear
          v-if="isRunning && activeTask && activeTask.total > 0"
          :model-value="(activeTask.frame * 100) / activeTask.total"
          color="primary"
          height="4"
          rounded
        />
      </div>

      <nav class="m-tabbar">
        <button type="button" class="m-tab" :class="{ 'm-tab--on': activeTab === 'render' }" @click="go('render')">
          <v-icon size="22">mdi-auto-fix</v-icon>
          <span>渲染</span>
        </button>
        <button type="button" class="m-tab" :class="{ 'm-tab--on': activeTab === 'batch' }" @click="go('batch')">
          <v-icon size="22">mdi-filmstrip-box-multiple</v-icon>
          <span>批量</span>
        </button>
        <button type="button" class="m-tab" :class="{ 'm-tab--on': activeTab === 'tasks' }" @click="go('tasks')">
          <v-badge
            :model-value="pendingCount > 0"
            :content="pendingCount"
            color="primary"
            offset-x="10"
            offset-y="-4"
          >
            <v-icon size="22">mdi-server</v-icon>
          </v-badge>
          <span>任务</span>
        </button>
        <button type="button" class="m-tab" :class="{ 'm-tab--on': activeTab === 'tools' }" @click="openTools">
          <v-icon size="22">mdi-view-grid-outline</v-icon>
          <span>工具</span>
        </button>
        <button type="button" class="m-tab" :class="{ 'm-tab--on': activeTab === 'settings' }" @click="go('settings')">
          <v-icon size="22">mdi-cog-outline</v-icon>
          <span>设置</span>
        </button>
      </nav>
    </div>

    <!-- 工具面板 -->
    <transition name="m-sheet-fade">
      <div v-if="toolsOpen" class="m-sheet-mask" @click.self="closeTools">
        <div class="m-sheet">
          <div class="m-sheet__handle" />
          <div class="m-sheet__title">工具</div>
          <div class="m-sheet__grid">
            <button
              v-for="t in tools"
              :key="t.name"
              type="button"
              class="m-sheet__item"
              :class="{ 'm-sheet__item--on': store.route === t.name }"
              @click="go(t.name)"
            >
              <v-icon size="22" color="#c4b5fd">{{ t.icon }}</v-icon>
              <span>{{ t.label }}</span>
            </button>
          </div>
        </div>
      </div>
    </transition>

    <!-- 轻提示 -->
    <div class="m-toasts">
      <transition-group name="m-toast">
        <div
          v-for="t in store.toasts"
          :key="t.id"
          class="m-toast"
          :style="{ background: toastColor(t.color) }"
        >
          {{ t.text }}
        </div>
      </transition-group>
    </div>
  </v-app>
</template>
