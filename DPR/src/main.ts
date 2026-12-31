import './design/tokens.css';
import './design/config.css';
import './design/dialog.css';
import './assets/main.css';
import '@mdi/font/css/materialdesignicons.css';

import { createApp } from 'vue';
import { createI18n } from 'vue-i18n';

import { createVuetify } from 'vuetify';
// 组件由 `vite-plugin-vuetify` 的按需引入在编译模板时逐个 import（见 `vite.config.ts`），
// 这里只保留指令的全量注册（体积很小，且模板里的 `v-ripple` 等是运行时解析的）。
import * as directives from 'vuetify/directives';
import { aliases, mdi } from 'vuetify/iconsets/mdi';

import 'vuetify/styles';

import { DeepDark } from './theme';
import { applyPhiTheme } from './design/theme';

import moment from 'moment';
import 'moment/dist/locale/zh-cn';

import mainZhCN from './locales/zh-CN/main.json';
import appzhCN from './locales/zh-CN/app.json';
import batchzhCN from './locales/zh-CN/batch.json';
import configzhCN from './locales/zh-CN/config.json';
import renderzhCN from './locales/zh-CN/render.json';
import rpezhCN from './locales/zh-CN/rpe.json';
import settingzhCN from './locales/zh-CN/setting.json';
import taskzhCN from './locales/zh-CN/task.json';
import noisePlayerzhCN from './locales/zh-CN/noise-player.json';
import malodyzhCN from './locales/zh-CN/malody.json';
import berryzhCN from './locales/zh-CN/berry.json';
import riztimezhCN from './locales/zh-CN/riztime.json';
import pjskzhCN from './locales/zh-CN/pjsk.json';
import debuggerzhCN from './locales/zh-CN/debugger.json';
import scorezhCN from './locales/zh-CN/score.json';
import netrenderzhCN from './locales/zh-CN/netrender.json';
import clusterzhCN from './locales/zh-CN/cluster.json';

const i18n = createI18n({
  locale: 'zh-CN',
  fallbackLocale: 'zh-CN',
  messages: {
    'zh-CN': {
      ...mainZhCN,
      ...appzhCN,
      ...batchzhCN,
      ...configzhCN,
      ...renderzhCN,
      ...rpezhCN,
      ...settingzhCN,
      ...taskzhCN,
      ...noisePlayerzhCN,
      ...malodyzhCN,
      ...berryzhCN,
      ...riztimezhCN,
      ...pjskzhCN,
      ...debuggerzhCN,
      ...scorezhCN,
      ...netrenderzhCN,
      ...clusterzhCN,
    },
  },
  legacy: false,
  missing(_locale, key) {
    if (key.startsWith('title-')) return '';
    return key;
  },
});

applyPhiTheme();
moment.locale('zh-cn');

const vuetify = createVuetify({
  directives,
  defaults: {
    VCombobox: {
      transition: 'fade-transition',
    },
    VAutocomplete: {
      transition: 'fade-transition',
    },
  },
  theme: {
    defaultTheme: 'DeepDark',
    themes: {
      DeepDark,
    },
  },
  icons: {
    defaultSet: 'mdi',
    aliases,
    sets: {
      mdi,
    },
  },
});

let mounted = false;

/**
 * Android：只挂移动端外壳（Tauri 2 WebView 里由 `DprBridgePlugin` 提供后端能力），
 * 不走桌面那套窗口标记 / 路由，也不调用桌面后端的 `syncChartAnimationDefaults`。
 */
async function bootstrapAndroid() {
  const { default: AndroidApp } = await import('./android/AndroidApp.vue');
  const app = createApp(AndroidApp);
  app.use(i18n).use(vuetify);
  app.mount('#app');
  mounted = true;
}

/**
 * 桌面：三个窗口是同一份前端在不同 webview 里打开的，URL 上各带一个标记：
 * `editor=1` → DPEditor（Rust 的 `open_editor_window` 建），`debug=1` → DPDebugger
 * （`debugger::open_debug_window` 建）。这两个只挂自己的根组件 —— 不装路由，
 * 也不渲染主界面那套左栏外壳。
 *
 * 演出动画的默认值只在 `assets/chart-animation.toml` 写一份（后端读它），
 * 所以先跟后端要一次、覆盖掉 `DEFAULT_RENDER_CONFIG` 里的字面量，再挂组件 ——
 * 否则组件在 `setup` 里读到的还是前端那份旧值。
 */
async function bootstrapDesktop() {
  const [{ default: App }, { default: EditorWindow }, { default: DebugWindow }, { default: router }, { syncChartAnimationDefaults }] =
    await Promise.all([
      import('./App.vue'),
      import('./editor/EditorWindow.vue'),
      import('./debugger/DebugWindow.vue'),
      import('./router'),
      import('./model'),
    ]);

  await syncChartAnimationDefaults();

  const windowFlags = new URLSearchParams(window.location.search);
  const isEditorWindow = windowFlags.has('editor');
  const isDebugWindow = windowFlags.has('debug');
  const rootComponent = isEditorWindow ? EditorWindow : isDebugWindow ? DebugWindow : App;

  const app = createApp(rootComponent);
  app.use(i18n).use(vuetify);

  if (!isEditorWindow && !isDebugWindow) app.use(router);

  app.mount('#app');
  mounted = true;
}

/**
 * 挂载失败时别留一片纯白：把错误写进 `#app`，至少能看出是哪一步炸了。
 * 已经挂载之后就不再动界面，只把错误打到控制台（否则一个偶发错误会把整个界面清掉）。
 */
function reportFatal(err: unknown) {
  console.error('[bootstrap]', err);
  if (mounted) return;
  const root = document.getElementById('app');
  if (!root) return;
  const text = err instanceof Error ? `${err.name}: ${err.message}\n${err.stack ?? ''}` : String(err);
  const pre = document.createElement('pre');
  pre.style.cssText = 'margin:0;padding:24px;color:#ff9d9d;font:13px/1.6 Consolas,monospace;white-space:pre-wrap;';
  pre.textContent = `界面没有起来：\n${text}`;
  root.replaceChildren(pre);
}

window.addEventListener('error', (e) => reportFatal(e.error ?? e.message));
window.addEventListener('unhandledrejection', (e) => reportFatal(e.reason));

if (__DPR_ANDROID__) {
  void bootstrapAndroid().catch(reportFatal);
} else {
  void bootstrapDesktop().catch(reportFatal);
}

export { i18n };
