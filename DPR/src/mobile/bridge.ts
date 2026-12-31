// Android 兼容桥：把桌面版前端使用的 Tauri 命令 / 插件 API 适配到现有 Kotlin DprBridge。
// 桌面端不加载本模块；Android 上必须在挂载 App.vue 之前调用 installAndroidBridge()。
import { invoke as tauriInvoke, setTauriInvokeHandler, getCallback, unregisterCallback } from './tauri-core';
import { emit as tauriEmit, dispatchTauriEvent } from './tauri-event';

import { APPENDANT_FILES } from '../appendant';
import { DEFAULT_APP_CONFIG, DEFAULT_RENDER_CONFIG, type AppConfig, type ChartInfo, type RenderConfig, type Task, type TaskStatus } from '../model';
import { nativeCall, rawCall } from './native';

type AnyRecord = Record<string, any>;

const EDITOR_DRAFT_KEY = 'dpr.android.editorDraftId';
const APP_CONFIG_EXTRA_KEY = 'dpr.android.appConfigExtra';

let installed = false;
let bootPromise: Promise<AnyRecord> | null = null;
let workingConfig: RenderConfig = { ...(DEFAULT_RENDER_CONFIG as RenderConfig) };
let editorDraftId: string | null = null;
let pendingDebug: { path: string; config: RenderConfig } | null = null;

const chartCache = new Map<string, AnyRecord>();
const taskNumById = new Map<string, number>();
const taskIdByNum = new Map<number, string>();
let nextTaskNum = 1;

function basename(path: string): string {
  return (path ?? '').replace(/\\/g, '/').split('/').pop() ?? '';
}

function readJsonLocal<T>(key: string, fallback: T): T {
  try {
    const raw = localStorage.getItem(key);
    if (!raw) return fallback;
    return JSON.parse(raw) as T;
  } catch {
    return fallback;
  }
}

function writeJsonLocal(key: string, value: unknown): void {
  try {
    localStorage.setItem(key, JSON.stringify(value));
  } catch {
    /* ignore */
  }
}

function getBoot(): Promise<AnyRecord> {
  if (!bootPromise) bootPromise = nativeCall<AnyRecord>('bootstrap');
  return bootPromise;
}

// ───────────────────────── 配置规范化 ─────────────────────────

function parseResolution(value: unknown): [number, number] {
  if (Array.isArray(value)) {
    const w = Number(value[0]) || 0;
    const h = Number(value[1]) || 0;
    if (w > 0 && h > 0) return [w, h];
  }
  if (typeof value === 'string') {
    const m = value.match(/(\d+)\s*[xX×*,]\s*(\d+)/);
    if (m) return [Number(m[1]), Number(m[2])];
  }
  const def = DEFAULT_RENDER_CONFIG.resolution;
  return [Number(def?.[0]) || 1920, Number(def?.[1]) || 1080];
}

/** 桌面 RenderConfig -> Kotlin RenderConfigData 接受的扁平键值（分辨率转成 "WxH" 字符串）。 */
function toKotlinConfig(config: AnyRecord | undefined | null): AnyRecord {
  const out: AnyRecord = { ...(config ?? {}) };
  if ('resolution' in out) out.resolution = parseResolution(out.resolution).join('x');
  return out;
}

/** Kotlin / 预设快照 -> 桌面 RenderConfig（按 DEFAULT 的字段类型修正字符串/数字/数组）。 */
function toDesktopConfig(raw: AnyRecord | undefined | null): RenderConfig {
  const base = DEFAULT_RENDER_CONFIG as AnyRecord;
  const out: AnyRecord = {};
  for (const key of Object.keys(base)) {
    const def = base[key];
    const v = raw ? raw[key] : undefined;
    if (v === undefined || v === null) {
      out[key] = Array.isArray(def) ? [...def] : def;
    } else if (key === 'resolution') {
      out[key] = parseResolution(v);
    } else if (Array.isArray(def)) {
      out[key] = Array.isArray(v) ? [...v] : v;
    } else if (typeof def === 'number') {
      const n = Number(v);
      out[key] = Number.isFinite(n) ? n : def;
    } else if (typeof def === 'boolean') {
      out[key] = !!v;
    } else if (typeof def === 'string') {
      out[key] = v == null ? '' : String(v);
    } else {
      out[key] = v;
    }
  }
  return out as RenderConfig;
}

async function applyConfigToKotlin(config: AnyRecord): Promise<RenderConfig> {
  const desktop = toDesktopConfig(config);
  await nativeCall('config.replace', { config: toKotlinConfig(desktop) });
  workingConfig = desktop;
  return desktop;
}

function resolutionSize(config: RenderConfig): { width: number; height: number; fps: number } {
  const [width, height] = parseResolution(config.resolution);
  const fps = Math.max(1, Math.round(Number((config as AnyRecord).fps) || 60));
  return { width, height, fps };
}

/** 桌面 invoke('post_render', { params }) 等命令的参数被包在 args.params 里；统一解包。 */
function commandParams(args: AnyRecord): AnyRecord {
  const nested = args?.params;
  return nested && typeof nested === 'object' && !Array.isArray(nested) ? (nested as AnyRecord) : (args ?? {});
}

// ───────────────────────── 谱面 / 任务映射 ─────────────────────────

async function chartEntry(path: string): Promise<AnyRecord> {
  if (!path) throw new Error('缺少谱面路径');
  const hit = chartCache.get(path);
  if (hit) return hit;
  const isArchive = /\.(pez|pezp|zip)$/i.test(path);
  const entry = isArchive
    ? await nativeCall<AnyRecord>('chart.takePath', { path })
    : await nativeCall<AnyRecord>('chart.byPath', { path });
  if (!entry || typeof entry !== 'object') throw new Error(`无法解析谱面：${path}`);
  chartCache.set(path, entry);
  if (entry.path) chartCache.set(String(entry.path), entry);
  return entry;
}

function mapChart(entry: AnyRecord): ChartInfo {
  const diffRaw = String(entry.diff ?? '').trim();
  const lvl = Number(entry.lvl ?? entry.level ?? 0) || 0;
  const diff = diffRaw || (typeof entry.level === 'string' ? entry.level.trim().split(/\s+/)[0] ?? '' : '');
  const difficulty = String(entry.difficulty ?? '').trim() || [diff, lvl ? `Lv.${lvl}` : ''].filter(Boolean).join(' ');
  const illustration = String(entry.illustrationFile || entry.illustration || basename(String(entry.illustrationPath ?? '')));
  const music = String(entry.musicFile || entry.music || basename(String(entry.musicPath ?? '')));
  const chart = String(entry.chartFile || entry.chart || basename(String(entry.path ?? '')));
  return {
    name: String(entry.name ?? ''),
    difficulty,
    lvl,
    diff,
    charter: String(entry.charter ?? ''),
    composer: String(entry.composer ?? ''),
    illustrator: String(entry.illustrator ?? ''),
    chart,
    format: entry.format ?? null,
    music,
    illustration,
    unlockVideo: String(entry.unlockVideo ?? ''),
    previewStart: Number(entry.previewStart ?? 0) || 0,
    previewEnd: entry.previewEnd == null ? null : Number(entry.previewEnd),
    aspectRatio: Number(entry.aspectRatio ?? 16 / 9) || 16 / 9,
    forceAspectRatio: !!entry.forceAspectRatio,
    backgroundDim: Number(entry.backgroundDim ?? 0) || 0,
    lineLength: Number(entry.lineLength ?? 0) || 0,
    offset: Number(entry.offsetSec ?? entry.offset ?? 0) || 0,
    tip: entry.tip == null ? null : String(entry.tip),
    tags: Array.isArray(entry.tags) ? entry.tags.map(String) : [],
    intro: String(entry.intro ?? ''),
    holdPartialCover: entry.holdPartialCover !== false,
    negativeLengthHold: !!entry.negativeLengthHold,
    noteUniformScale: !!entry.noteUniformScale,
    scoreTotal: Number(entry.scoreTotal ?? 1000000) || 1000000,
    holdParticleIntervalRatio: Number(entry.holdParticleIntervalRatio ?? 1) || 1,
    foldAnimation: entry.foldAnimation !== false,
  };
}

function taskNum(nativeId: string): number {
  let n = taskNumById.get(nativeId);
  if (!n) {
    n = nextTaskNum++;
    taskNumById.set(nativeId, n);
    taskIdByNum.set(n, nativeId);
  }
  return n;
}

function mapTaskStatus(t: AnyRecord, chart: ChartInfo): TaskStatus {
  const raw = String(t.status ?? '').toUpperCase();
  const total = Number(t.total ?? 0) || 0;
  const frame = Number(t.frame ?? 0) || 0;
  const ratio = total > 0 ? Math.max(0, Math.min(1, frame / total)) : 0;
  if (raw === 'QUEUED' || raw === 'PENDING') return { type: 'pending' };
  if (raw === 'LOADING' || raw === 'PREPARING') return { type: 'loading' };
  if (raw === 'RUNNING' || raw === 'RENDERING') {
    if (t.muxing || t.muxingSfx) return { type: 'mixing_sfx', progress: Math.max(0.95, ratio) };
    return {
      type: 'rendering',
      progress: ratio,
      fps: Number(t.spec?.fps ?? workingConfig.fps ?? 60) || 60,
      estimate: 0,
    };
  }
  if (raw === 'DONE' || raw === 'FINISHED') {
    return {
      type: 'done',
      duration: Number(t.chart?.duration ?? chart.previewStart ?? 0) || 0,
      output: String(t.outputDisplay || t.outputUri || ''),
    };
  }
  if (raw === 'FAILED' || raw === 'ERROR') {
    return { type: 'failed', output: String(t.error || t.outputDisplay || '导出失败') };
  }
  if (raw === 'CANCELED' || raw === 'CANCELLED') {
    return { type: 'canceled', output: String(t.outputDisplay || t.outputUri || '') };
  }
  return { type: 'pending' };
}

function mapTask(t: AnyRecord): Task {
  const rawChart = t.chart && typeof t.chart === 'object' ? t.chart : {};
  const info = mapChart(rawChart);
  const id = taskNum(String(t.id ?? ''));
  return {
    id,
    kind: 'render',
    name: info.name || String(t.name ?? ''),
    output: String(t.outputDisplay || t.outputUri || ''),
    path: String(rawChart.path ?? t.path ?? ''),
    info,
    config: { ...workingConfig },
    cover: String(rawChart.illustrationPath ?? ''),
    status: mapTaskStatus(t, info),
  };
}

// ───────────────────────── 预设 ─────────────────────────

async function readPresets(): Promise<Record<string, RenderConfig>> {
  const raw = await nativeCall<Record<string, AnyRecord>>('config.presets');
  const out: Record<string, RenderConfig> = {};
  for (const [name, snapshot] of Object.entries(raw ?? {})) {
    if (name === '默认' || name === 'default') continue;
    out[name] = toDesktopConfig(snapshot);
  }
  return out;
}

function uniquePresetName(base: string, existing: Record<string, unknown>): string {
  const clean = base.trim() || 'imported';
  if (!(clean in existing)) return clean;
  for (let i = 2; i < 1000; i++) {
    const candidate = `${clean} (${i})`;
    if (!(candidate in existing)) return candidate;
  }
  return `${clean}-${Date.now()}`;
}

// ───────────────────────── 编辑器辅助 ─────────────────────────

function setEditorDraftId(id: string | null): void {
  editorDraftId = id;
  try {
    if (id) localStorage.setItem(EDITOR_DRAFT_KEY, id);
    else localStorage.removeItem(EDITOR_DRAFT_KEY);
  } catch {
    /* ignore */
  }
}

function getEditorDraftId(): string | null {
  if (editorDraftId) return editorDraftId;
  try {
    const id = localStorage.getItem(EDITOR_DRAFT_KEY);
    editorDraftId = id || null;
    return editorDraftId;
  } catch {
    return null;
  }
}

function base64ToArrayBuffer(b64: string): ArrayBuffer {
  const bin = atob(b64 || '');
  const bytes = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
  return bytes.buffer;
}

function parseLyricsText(text: string, path: string): Array<{ start: number; end?: number | null; text: string }> {
  const ext = path.slice(path.lastIndexOf('.') + 1).toLowerCase();
  const lines = text.replace(/\r/g, '').split('\n');
  if (ext === 'srt' || ext === 'vtt' || ext === 'ass') {
    const rows: Array<{ start: number; end?: number | null; text: string }> = [];
    const timeRe = /(\d{1,2}):(\d{2}):(\d{2})[.,](\d{1,3})\s*-->\s*(\d{1,2}):(\d{2}):(\d{2})[.,](\d{1,3})/;
    const toSec = (h: string, m: string, s: string, ms: string) =>
      Number(h) * 3600 + Number(m) * 60 + Number(s) + Number(ms.padEnd(3, '0')) / 1000;
    for (let i = 0; i < lines.length; i++) {
      const line = lines[i] ?? '';
      const m = line.match(timeRe);
      if (!m) continue;
      const starts = toSec(m[1] ?? '0', m[2] ?? '0', m[3] ?? '0', m[4] ?? '0');
      const ends = toSec(m[5] ?? '0', m[6] ?? '0', m[7] ?? '0', m[8] ?? '0');
      const textLines: string[] = [];
      for (let j = i + 1; j < lines.length; j++) {
        const next = lines[j] ?? '';
        if (next.trim() === '') break;
        if (timeRe.test(next)) break;
        if (/^\d+$/.test(next.trim()) && j === i + 1) continue;
        textLines.push(next.trim());
      }
      rows.push({ start: starts, end: ends, text: textLines.join('\n') });
    }
    if (rows.length) return rows.sort((a, b) => a.start - b.start);
  }
  const rows: Array<{ start: number; end?: number | null; text: string }> = [];
  const tagRe = /\[(\d{1,2}):(\d{2})(?:[.:](\d{1,3}))?\]/g;
  for (const line of lines) {
    const tags: number[] = [];
    let m: RegExpExecArray | null;
    tagRe.lastIndex = 0;
    while ((m = tagRe.exec(line))) {
      tags.push(Number(m[1]) * 60 + Number(m[2]) + Number((m[3] ?? '0').padEnd(3, '0')) / 1000);
    }
    const content = line.replace(tagRe, '').trim();
    if (!tags.length || !content) continue;
    for (const start of tags) rows.push({ start, text: content });
  }
  rows.sort((a, b) => a.start - b.start);
  return rows;
}

async function importEditorPaths(draftId: string, paths: string[]): Promise<AnyRecord[]> {
  const list = paths.filter((p) => !!p);
  if (!list.length) return [];
  const res = await nativeCall<AnyRecord[]>('editor.importPaths', { draftId, paths: list });
  return Array.isArray(res) ? res : [];
}


function mapNetState(raw: AnyRecord, root: string): AnyRecord {
  const received = Array.isArray(raw?.received) ? (raw.received as AnyRecord[]) : [];
  const now = Date.now();
  return {
    running: Number(raw?.callbackPort ?? 0) > 0,
    config: {
      alias: String(raw?.alias ?? 'DPRecorder-Next Android'),
      port: Number(raw?.port ?? 1016) || 1016,
      autoRender: false,
      autoSendBack: false,
      outputDir: `${root}/video`,
      inboxDir: '',
      pin: String(raw?.pin ?? ''),
    },
    fingerprint: '',
    deviceModel: 'Android',
    addresses: [],
    port: Number(raw?.callbackPort ?? 0) || 0,
    tasks: received.map((f, i) => ({
      id: `recv-${i}-${f.name ?? ''}`,
      fileName: String(f.name ?? ''),
      chartPath: String(f.path ?? ''),
      deviceAlias: '电脑端',
      deviceIp: '',
      status: 'done',
      progress: 1,
      message: '',
      output: String(f.path ?? ''),
      size: Number(f.size ?? 0) || 0,
      received: Number(f.size ?? 0) || 0,
      sentBack: false,
      sendBackMessage: '',
      createdAt: now,
      updatedAt: now,
    })),
    error: '',
    inboxDir: '',
    resolvedOutputDir: `${root}/video`,
  };
}

function mapClusterState(raw: AnyRecord, root: string): AnyRecord {
  return {
    masterRunning: false,
    workerRunning: !!raw?.running,
    config: { name: 'Android', port: 1017, outputDir: `${root}/video` },
    port: 0,
    addresses: [],
    resolvedOutputDir: `${root}/video`,
    tasks: [],
    workers: [],
    masterUrl: '',
    workerName: 'Android',
    workerId: '',
    workerTask: null,
    workerProgress: Number(raw?.progress ?? 0) || 0,
    workerMessage: String(raw?.status ?? ''),
    error: '',
  };
}

// ───────────────────────── 桌面命令分发 ─────────────────────────

async function handleDesktopCommand(cmd: string, args: AnyRecord): Promise<unknown> {
  const boot = await getBoot();
  const root = String(boot.dataRoot ?? '');
  const chartDir = String(boot.chartOutDir ?? `${root}/chart`);
  const videoDir = String(boot.videoOutDir ?? `${root}/video`);
  const chartAbs = `${root}/chart`;

  switch (cmd) {
    // ---- 应用 / 环境 ----
    case 'check_update':
      return null;
    case 'check_ffmpeg':
    case 'check_ffmpeg_filter':
      return true;
    case 'get_ffmpeg_path':
      return '';
    case 'download_ffmpeg':
      throw new Error('Android 版使用系统编码器导出，不需要下载 FFmpeg');
    case 'cancel_ffmpeg_download':
      return null;
    case 'exit_program':
      await nativeCall('app.exit');
      return null;
    case 'get_app_dir':
      return root;
    case 'get_output_dir_path':
      return videoDir;
    case 'get_temp_dir_path':
      return `${root}/tmp`;
    case 'get_log_dir_path':
      return `${root}/logs`;
    case 'get_respack_dir_path':
      return `${root}/respack`;
    case 'get_appendant_dir_path':
      return `${root}/appendant`;
    case 'get_presets_path':
      return `${root}/config/presets.toml`;
    case 'get_dpe_berry_dir_path':
    case 'get_dpe_malody_dir_path':
    case 'get_dpe_modify_dir_path':
    case 'get_dpe_output_dir_path':
    case 'get_dpe_pjsk_dir_path':
    case 'get_dpe_riztime_dir_path':
    case 'get_dpe_score_dir_path':
    case 'get_noise_player_dir_path':
      return chartAbs;
    case 'get_rpe_dir_path':
      return '';
    case 'check_rpe_dir':
      return false;
    case 'get_rpe_charts':
      return [];
    case 'set_rpe_dir':
    case 'unset_rpe_dir':
      return null;
    case 'open_external':
      await nativeCall('app.openUrl', { url: String(args.url ?? '') });
      return null;
    case 'open_dir':
    case 'open_app_folder':
    case 'open_output_folder':
    case 'open_log_folder':
    case 'open_respack_folder':
    case 'open_appendant_folder':
      await nativeCall('app.openOutputDir');
      return null;
    case 'reveal_in_dir': {
      const path = String(args.path ?? '');
      if (path) {
        try {
          await nativeCall('tasks.openOutput', { uri: path });
          return null;
        } catch {
          /* fall through */
        }
      }
      await nativeCall('app.openOutputDir');
      return null;
    }
    case 'open_default_apps_settings':
      return null;

    // ---- 配置 ----
    case 'read_config': {
      const extra = readJsonLocal<AnyRecord>(APP_CONFIG_EXTRA_KEY, {});
      const s = (boot.settings ?? {}) as AnyRecord;
      const cfg: AppConfig = {
        ...DEFAULT_APP_CONFIG,
        outputDir: videoDir,
        tempDir: `${root}/tmp`,
        rpeDir: null,
        ffmpegPath: null,
        showDetailedLog: extra.showDetailedLog ?? DEFAULT_APP_CONFIG.showDetailedLog,
        highPerformance: extra.highPerformance ?? DEFAULT_APP_CONFIG.highPerformance,
        printStderr: !!s.printStderr,
        printPreviewStats: !!s.printPreviewStats,
        enablePlayButton: !!s.enablePlayButton,
        previewFullscreen: !!s.previewFullscreen,
        encoderAvc: s.encoderAvc || 'MediaCodec',
        encoderHevc: s.encoderHevc || 'MediaCodec',
      };
      return cfg;
    }
    case 'save_config': {
      const cfg = (args.config ?? {}) as AnyRecord;
      const extra = {
        showDetailedLog: (cfg as AnyRecord).showDetailedLog ?? true,
        highPerformance: !!(cfg as AnyRecord).highPerformance,
      };
      writeJsonLocal(APP_CONFIG_EXTRA_KEY, extra);
      const s = (boot.settings ?? {}) as AnyRecord;
      const settings = {
        ...s,
        printStderr: !!(cfg as AnyRecord).printStderr,
        printPreviewStats: !!(cfg as AnyRecord).printPreviewStats,
        enablePlayButton: !!(cfg as AnyRecord).enablePlayButton,
        previewFullscreen: !!(cfg as AnyRecord).previewFullscreen,
        encoderAvc: String((cfg as AnyRecord).encoderAvc ?? s.encoderAvc ?? ''),
        encoderHevc: String((cfg as AnyRecord).encoderHevc ?? s.encoderHevc ?? ''),
      };
      await nativeCall('settings.save', { settings });
      boot.settings = settings;
      return null;
    }
    case 'get_encoder': {
      const codecs = (boot.codecs ?? {}) as AnyRecord;
      if (args.hevc ? codecs.hevc : codecs.avc) return 'MediaCodec';
      return null;
    }
    case 'test_encoder':
      return true;
    case 'test_output_dir':
      return true;
    case 'get_diagnostics':
      return JSON.stringify(
        {
          platform: 'android',
          version: boot.version ?? '',
          dataRoot: root,
          chartOutDir: chartDir,
          videoOutDir: videoDir,
          packs: Array.isArray(boot.packs) ? boot.packs.length : 0,
        },
        null,
        2,
      );
    case 'write_diagnostics_report':
      return `${root}/logs/diagnostics.txt`;
    case 'export_log':
    case 'export_feedback_bundle':
      return null;

    // ---- 预设 ----
    case 'get_presets':
      return await readPresets();
    case 'add_preset': {
      const name = String(args.name ?? '').trim();
      if (!name) throw new Error('预设名不能为空');
      const config = toDesktopConfig(args.config);
      const state = await nativeCall<AnyRecord>('config.state');
      const previous = state?.values ?? {};
      await nativeCall('config.replace', { config: toKotlinConfig(config) });
      const res = await nativeCall<AnyRecord>('config.savePreset', { name });
      await nativeCall('config.replace', { config: previous });
      if (res && res.ok === false) throw new Error('保存预设失败');
      return null;
    }
    case 'remove_preset': {
      const res = await nativeCall<AnyRecord>('config.deletePreset', { name: String(args.name ?? '') });
      if (res && res.ok === false) throw new Error('删除预设失败');
      return null;
    }
    case 'export_preset': {
      const name = String(args.name ?? '');
      let cfg: RenderConfig;
      let exportName = name;
      if (!name || name === 'default' || name === '默认') {
        cfg = toDesktopConfig(DEFAULT_RENDER_CONFIG);
        exportName = 'default';
      } else {
        const presets = await readPresets();
        const found = presets[name];
        if (!found) throw new Error(`预设不存在：${name}`);
        cfg = found;
      }
      return JSON.stringify({ format: 'dpr-preset', version: 1, name: exportName, config: cfg }, null, 2);
    }
    case 'import_preset': {
      let parsed: AnyRecord;
      try {
        parsed = JSON.parse(String(args.json ?? ''));
      } catch {
        throw new Error('预设 JSON 格式不正确');
      }
      const rawCfg = parsed?.config && typeof parsed.config === 'object' ? parsed.config : parsed;
      const cfg = toDesktopConfig(rawCfg);
      const presets = await readPresets();
      const baseName = String(parsed?.name ?? 'imported').trim() || 'imported';
      const name = uniquePresetName(baseName === 'default' ? 'imported' : baseName, presets);
      const state = await nativeCall<AnyRecord>('config.state');
      const previous = state?.values ?? {};
      await nativeCall('config.replace', { config: toKotlinConfig(cfg) });
      await nativeCall('config.savePreset', { name });
      await nativeCall('config.replace', { config: previous });
      return name;
    }

    // ---- 资源包 ----
    case 'get_respacks': {
      const packs = Array.isArray(boot.packs) ? (boot.packs as AnyRecord[]) : [];
      return packs.map((p) => ({
        name: String(p.title || p.name || ''),
        path: String(p.path || ''),
        present: !!p.complete,
        keys: true,
        missing: Array.isArray(p.missing) ? p.missing : [],
        noise: true,
      }));
    }
    case 'get_appendants': {
      const dir = `${root}/appendant`;
      const packs = Array.isArray(boot.packs) ? (boot.packs as AnyRecord[]) : [];
      const items = APPENDANT_FILES.map((file) => {
        const base = file.replace(/\.zip$/i, '');
        const found = packs.find((p) => {
          const pname = String(p.name ?? '');
          const ppath = String(p.path ?? '');
          return (
            pname === base ||
            pname === file ||
            basename(ppath) === file ||
            pname.replace(/\.zip$/i, '') === base
          );
        });
        return {
          file,
          path: found ? String(found.path ?? `${dir}/${file}`) : `${dir}/${file}`,
          dir: found && found.path ? String(found.path).replace(/[\\/][^\\/]*$/, '') : dir,
          found: !!found,
          present: !!found?.complete,
          missing: found && Array.isArray(found.missing) ? found.missing : [file],
        };
      });
      return { dir, items };
    }

    // ---- 谱面 ----
    case 'parse_chart': {
      const entry = await chartEntry(String(args.path ?? ''));
      return mapChart(entry);
    }
    case 'count_notes': {
      const p = commandParams(args);
      const entry = await chartEntry(String(p.path ?? ''));
      return Number(entry.notes ?? entry.noteCount ?? 0) || 0;
    }
    case 'check_chart': {
      const p = commandParams(args);
      const entry = await chartEntry(String(p.path ?? p.chart ?? ''));
      const [width, height] = parseResolution(p.config?.resolution ?? workingConfig.resolution);
      const fps = Math.max(1, Math.round(Number(p.config?.fps ?? workingConfig.fps) || 60));
      return {
        ok: true,
        issues: [],
        duration: Number(entry.duration ?? 0) || 0,
        frames: Math.round((Number(entry.duration ?? 0) || 0) * fps),
        width,
        height,
        fps,
      };
    }
    case 'read_chart_config':
    case 'read_chart_config_engine':
      return null;
    case 'read_info': {
      try {
        const entry = await chartEntry(String(args.path ?? ''));
        return mapChart(entry);
      } catch {
        return null;
      }
    }
    case 'save_info':
      return null;
    case 'chart_animation_defaults':
      return {};
    case 'save_chart_animation':
      return null;
    case 'read_chart_asset': {
      const res = await nativeCall<{ base64?: string }>('chart.asset', {
        path: String(args.path ?? ''),
        name: String(args.name ?? ''),
      });
      return base64ToArrayBuffer(res?.base64 ?? '');
    }

    // ---- 渲染 / 预览 / 导出 ----
    case 'preview_chart':
    case 'preview_play': {
      const p = commandParams(args);
      const cfg = await applyConfigToKotlin(p.config ?? workingConfig);
      const entry = await chartEntry(String(p.path ?? ''));
      await nativeCall('play.start', {
        chart: entry,
        preview: cmd === 'preview_chart',
        config: toKotlinConfig(cfg),
      });
      return null;
    }
    case 'preview_tweakoffset':
      return null;
    case 'post_render': {
      const p = commandParams(args);
      const cfg = await applyConfigToKotlin(p.config ?? workingConfig);
      const entry = await chartEntry(String(p.path ?? ''));
      const { width, height, fps } = resolutionSize(cfg);
      await nativeCall('export.enqueue', { chart: entry, width, height, fps });
      return null;
    }
    case 'export_frames':
    case 'export_frame':
      throw new Error('Android 版暂不支持逐帧导出');
    case 'get_tasks': {
      const state = await nativeCall<AnyRecord>('tasks.state');
      const list = Array.isArray(state?.tasks) ? (state.tasks as AnyRecord[]) : [];
      return list.map(mapTask);
    }
    case 'cancel_task': {
      const nativeId = taskIdByNum.get(Number(args.id));
      if (!nativeId) return null;
      await nativeCall('tasks.cancel', { id: nativeId });
      return null;
    }
    case 'remove_task': {
      const nativeId = taskIdByNum.get(Number(args.id));
      if (!nativeId) return null;
      await nativeCall('tasks.remove', { id: nativeId, deleteOutput: false });
      return null;
    }
    case 'clear_tasks':
      await nativeCall('tasks.clearFinished');
      return null;
    case 'pause_task':
    case 'resume_task':
    case 'move_task':
      return null;

    // ---- 编辑器 ----
    case 'list_editor_drafts': {
      const list = await nativeCall<AnyRecord[]>('editor.list');
      return (Array.isArray(list) ? list : []).map((it) => it?.draft ?? it).filter(Boolean);
    }
    case 'create_editor_draft': {
      const draft = await nativeCall<AnyRecord>('editor.create', {});
      if (draft?.id) setEditorDraftId(String(draft.id));
      return draft;
    }
    case 'load_editor_draft': {
      const id = String(args.id ?? '');
      const res = await nativeCall<AnyRecord>('editor.load', { id });
      const draft = res?.draft ?? res;
      if (draft?.id) setEditorDraftId(String(draft.id));
      return draft;
    }
    case 'save_editor_draft': {
      const res = await nativeCall<AnyRecord>('editor.save', { draft: args.draft });
      const draft = res?.draft ?? res;
      if (draft?.id) setEditorDraftId(String(draft.id));
      return draft;
    }
    case 'delete_editor_draft': {
      const id = String(args.id ?? '');
      await nativeCall('editor.delete', { id });
      if (getEditorDraftId() === id) setEditorDraftId(null);
      return null;
    }
    case 'set_editor_draft':
      setEditorDraftId(args.id ? String(args.id) : null);
      return null;
    case 'editor_context':
      return getEditorDraftId();
    case 'open_editor_window': {
      if (args.draft) {
        setEditorDraftId(String(args.draft));
        return null;
      }
      if (args.path) {
        const created = await nativeCall<AnyRecord>('editor.create', {});
        const id = String(created?.id ?? '');
        if (!id) throw new Error('创建草稿失败');
        setEditorDraftId(id);
        const imported = await importEditorPaths(id, [String(args.path)]);
        const loadedRes = await nativeCall<AnyRecord>('editor.load', { id });
        const draft = loadedRes?.draft ?? loadedRes;
        if (draft) {
          const items = imported.map((x) => x.media).filter(Boolean) as AnyRecord[];
          const library = [...(Array.isArray(draft.media) ? draft.media : [])];
          for (const m of items) if (!library.some((x) => x.kind === m.kind && x.path === m.path)) library.push(m);
          const chart = items.find((m) => m.kind === 'chart') ?? draft.chart ?? null;
          const music = items.find((m) => m.kind === 'music') ?? draft.music ?? null;
          const cover = items.find((m) => m.kind === 'cover') ?? draft.cover ?? null;
          const saved = await nativeCall<AnyRecord>('editor.save', {
            draft: { ...draft, name: draft.name || basename(String(args.path)), media: library, chart, music, cover },
          });
          const next = saved?.draft ?? saved;
          if (next?.id) setEditorDraftId(String(next.id));
        }
        return null;
      }
      return null;
    }
    case 'import_editor_media': {
      let id = getEditorDraftId();
      if (!id) {
        const created = await nativeCall<AnyRecord>('editor.create', {});
        id = String(created?.id ?? '');
        if (id) setEditorDraftId(id);
      }
      if (!id) throw new Error('当前没有打开的草稿');
      return await importEditorPaths(id, Array.isArray(args.paths) ? args.paths.map(String) : []);
    }
    case 'import_editor_media_dir':
      throw new Error('安卓不支持选择文件夹，请选择其中的文件');
    case 'export_editor_draft': {
      const saved = await nativeCall<AnyRecord>('editor.save', {
        draft: { ...(args.draft as AnyRecord), ...(Array.isArray(args.blockAreas) ? {} : {}) },
      });
      const draft = saved?.draft ?? saved;
      const id = String(draft?.id ?? args.draft?.id ?? '');
      if (!id) throw new Error('草稿保存失败');
      const res = await nativeCall<AnyRecord>('editor.export', { id });
      return String(res?.path ?? '');
    }
    case 'open_editor_drafts_folder':
      await nativeCall('app.openOutputDir');
      return null;
    case 'parse_editor_lyrics': {
      const path = String(args.path ?? '');
      const text = await nativeCall<string>('file.text', { path });
      return parseLyricsText(text, path);
    }
    case 'read_editor_media': {
      const res = await nativeCall<{ base64?: string }>('file.bytes', { path: String(args.path ?? '') });
      return base64ToArrayBuffer(res?.base64 ?? '');
    }
    case 'list_editor_chart_files': {
      const res = await nativeCall<string[]>('files.tree', { path: String(args.path ?? '') });
      return Array.isArray(res) ? res : [];
    }
    case 'read_editor_chart_file': {
      const res = await nativeCall<{ base64?: string }>('chart.asset', {
        path: String(args.path ?? ''),
        name: String(args.name ?? ''),
      });
      return base64ToArrayBuffer(res?.base64 ?? '');
    }
    case 'missing_editor_media': {
      const paths = Array.isArray(args.paths) ? args.paths.map(String) : [];
      return await nativeCall<string[]>('files.missing', { paths });
    }
    case 'stage_chart_to_editor':
      return String(args.path ?? '');
    case 'list_editor_charts': {
      // Android 上的谱面收藏列表沿用编辑草稿 / 最近导入，不在磁盘另建目录
      return [];
    }
    case 'read_editor_chart_file_by_name':
      return null;

    // ---- 调试图（DebugWindow） ----
    case 'open_debug_window': {
      pendingDebug = {
        path: String(args.path ?? ''),
        config: toDesktopConfig(args.config ?? workingConfig),
      };
      return null;
    }
    case 'debug_context':
      return pendingDebug ? { path: pendingDebug.path, config: pendingDebug.config } : null;
    case 'debug_chart_files': {
      const entry = await chartEntry(String(args.path ?? pendingDebug?.path ?? ''));
      const info = mapChart(entry);
      return {
        chart: info.chart,
        music: info.music,
        illustration: info.illustration,
        name: info.name,
        level: info.difficulty,
        charter: info.charter,
        composer: info.composer,
      };
    }
    case 'debug_preview_config': {
      const cfg = toDesktopConfig(args.config ?? workingConfig);
      await nativeCall('config.replace', { config: toKotlinConfig(cfg) });
      const engine = await nativeCall<string>('config.engine', {
        chartPath: args.path ? String(args.path) : '',
        forExport: false,
      });
      return { config: String(engine ?? ''), render: {}, packs: [] };
    }
    case 'debug_appendant_file':
      throw new Error('Android 调试图暂不加载附带资源包');
    case 'default_skin_pack':
      return null;

    // ---- DPE 工具 ----
    case 'dpe_berry_probe':
      return await nativeCall('tools.package.probe', { kind: 'berry', path: String(args.path ?? '') });
    case 'dpe_pjsk_probe':
      return await nativeCall('tools.package.probe', { kind: 'pjsk', path: String(args.path ?? '') });
    case 'dpe_berry_convert':
    case 'dpe_pjsk_convert': {
      const kind = cmd === 'dpe_berry_convert' ? 'berry' : 'pjsk';
      const opts = (args.options ?? {}) as AnyRecord;
      const res = await nativeCall<AnyRecord>('tools.package.convert', {
        kind,
        path: String(args.path ?? ''),
        chart: Number(args.chart ?? 0),
        lineY: args.lineY ?? opts.lineY ?? opts.line_y ?? 0.12,
        speed: args.speed ?? opts.speed ?? 2.7,
        width: args.width ?? opts.width ?? 1.0,
      });
      return res?.result ?? res;
    }
    case 'dpe_malody_probe':
      return await nativeCall('tools.malody.probe', { path: String(args.path ?? '') });
    case 'dpe_malody_convert': {
      const opts = (args.options ?? {}) as AnyRecord;
      const res = await nativeCall<AnyRecord>('tools.malody.convert', {
        path: String(args.path ?? ''),
        chart: Number(args.chart ?? 0),
        lineY: args.lineY ?? opts.lineY ?? opts.line_y ?? 0.12,
        gap: args.gap ?? opts.gap ?? 0.18,
        speed: args.speed ?? opts.speed ?? 2.7,
        width: args.width ?? opts.width ?? 1.0,
      });
      return res?.result ?? res;
    }
    case 'dpe_rizline_probe':
      return null;
    case 'dpe_rizline_convert':
      throw new Error('Android 版暂不支持 Rizline 单独转谱');
    case 'dpe_riztime_import':
      return await nativeCall('tools.riztime.probe', { path: String(args.path ?? '') });
    case 'dpe_riztime_merge': {
      const opts = (args.options ?? {}) as AnyRecord;
      const res = await nativeCall<AnyRecord>('tools.riztime.merge', {
        rizlinePath: String(args.rizlinePath ?? ''),
        phigrosPath: String(args.phigrosPath ?? ''),
        offset: Number(opts.offset ?? 0),
        nonRiztimeBg: !!opts.nonRiztimeBg,
        noteOutline: !!opts.noteOutline,
      });
      return res?.result ?? res;
    }
    case 'dpe_preview': {
      const cfg = await applyConfigToKotlin(workingConfig);
      const entry = await chartEntry(String(args.path ?? ''));
      await nativeCall('play.start', { chart: entry, preview: true, config: toKotlinConfig(cfg) });
      return null;
    }
    case 'dpe_compare_charts':
    case 'dpe_merge_charts':
    case 'dpe_generate_modified':
      throw new Error('Android 版暂不支持谱面融合 / 对比生成');
    case 'dpe_compare_outputs': {
      const dir = String(args.dir ?? chartAbs);
      return await nativeCall('files.dirs', { dir });
    }
    case 'score_calc_probe':
      return await nativeCall('tools.score.probe', { path: String(args.path ?? '') });
    case 'score_calc_plan':
      return await nativeCall('tools.score.plan', {
        path: String(args.path ?? ''),
        total: Number(args.scoreTotal ?? 1000000),
        target: Number(args.targetScore ?? args.scoreTotal ?? 1000000),
        limit: Number(args.limit ?? 8),
      });
    case 'score_calc_write': {
      const opt = (args.option ?? {}) as AnyRecord;
      const counts = (opt.counts ?? {}) as AnyRecord;
      const res = await nativeCall<AnyRecord>('tools.score.write', {
        source: String(args.source ?? ''),
        name: String(opt.name ?? ''),
        noteCount: Number(opt.noteCount ?? 0),
        perfect: Number(counts.perfect ?? 0),
        good: Number(counts.good ?? 0),
        bad: Number(counts.bad ?? 0),
        miss: Number(counts.miss ?? 0),
        maxCombo: Number(opt.maxCombo ?? 0),
        notesJson: JSON.stringify(opt.notes ?? []),
        scoreTotal: Number(args.scoreTotal ?? 1000000),
        targetScore: Number(args.targetScore ?? 1000000),
      });
      return String(res?.path ?? '');
    }
    case 'noise_player_probe': {
      const res = await nativeCall<AnyRecord>('tools.noise.probe', { path: String(args.path ?? '') });
      return res?.result ?? res;
    }
    case 'noise_player_convert': {
      const p = (args.params ?? {}) as AnyRecord;
      const res = await nativeCall<AnyRecord>('tools.noise.convert', {
        video: String(p.video ?? ''),
        cols: Number(p.cols ?? 0),
        rate: Number(p.rate ?? 0),
        start: Number(p.start ?? 0),
        end: Number(p.end ?? 0),
        tolerance: Number(p.tolerance ?? 0),
        keepAudio: !!p.keepAudio,
        aspect: p.aspect ?? '',
        name: String(p.name ?? ''),
      });
      return res?.result ?? res;
    }
    case 'noise_player_progress':
      return await nativeCall('tools.noise.progress');
    case 'noise_player_outputs': {
      const res = await nativeCall<AnyRecord[]>('files.list', { dir: String(args.dir ?? chartAbs), ext: 'pez' });
      return Array.isArray(res) ? res : [];
    }
    case 'noise_player_reveal':
      await nativeCall('app.openOutputDir');
      return null;


    // ---- 设置页 PEZ 关联 / RPE ----
    case 'set_pez_default':
      return 'blocked';
    case 'export_pez':
      throw new Error('Android 版请在编辑器里导出谱面');
    case 'delete_autosave':
      return null;

    // ---- 网上渲染 / 集群 ----
    case 'netrender_state': {
      const raw = await nativeCall<AnyRecord>('net.state');
      return mapNetState(raw, root);
    }
    case 'netrender_start': {
      const raw = await nativeCall<AnyRecord>('net.startServer');
      return mapNetState(raw, root);
    }
    case 'netrender_stop': {
      const raw = await nativeCall<AnyRecord>('net.stopServer');
      return mapNetState(raw, root);
    }
    case 'netrender_set_config': {
      const cfg = (args.config ?? {}) as AnyRecord;
      const raw = await nativeCall<AnyRecord>('net.configure', {
        host: cfg.host ?? '',
        port: String(cfg.port ?? 1016),
        pin: String(cfg.pin ?? ''),
        clusterUrl: cfg.clusterUrl ?? '',
      });
      return mapNetState(raw, root);
    }
    case 'netrender_clear_tasks':
    case 'netrender_remove_task':
    case 'netrender_send_back_task':
    case 'netrender_render_task': {
      const raw = await nativeCall<AnyRecord>('net.state');
      return mapNetState(raw, root);
    }
    case 'cluster_state':
      return mapClusterState(await nativeCall<AnyRecord>('cluster.state'), root);
    case 'cluster_start_worker': {
      const raw = await nativeCall<AnyRecord>('cluster.start', {
        url: String(args.masterUrl ?? ''),
        name: String(args.name ?? ''),
      });
      return mapClusterState(raw, root);
    }
    case 'cluster_stop_worker':
      return mapClusterState(await nativeCall<AnyRecord>('cluster.stop'), root);
    case 'cluster_start_master':
    case 'cluster_stop_master':
    case 'cluster_add_task':
    case 'cluster_remove_task':
    case 'cluster_clear_tasks':
      return mapClusterState(await nativeCall<AnyRecord>('cluster.state'), root);

    // ---- 文件 / 输出 ----
    case 'delete_file':
    case 'delete_path':
      await nativeCall('outputs.delete', { path: String(args.path ?? '') });
      return null;
    case 'get_respacks_dummy':
      return null;

    default:
      throw new Error(`Android 版暂不支持该桌面命令：${cmd}`);
  }
}

// ───────────────────────── 插件 / Tauri API 兼容 ─────────────────────────

const localListeners = new Map<number, { event: string; handlerId: number }>();
let nextLocalEventId = 1;

function dispatchLocalEvent(event: string, payload: unknown): void {
  dispatchTauriEvent(event, payload);
  for (const [eventId, info] of [...localListeners.entries()]) {
    if (info.event !== event) continue;
    const cb = getCallback(info.handlerId);
    if (!cb) continue;
    try {
      cb({ event, id: eventId, payload });
    } catch (e) {
      console.warn('[android-bridge] event handler error', event, e);
    }
  }
}

async function handlePluginCommand(cmd: string, args: AnyRecord): Promise<unknown> {
  switch (cmd) {
    // ---- 事件总线（纯本地） ----
    case 'plugin:event|listen': {
      const event = String(args.event ?? '');
      const handlerId = Number(args.handler ?? 0);
      const eventId = nextLocalEventId++;
      localListeners.set(eventId, { event, handlerId });
      return eventId;
    }
    case 'plugin:event|unlisten': {
      const eventId = Number(args.eventId ?? args.id ?? 0);
      const info = localListeners.get(eventId);
      if (info) {
        localListeners.delete(eventId);
        unregisterCallback(info.handlerId);
      }
      return null;
    }
    case 'plugin:event|emit':
    case 'plugin:event|emit_to': {
      dispatchLocalEvent(String(args.event ?? ''), args.payload);
      return null;
    }

    // ---- 应用 / 窗口 ----
    case 'plugin:app|version':
      return String((await getBoot()).version ?? '1.4.7-android');
    case 'plugin:os|platform':
      return 'android';
    case 'plugin:window|close':
      await nativeCall('app.exit');
      return null;
    case 'plugin:window|is_maximized':
    case 'plugin:window|is_minimized':
    case 'plugin:window|is_fullscreen':
    case 'plugin:window|is_focused':
      return false;
    case 'plugin:window|minimize':
    case 'plugin:window|maximize':
    case 'plugin:window|unmaximize':
    case 'plugin:window|toggle_maximize':
    case 'plugin:window|set_fullscreen':
    case 'plugin:window|start_dragging':
    case 'plugin:window|set_progress_bar':
    case 'plugin:window|set_title':
    case 'plugin:window|show':
    case 'plugin:window|hide':
    case 'plugin:window|set_focus':
      return null;

    // ---- 对话框 ----
    case 'plugin:dialog|open': {
      const options = (args.options ?? args ?? {}) as AnyRecord;
      if (options.directory) {
        const boot = await getBoot();
        const dir = `${String(boot.dataRoot ?? '')}/chart`;
        return options.multiple ? [dir] : dir;
      }
      const paths = await nativeCall<string[]>('pick.files', {
        multiple: !!options.multiple,
        mime: '*/*',
      });
      if (options.multiple) return Array.isArray(paths) ? paths : [];
      return Array.isArray(paths) && paths.length ? paths[0] : null;
    }
    case 'plugin:dialog|save':
      return null;
    case 'plugin:dialog|message':
      return true;
    case 'plugin:dialog|ask':
    case 'plugin:dialog|confirm':
      return true;
    case 'plugin:dialog|open_url':
      return null;

    // ---- 外部打开 ----
    case 'plugin:opener|open_url':
    case 'plugin:opener|open_url_with':
    case 'plugin:shell|open': {
      const url = String(args.url ?? args.path ?? '');
      if (url) await nativeCall('app.openUrl', { url });
      return null;
    }
    case 'plugin:opener|open_path': {
      const path = String(args.path ?? '');
      if (path) {
        try {
          await nativeCall('tasks.openOutput', { uri: path });
        } catch {
          await nativeCall('app.openOutputDir');
        }
      }
      return null;
    }
    case 'plugin:opener|reveal_item_in_dir': {
      const path = String(args.path ?? '');
      if (path) {
        try {
          await nativeCall('tasks.openOutput', { uri: path });
        } catch {
          await nativeCall('app.openOutputDir');
        }
      }
      return null;
    }
    case 'plugin:http|fetch': {
      const url = String(args.url ?? '');
      if (!url) throw new Error('HTTP 请求缺少地址');
      const res = await fetch(url, { method: String(args.method ?? 'GET') });
      return { status: res.status, url: res.url };
    }

    default:
      throw new Error(`Android 版暂不支持该插件命令：${cmd}`);
  }
}

export function installAndroidBridge(): void {
  if (installed) return;
  installed = true;

  // Android 构建时 `@tauri-apps/api/core` 已被 Vite 重定向到 tauri-core.ts；
  // 这里注册真正的命令分发。不要写 `window.__TAURI_INTERNALS__.invoke`：
  // Tauri 注入的属性在 Android WebView 上是只读的，赋值会静默失效/抛错。
  setTauriInvokeHandler(async (cmd: string, args?: AnyRecord) => {
    const payload = (args ?? {}) as AnyRecord;
    if (typeof cmd === 'string' && cmd.startsWith('plugin:')) {
      return await handlePluginCommand(cmd, payload);
    }
    return await handleDesktopCommand(cmd, payload);
  });

  // 兜底：若有代码仍直接调用原生 event 插件，避免访问未定义的内部对象。
  const w = window as unknown as AnyRecord;
  try {
    if (!w.__TAURI_EVENT_PLUGIN_INTERNALS__) {
      w.__TAURI_EVENT_PLUGIN_INTERNALS__ = {
        unregisterListener: () => {},
        registerListener: () => {},
        listeners: {},
      };
    }
  } catch {
    /* ignore */
  }
}

// 供调试或扩展使用的小工具
export function emitAndroidEvent(event: string, payload?: unknown): void {
  dispatchLocalEvent(event, payload);
}

export function getWorkingConfig(): RenderConfig {
  return workingConfig;
}

export { tauriInvoke, tauriEmit, rawCall };
