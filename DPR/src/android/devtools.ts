/**
 * Android 开发者选项与性能覆盖层（自包含 DOM 版）。
 *
 * 思路参考 XylosK14/DPRecorder-Android 的移动端开发者选项（GPL-3.0），按本仓库
 * Android 桥接（`bridge.ts` 的 `call`）重写：不依赖 Vue 组件，由 `bridge.ts` 启动时
 * 初始化，面板直接挂到 `document.body`。
 *
 * 打开方式：1.2 秒内连续点击屏幕左上角 5 次。
 * 所有开关只写 `localStorage` 的 `DPRecorder.dev.*`，不碰后端 `config.toml`。
 */

export type DevKey = 'enabled' | 'perf' | 'perfDetail' | 'slowFrame' | 'invokeLog' | 'noAnim' | 'outline' | 'grid';
const PREFIX = 'DPRecorder.dev.';
const KEYS: DevKey[] = ['enabled', 'perf', 'perfDetail', 'slowFrame', 'invokeLog', 'noAnim', 'outline', 'grid'];

const OPTION_ROWS: { key: DevKey; label: string; tip: string }[] = [
  { key: 'perf', label: '性能覆盖层', tip: '右上角显示 FPS / 最长帧 / JS 堆 / DOM 与桥接耗时' },
  { key: 'perfDetail', label: '详细性能信息', tip: '覆盖层多显示 WebView 版本、像素比与桥接统计' },
  { key: 'slowFrame', label: '慢帧告警', tip: '单帧超过 50ms 记一次，覆盖层变红' },
  { key: 'invokeLog', label: '桥接耗时日志', tip: '每次 Kotlin 桥接调用在控制台打一行方法名与耗时' },
  { key: 'noAnim', label: '禁用界面动画', tip: '关闭过渡与关键帧动画，用来判断动画是否拖慢界面' },
  { key: 'outline', label: '布局边界', tip: '给每个元素描一圈虚线，量间距、找溢出' },
  { key: 'grid', label: '布局栅格', tip: '12 列半透明竖条 + 8px 横线，对版心' },
];

function readPref(key: DevKey): boolean {
  try {
    return window.localStorage.getItem(PREFIX + key) === 'true';
  } catch {
    return false;
  }
}

function writePref(key: DevKey, value: boolean) {
  try {
    if (value) window.localStorage.setItem(PREFIX + key, 'true');
    else window.localStorage.removeItem(PREFIX + key);
  } catch {
    /* ignore */
  }
}

const prefs = Object.fromEntries(KEYS.map((k) => [k, readPref(k)])) as Record<DevKey, boolean>;
const devStats = { slowFrame: 0, worstFrame: 0, calls: 0, totalMs: 0, last: '' };
let appVersion = '';
let dataRoot = '';

const CSS_TEXT = `
html.m-dev-no-anim *,html.m-dev-no-anim *::before,html.m-dev-no-anim *::after{transition:none!important;animation:none!important}
html.m-dev-outline :not(html):not(body):not(.m-dev-perf):not(.m-dev-perf *):not(.m-dev-panel-mask):not(.m-dev-panel-mask *){outline:1px dashed rgba(122,170,255,.32);outline-offset:-1px}
html.m-dev-grid::after{content:'';position:fixed;inset:0;z-index:9997;pointer-events:none;background-image:repeating-linear-gradient(to right,rgba(122,170,255,.30) 0 1px,transparent 1px calc(100%/12)),repeating-linear-gradient(to bottom,rgba(122,170,255,.16) 0 1px,transparent 1px 8px);background-size:calc(100%/12) 100%,100% 8px}
.m-dev-perf{position:fixed;top:calc(10px + env(safe-area-inset-top));right:calc(10px + env(safe-area-inset-right));z-index:9999;max-width:88vw;padding:3px 8px;border:1px solid rgba(255,255,255,.16);border-radius:4px;background:rgba(13,13,17,.84);color:#d4d4dc;font-family:ui-monospace,SFMono-Regular,Menlo,Consolas,monospace;font-size:10px;line-height:15px;pointer-events:none;word-break:break-word}
.m-dev-perf--warn{color:#ff9d9d;border-color:rgba(255,107,107,.55)}
.m-dev-perf__sub{margin-top:2px;padding-top:2px;border-top:1px solid rgba(255,255,255,.12);color:#9b9ba8;font-size:9.5px}
.m-dev-panel-mask{position:fixed;inset:0;z-index:10000;display:none;align-items:center;justify-content:center;padding:16px;background:rgba(0,0,0,.62)}
.m-dev-panel-mask.m-dev-show{display:flex}
.m-dev-panel{width:min(460px,100%);max-height:84vh;overflow:auto;padding:14px 16px 16px;border:1px solid rgba(255,255,255,.14);border-radius:8px;background:#17171c;color:#e4e4ea;font-size:13px;line-height:1.45;box-shadow:0 12px 40px rgba(0,0,0,.6)}
.m-dev-panel__head{display:flex;align-items:center;gap:8px;margin-bottom:10px}
.m-dev-panel__title{flex:1;font-size:15px;font-weight:700}
.m-dev-panel__close{width:30px;height:30px;border:1px solid rgba(255,255,255,.18);border-radius:4px;background:#232329;color:#d4d4dc;font-size:16px;cursor:pointer}
.m-dev-row{display:flex;align-items:flex-start;gap:10px;padding:8px 0;border-top:1px solid rgba(255,255,255,.07)}
.m-dev-row:first-of-type{border-top:0}
.m-dev-row input{width:18px;height:18px;margin:1px 0 0;accent-color:#8b5cf6;flex:none}
.m-dev-row__label{flex:1;min-width:0}
.m-dev-row__name{font-weight:600}
.m-dev-row__tip{margin-top:1px;color:#8d8d98;font-size:11.5px}
.m-dev-row.m-dev-locked{opacity:.45}
.m-dev-actions{display:flex;flex-wrap:wrap;gap:8px;margin-top:12px}
.m-dev-btn{padding:7px 12px;border:1px solid rgba(139,92,246,.45);border-radius:4px;background:#251f36;color:#ddd6fe;font-size:12px;cursor:pointer}
.m-dev-btn--danger{border-color:rgba(248,113,113,.5);color:#fca5a5}
.m-dev-credit{margin-top:12px;padding-top:10px;border-top:1px solid rgba(255,255,255,.08);color:#8d8d98;font-size:11.5px}
.m-dev-toast{position:fixed;left:50%;bottom:calc(24px + env(safe-area-inset-bottom));z-index:10002;transform:translateX(-50%);max-width:88vw;padding:8px 14px;border-radius:6px;background:#6d28d9;color:#fff;font-size:12.5px;box-shadow:0 6px 20px rgba(0,0,0,.45);transition:opacity .2s ease}
`;

let inited = false;
let overlay: HTMLDivElement | null = null;
let mask: HTMLDivElement | null = null;
let perfMain: HTMLDivElement | null = null;
let perfSub: HTMLDivElement | null = null;
let unlockInput: HTMLInputElement | null = null;
let optionNodes: { row: HTMLElement; input: HTMLInputElement }[] = [];
let toastTimer = 0;
let perfRaf = 0;
let perfFrames = 0;
let perfLast = 0;
let perfLastFrame = 0;
let perfTimer = 0;

function el<K extends keyof HTMLElementTagNameMap>(tag: K, className = '', text = ''): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text) node.textContent = text;
  return node;
}

function deviceInfoText(): string {
  const ua = navigator.userAgent;
  const webView = /Chrome\/([\d.]+)/.exec(ua)?.[1] ?? '未知';
  const heap = (performance as Performance & { memory?: { jsHeapSizeLimit: number } }).memory;
  const lines = [
    `DPRecorder-Next ${appVersion || '未知版本'}`,
    `UA: ${ua}`,
    `WebView: ${webView}`,
    `屏幕: ${window.screen.width}×${window.screen.height} @${window.devicePixelRatio}x（视口 ${window.innerWidth}×${window.innerHeight}）`,
    `CPU 线程: ${navigator.hardwareConcurrency ?? '未知'}`,
    `设备内存: ${(navigator as Navigator & { deviceMemory?: number }).deviceMemory ?? '未知'} GB`,
    `JS 堆上限: ${heap ? (heap.jsHeapSizeLimit / 1048576).toFixed(0) + ' MB' : '未知'}`,
    `语言: ${navigator.language}`,
  ];
  if (dataRoot) lines.push(`数据目录: ${dataRoot}`);
  return lines.join('\n');
}

async function copyText(text: string): Promise<boolean> {
  try {
    if (navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch {
    /* fallback */
  }
  const area = document.createElement('textarea');
  area.value = text;
  area.style.cssText = 'position:fixed;top:-1000px;opacity:0;';
  document.body.appendChild(area);
  area.select();
  let ok = false;
  try {
    ok = document.execCommand('copy');
  } catch {
    ok = false;
  }
  area.remove();
  return ok;
}

function showToast(text: string) {
  if (!document.body) return;
  let node = document.querySelector<HTMLDivElement>('.m-dev-toast');
  if (!node) {
    node = el('div', 'm-dev-toast');
    document.body.appendChild(node);
  }
  node.textContent = text;
  node.style.opacity = '1';
  window.clearTimeout(toastTimer);
  toastTimer = window.setTimeout(() => {
    if (node) node.style.opacity = '0';
  }, 2200);
}

function applyPrefs() {
  if (typeof document === 'undefined') return;
  const root = document.documentElement;
  root.classList.toggle('m-dev-no-anim', prefs.enabled && prefs.noAnim);
  root.classList.toggle('m-dev-outline', prefs.enabled && prefs.outline);
  root.classList.toggle('m-dev-grid', prefs.enabled && prefs.grid);
  if (overlay) overlay.style.display = prefs.enabled && prefs.perf ? 'block' : 'none';
  if (unlockInput) unlockInput.checked = prefs.enabled;
  for (const { row, input } of optionNodes) {
    input.checked = prefs[input.dataset.key as DevKey];
    input.disabled = !prefs.enabled;
    row.classList.toggle('m-dev-locked', !prefs.enabled);
  }
  if (prefs.enabled && prefs.perf) startPerf();
  else stopPerf();
}

function notifyPrefsChanged() {
  if (typeof window !== 'undefined') {
    window.dispatchEvent(new CustomEvent('dpr-dev-prefs'));
  }
}

function savePref(key: DevKey, value: boolean) {
  prefs[key] = value;
  writePref(key, value);
  applyPrefs();
  notifyPrefsChanged();
}

/** 给设置页的「开发者选项」分区用：读写同一份 localStorage 偏好。 */
export function getDevPrefs(): Record<DevKey, boolean> {
  return { ...prefs };
}

export function setDevPref(key: DevKey, value: boolean) {
  savePref(key, value);
}

export function openDevPanel() {
  openPanel();
}

/** 由 `bridge.ts` 的 `call()` 在成功/失败后都调一次 */
export function recordBridgeCall(method: string, ms: number) {
  devStats.calls += 1;
  devStats.totalMs += ms;
  devStats.last = `${method} ${ms.toFixed(1)}ms`;
  if (prefs.enabled && prefs.invokeLog) console.log(`[bridge] ${method} ${ms.toFixed(1)}ms`);
}

/** 由 bootstrap 把版本与数据目录交给「复制设备信息」 */
export function setDeviceContext(version: string, root = '') {
  appVersion = version || '';
  dataRoot = root || '';
}

function perfFlush(now: number) {
  if (!perfMain) return;
  const fps = Math.round((perfFrames * 1000) / Math.max(1, now - perfLast));
  const heap = (performance as Performance & { memory?: { usedJSHeapSize: number } }).memory;
  const mb = heap ? (heap.usedJSHeapSize / 1048576).toFixed(1) : '—';
  const parts = [`${fps} FPS`];
  if (prefs.perfDetail) parts.push(`最长 ${devStats.worstFrame.toFixed(1)}ms`);
  if (prefs.slowFrame) parts.push(`慢帧 ${devStats.slowFrame}`);
  parts.push(`${mb} MB`, `${document.getElementsByTagName('*').length} DOM`);
  if (prefs.perfDetail) {
    const webView = /Chrome\/(\d+)/.exec(navigator.userAgent)?.[1] ?? '?';
    parts.push(`WV ${webView}`, `DPR ${window.devicePixelRatio}x`);
  }
  perfMain.textContent = parts.join(' · ');
  if (perfSub) {
    perfSub.style.display = prefs.perfDetail ? 'block' : 'none';
    perfSub.textContent = `桥接 ${devStats.calls} 次 · 累计 ${Math.round(devStats.totalMs)}ms${devStats.last ? ` · 最近 ${devStats.last}` : ''}`;
  }
  if (overlay) overlay.classList.toggle('m-dev-perf--warn', prefs.enabled && prefs.slowFrame && devStats.slowFrame > 0);
  perfFrames = 0;
  devStats.slowFrame = 0;
  devStats.worstFrame = 0;
  perfLast = now;
}

function perfLoop(now: number) {
  if (perfLastFrame) {
    const dt = now - perfLastFrame;
    if (dt > devStats.worstFrame) devStats.worstFrame = dt;
    if (dt > 50) devStats.slowFrame += 1;
  }
  perfLastFrame = now;
  perfFrames += 1;
  if (!perfLast) perfLast = now;
  if (now - perfLast >= 500) perfFlush(now);
  perfRaf = requestAnimationFrame(perfLoop);
}

function startPerf() {
  if (perfRaf) return;
  perfFrames = 0;
  perfLast = 0;
  perfLastFrame = 0;
  devStats.slowFrame = 0;
  devStats.worstFrame = 0;
  perfRaf = requestAnimationFrame(perfLoop);
  window.clearInterval(perfTimer);
  perfTimer = window.setInterval(() => {
    if (prefs.enabled && prefs.perf && performance.now() - perfLast > 1500) perfFlush(performance.now());
  }, 1000);
}

function stopPerf() {
  if (perfRaf) cancelAnimationFrame(perfRaf);
  perfRaf = 0;
  window.clearInterval(perfTimer);
  perfTimer = 0;
  perfFrames = 0;
  perfLast = 0;
  perfLastFrame = 0;
  overlay?.classList.remove('m-dev-perf--warn');
}

function openPanel() {
  applyPrefs();
  mask?.classList.add('m-dev-show');
}

function closePanel() {
  mask?.classList.remove('m-dev-show');
}

function resetPrefs(showToastMessage = true) {
  for (const key of KEYS) {
    prefs[key] = false;
    writePref(key, false);
  }
  applyPrefs();
  notifyPrefsChanged();
  if (showToastMessage) showToast('已重置开发者偏好');
}

export function resetDevPrefs() {
  resetPrefs(false);
}

function buildPanel() {
  mask = el('div', 'm-dev-panel-mask');
  const panel = el('div', 'm-dev-panel');
  const head = el('div', 'm-dev-panel__head');
  head.appendChild(el('div', 'm-dev-panel__title', '开发者选项'));
  const close = el('button', 'm-dev-panel__close', '×');
  close.type = 'button';
  close.addEventListener('click', closePanel);
  head.appendChild(close);
  panel.appendChild(head);

  const master = el('label', 'm-dev-row');
  unlockInput = el('input');
  unlockInput.type = 'checkbox';
  unlockInput.addEventListener('change', () => savePref('enabled', unlockInput!.checked));
  master.appendChild(unlockInput);
  const masterText = el('span', 'm-dev-row__label');
  masterText.appendChild(el('span', 'm-dev-row__name', '启用开发者选项'));
  masterText.appendChild(el('div', 'm-dev-row__tip', '总闸；关着时下面所有调试开关都不生效'));
  master.appendChild(masterText);
  panel.appendChild(master);

  for (const opt of OPTION_ROWS) {
    const row = el('label', 'm-dev-row');
    const input = el('input');
    input.type = 'checkbox';
    input.dataset.key = opt.key;
    input.addEventListener('change', () => savePref(opt.key, input.checked));
    row.appendChild(input);
    const text = el('span', 'm-dev-row__label');
    text.appendChild(el('span', 'm-dev-row__name', opt.label));
    text.appendChild(el('div', 'm-dev-row__tip', opt.tip));
    row.appendChild(text);
    panel.appendChild(row);
    optionNodes.push({ row, input });
  }

  const actions = el('div', 'm-dev-actions');
  const copyBtn = el('button', 'm-dev-btn', '复制设备信息');
  copyBtn.type = 'button';
  copyBtn.addEventListener('click', async () => {
    const ok = await copyText(deviceInfoText());
    showToast(ok ? '已复制设备信息' : '复制失败，请检查剪贴板权限');
  });
  const resetBtn = el('button', 'm-dev-btn m-dev-btn--danger', '重置界面偏好');
  resetBtn.type = 'button';
  resetBtn.addEventListener('click', () => resetPrefs());
  actions.append(copyBtn, resetBtn);
  panel.appendChild(actions);
  panel.appendChild(
    el('div', 'm-dev-credit', 'Android 界面适配参考：XylosK14/DPRecorder-Android（github.com/XylosK14/DPRecorder-Android）'),
  );

  mask.appendChild(panel);
  mask.addEventListener('click', (event) => {
    if (event.target === mask) closePanel();
  });
  document.body.appendChild(mask);
}

function bindUnlockGesture() {
  let taps: number[] = [];
  document.addEventListener(
    'click',
    (event) => {
      const target = event.target as HTMLElement | null;
      if (target?.closest('.m-dev-panel-mask')) return;
      if (event.clientX > 84 || event.clientY > 84) return;
      const now = Date.now();
      taps = taps.filter((t) => now - t < 1200);
      taps.push(now);
      if (taps.length >= 5) {
        taps = [];
        openPanel();
      }
    },
    true,
  );
}

/** 由 `bridge.ts` 调用；重复调用安全 */
export function initDevtools() {
  if (inited) return;
  inited = true;
  if (typeof document === 'undefined' || !document.body) return;
  if (!document.getElementById('dpr-android-dev-css')) {
    const style = el('style');
    style.id = 'dpr-android-dev-css';
    style.textContent = CSS_TEXT;
    document.head.appendChild(style);
  }
  overlay = el('div', 'm-dev-perf');
  perfMain = el('div');
  perfSub = el('div', 'm-dev-perf__sub');
  overlay.append(perfMain, perfSub);
  overlay.style.display = 'none';
  document.body.appendChild(overlay);
  buildPanel();
  bindUnlockGesture();
  applyPrefs();
}
