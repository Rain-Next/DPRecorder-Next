import { reactive } from 'vue';
import { call } from './bridge';
import type {
  BootstrapData,
  ChartEntry,
  Codecs,
  ConfigMeta,
  ConfigState,
  GameSettings,
  Pack,
  StorageStatus,
  TasksState,
} from './types';

export type RouteName =
  | 'render'
  | 'batch'
  | 'tasks'
  | 'settings'
  | 'net'
  | 'chart-edit'
  | 'editor'
  | 'chart-mod'
  | 'score'
  | 'noise'
  | 'malody'
  | 'berry'
  | 'pjsk'
  | 'riztime'
  | 'extend';

export interface NavItem {
  name: RouteName;
  label: string;
  icon: string;
  group: '渲染' | '编辑 / 工具';
}

export const NAV_ITEMS: NavItem[] = [
  { name: 'render', label: '渲染', icon: 'mdi-auto-fix', group: '渲染' },
  { name: 'batch', label: '批量', icon: 'mdi-filmstrip-box-multiple', group: '渲染' },
  { name: 'tasks', label: '任务', icon: 'mdi-server', group: '渲染' },
  { name: 'net', label: '网上渲染', icon: 'mdi-lan-connect', group: '渲染' },
  { name: 'chart-edit', label: '编辑窗口', icon: 'mdi-file-edit-outline', group: '编辑 / 工具' },
  { name: 'chart-mod', label: '谱面修改', icon: 'mdi-wrench-outline', group: '编辑 / 工具' },
  { name: 'score', label: '分数计算', icon: 'mdi-calculator-variant-outline', group: '编辑 / 工具' },
  { name: 'noise', label: '噪域播放器', icon: 'mdi-movie-open-star-outline', group: '编辑 / 工具' },
  { name: 'malody', label: 'Malody 导入', icon: 'mdi-file-import-outline', group: '编辑 / 工具' },
  { name: 'berry', label: 'Berry 导入', icon: 'mdi-file-import-outline', group: '编辑 / 工具' },
  { name: 'pjsk', label: 'Pjsk 导入', icon: 'mdi-file-import-outline', group: '编辑 / 工具' },
  { name: 'riztime', label: 'Riztime 合并', icon: 'mdi-file-import-outline', group: '编辑 / 工具' },
  { name: 'extend', label: '扩展功能', icon: 'mdi-tune-variant', group: '编辑 / 工具' },
  { name: 'settings', label: '设置', icon: 'mdi-cog', group: '编辑 / 工具' },
];

export const ROUTE_TITLES: Record<RouteName, string> = {
  render: '渲染',
  batch: '批量渲染',
  tasks: '任务',
  settings: '设置',
  net: '网上渲染',
  'chart-edit': '编辑窗口',
  editor: '编辑器',
  'chart-mod': '谱面修改',
  score: '分数计算器',
  noise: '噪域播放器',
  malody: 'Malody 导入',
  berry: 'Berry 导入',
  pjsk: 'Pjsk 导入',
  riztime: 'Riztime 合并',
  extend: '扩展功能',
};

export type ExtendFeatureKey = 'netRender' | 'cluster';

function readExtendFlag(key: ExtendFeatureKey): boolean {
  try {
    const raw = window.localStorage.getItem(`DPRecorder.extend.${key === 'netRender' ? 'net-render' : 'cluster'}`);
    return raw === null ? true : raw === 'true';
  } catch {
    return true;
  }
}

export const EXTEND_FEATURES: { key: ExtendFeatureKey; label: string; icon: string; tip: string }[] = [
  {
    key: 'netRender',
    label: '网上渲染',
    icon: 'mdi-lan-connect',
    tip: '通过 LocalSend 协议在局域网接收谱面，自动渲染并回传成片（默认端口 1016）。',
  },
  {
    key: 'cluster',
    label: '集群渲染',
    icon: 'mdi-server-network',
    tip: '把谱面任务分发给局域网内多台设备并行渲染，主节点默认端口 1017；Android 作为工作节点连接。',
  },
];

export interface ToastMessage {
  id: number;
  text: string;
  color: string;
}

export const store = reactive({
  ready: false,
  version: '',
  dataRoot: '',
  outDir: '',
  chartOutDir: '',
  videoOutDir: '',
  settings: null as GameSettings | null,
  configMeta: null as ConfigMeta | null,
  configState: null as ConfigState | null,
  packs: [] as Pack[],
  codecs: { avc: false, hevc: false, mpeg4: false } as Codecs,
  storage: { granted: false, outDir: '' } as StorageStatus,
  tasks: {
    tasks: [],
    activeId: null,
    pendingId: null,
    lastId: null,
    running: false,
    pendingCount: 0,
    epoch: 0,
    activeTask: null,
  } as TasksState,
  route: 'render' as RouteName,
  editorDraftId: '' as string,
  renderChart: null as ChartEntry | null,
  batchCharts: [] as ChartEntry[],
  malodyIncoming: '' as string,
  extend: {
    netRender: readExtendFlag('netRender'),
    cluster: readExtendFlag('cluster'),
  } as Record<ExtendFeatureKey, boolean>,
  toasts: [] as ToastMessage[],
});

let toastSeq = 0;
export function toast(text: string, color = 'info') {
  const id = ++toastSeq;
  store.toasts.push({ id, text, color });
  window.setTimeout(() => {
    const i = store.toasts.findIndex((x) => x.id === id);
    if (i >= 0) store.toasts.splice(i, 1);
  }, 3200);
}

export function errText(e: unknown): string {
  if (e instanceof Error) return e.message;
  return String(e ?? '未知错误');
}

export function setExtendFeature(key: ExtendFeatureKey, value: boolean) {
  store.extend[key] = value;
  try {
    window.localStorage.setItem(`DPRecorder.extend.${key === 'netRender' ? 'net-render' : 'cluster'}`, String(value));
  } catch {
    /* localStorage 不可用时只保留内存状态 */
  }
  if (!value && store.route === 'net' && (key === 'cluster' || key === 'netRender')) {
    navigate('extend');
  }
}

let historyBound = false;

/**
 * 安卓返回键 / 手势返回走 WebView 历史：每次进页面压一条 state，
 * 返回时按 state 恢复路由（编辑器还会恢复草稿 id）。
 */
function installBackHistory() {
  if (historyBound || typeof window === 'undefined' || !window.history) return;
  historyBound = true;
  try {
    const initial = { __dpr: true, route: store.route, editorDraftId: store.editorDraftId };
    if (!(window.history.state as { __dpr?: boolean } | null)?.__dpr) {
      window.history.replaceState(initial, '');
    }
    window.addEventListener('popstate', (event) => {
      const state = event.state as { __dpr?: boolean; route?: string; editorDraftId?: string } | null;
      const next = state?.route && state.route in ROUTE_TITLES ? (state.route as RouteName) : 'render';
      store.route = next;
      store.editorDraftId = next === 'editor' && typeof state?.editorDraftId === 'string' ? state.editorDraftId : '';
    });
  } catch {
    /* 历史 API 不可用时退回无返回栈的行为 */
  }
}

export function navigate(name: RouteName, draftId = '', replace = false) {
  const same = store.route === name && (name !== 'editor' || store.editorDraftId === draftId);
  store.route = name;
  if (name === 'editor') store.editorDraftId = draftId;
  if (typeof window === 'undefined' || !window.history) return;
  try {
    const state = { __dpr: true, route: store.route, editorDraftId: store.editorDraftId };
    if (replace) window.history.replaceState(state, '');
    else if (!same) window.history.pushState(state, '');
  } catch {
    /* ignore */
  }
}

// ───────────────────────────── bootstrap / 轮询 ─────────────────────────────

let tasksTimer: number | undefined;
let incomingTimer: number | undefined;
let bootstrapped = false;

export async function bootstrapStore() {
  if (bootstrapped) return;
  bootstrapped = true;
  installBackHistory();
  try {
    const data = await call<BootstrapData>('bootstrap');
    store.settings = data.settings;
    store.configMeta = data.configMeta;
    store.configState = data.configState;
    store.packs = data.packs;
    store.codecs = data.codecs;
    store.storage = data.storage;
    store.dataRoot = data.dataRoot;
    store.outDir = data.outDir;
    store.chartOutDir = data.chartOutDir ?? data.outDir;
    store.videoOutDir = data.videoOutDir ?? data.outDir;
    store.version = data.version;
    store.ready = true;
    tasksTimer = window.setInterval(() => void refreshTasks(true), 700);
    incomingTimer = window.setInterval(() => void pollIncoming(), 1000);
    window.setTimeout(() => void pollIncoming(), 300);
  } catch (e) {
    store.ready = true;
    toast(`初始化失败：${errText(e)}`, 'error');
  }
}

export function stopStorePolling() {
  if (tasksTimer) window.clearInterval(tasksTimer);
  if (incomingTimer) window.clearInterval(incomingTimer);
  tasksTimer = undefined;
  incomingTimer = undefined;
}

export async function refreshTasks(silent = false) {
  try {
    store.tasks = await call<TasksState>('tasks.state');
  } catch (e) {
    if (!silent) toast(errText(e), 'error');
  }
}

export async function refreshConfigState() {
  try {
    store.configState = await call<ConfigState>('config.state');
    if (store.configState) {
      store.storage.granted = store.configState.storageGranted;
      if (store.configState.chartOutDir) store.chartOutDir = store.configState.chartOutDir;
      if (store.configState.videoOutDir) store.videoOutDir = store.configState.videoOutDir;
      store.packs.forEach((p) => {
        p.complete = store.configState?.packs?.[p.name] ?? p.complete;
      });
    }
  } catch (e) {
    toast(errText(e), 'error');
  }
}

export async function refreshSettings() {
  try {
    store.settings = await call<GameSettings>('settings.get');
  } catch (e) {
    toast(errText(e), 'error');
  }
}

export async function refreshPacks() {
  try {
    store.packs = await call<Pack[]>('packs.list');
  } catch (e) {
    toast(errText(e), 'error');
  }
}

export async function saveSettings(next: GameSettings) {
  store.settings = await call<GameSettings>('settings.save', { ...next });
  await Promise.all([refreshConfigState(), refreshPacks()]);
}

export async function requestStorage(): Promise<boolean> {
  try {
    const s = await call<StorageStatus>('storage.request');
    store.storage = s;
    if (store.configState) store.configState.storageGranted = s.granted;
    if (s.granted) toast('已授予所有文件访问权限', 'success');
    else toast('未授予权限，写入工具产物会失败', 'warning');
    return s.granted;
  } catch (e) {
    toast(errText(e), 'error');
    return false;
  }
}

export async function ensureStorage(): Promise<boolean> {
  if (store.storage.granted) return true;
  return requestStorage();
}

export async function applyChartToConfig(chart: ChartEntry) {
  try {
    store.configState = await call<ConfigState>('config.applyChart', { chart });
  } catch (e) {
    toast(errText(e), 'error');
  }
}

// ───────────────────────────── 文件 / 图片 ─────────────────────────────

const imageCache = new Map<string, string>();

export async function loadImageDataUrl(path: string | null | undefined): Promise<string> {
  if (!path) return '';
  if (imageCache.has(path)) return imageCache.get(path) as string;
  try {
    const res = await call<{ dataUrl: string }>('file.image', { path });
    imageCache.set(path, res.dataUrl);
    return res.dataUrl;
  } catch {
    return '';
  }
}

export function formatSeconds(seconds: number): string {
  const total = Math.max(0, Math.round(seconds));
  return `${Math.floor(total / 60)}:${String(total % 60).padStart(2, '0')}`;
}

export function formatSize(bytes: number): string {
  if (bytes >= 1024 * 1024) return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
  return `${Math.max(1, Math.round(bytes / 1024))} KB`;
}

export function formatTime(ms: number): string {
  if (!ms) return '';
  const d = new Date(ms);
  const p = (n: number) => String(n).padStart(2, '0');
  return `${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
}

// ───────────────────────────── 外部打开 / 剪贴板 / 接收文件 ─────────────────────────────

export async function openUrl(url: string) {
  await call('app.openUrl', { url });
}

export async function setClipboard(text: string) {
  try {
    await call('clipboard.set', { text });
  } catch {
    await navigator.clipboard?.writeText(text);
  }
}

export async function pollIncoming() {
  try {
    const res = await call<null | { kind: 'chart'; chart: ChartEntry } | { kind: 'malody'; path: string; name: string }>(
      'app.consumeIncoming',
    );
    if (!res) return;
    if (res.kind === 'chart') {
      store.renderChart = res.chart;
      await applyChartToConfig(res.chart);
      navigate('render');
      toast(`已载入谱面：${res.chart.name}`, 'success');
    } else if (res.kind === 'malody') {
      store.malodyIncoming = res.path;
      navigate('malody');
      toast(`已接收 Malody 谱面：${res.name}`, 'info');
    }
  } catch {
    // 轮询失败静默：下次再试
  }
}
