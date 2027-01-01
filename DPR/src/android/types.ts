export interface ChartEntry {
  path: string;
  name: string;
  charter: string;
  difficulty: string;
  level: string;
  illustrationPath: string | null;
  isZip: boolean;
  format: string;
  composer: string;
  illustrator: string;
  musicPath: string | null;
  offsetSec: number;
  previewStart: number;
  previewEnd: number | null;
  chartFile: string;
  musicFile: string;
  illustrationFile: string;
  diff: string;
  lvl: number;
  formatVersion: number | null;
  lines: number;
  notes: number;
  duration: number;
  infoFile: string;
  warnings: string[];
}

export type FieldTypeName = 'Switch' | 'Number' | 'Text' | 'Color' | 'Time' | 'Options';

export interface FieldDef {
  key: string;
  label: string;
  type: FieldTypeName;
  default: unknown;
  gearAlways: boolean;
  children: FieldDef[];
  options?: string[];
}

export interface SectionDef {
  id: string;
  title: string;
  fields: FieldDef[];
}

export interface ConfigMeta {
  renderSections: SectionDef[];
  chartSections: SectionDef[];
  chartInfoFields: FieldDef[];
}

export interface ExportFormat {
  width: number;
  height: number;
  fps: number;
}

export interface ConfigState {
  values: Record<string, unknown>;
  revision: number;
  packs: Record<string, boolean>;
  skins: Pack[];
  presets: string[];
  exportFormat: ExportFormat;
  exportResolution: string;
  storageGranted: boolean;
  outDir: string;
  chartOutDir?: string;
  videoOutDir?: string;
}

export interface GameSettings {
  musicVolume: number;
  sfxVolume: number;
  offsetMs: number;
  speed: number;
  showJudgeRange: boolean;
  autoplay: boolean;
  judgePreset: number;
  judgeMode: number;
  judgeWindows: string;
  lowResolution: boolean;
  autoTweakOffset: boolean;
  doubleClickToPause: boolean;
  printStderr: boolean;
  printPreviewStats: boolean;
  listExpand: boolean;
  previewFullscreen: boolean;
  showFps: boolean;
  stripWidth: number;
  enablePlayButton: boolean;
  debugEnabled: boolean;
  encoderAvc: string;
  encoderHevc: string;
}

export interface Pack {
  name: string;
  path: string;
  isZip: boolean;
  sizeBytes: number;
  fileCount: number;
  kind: 'skin' | 'effect' | 'unknown';
  kindLabel: string;
  title: string;
  complete: boolean;
  display: string;
  missing: string[];
}

export interface Codecs {
  avc: boolean;
  hevc: boolean;
  mpeg4: boolean;
}

export interface StorageStatus {
  granted: boolean;
  outDir: string;
  chartOutDir?: string;
}

export interface BootstrapData {
  settings: GameSettings;
  configMeta: ConfigMeta;
  configState: ConfigState;
  packs: Pack[];
  codecs: Codecs;
  storage: StorageStatus;
  dataRoot: string;
  outDir: string;
  chartOutDir?: string;
  videoOutDir?: string;
  version: string;
}

export interface ExportTask {
  id: string;
  chart: ChartEntry;
  spec: { width: number; height: number; fps: number; mime: string; quality: number };
  status: 'QUEUED' | 'LOADING' | 'RUNNING' | 'DONE' | 'FAILED' | 'CANCELED';
  frame: number;
  total: number;
  outputUri: string;
  outputDisplay: string;
  error: string;
  warning: string;
  muxing: boolean;
  createdAt: number;
  finishedAt: number;
  enableHitSound: boolean;
}

export interface TasksState {
  tasks: ExportTask[];
  activeId: string | null;
  pendingId: string | null;
  lastId: string | null;
  running: boolean;
  pendingCount: number;
  epoch: number;
  activeTask: ExportTask | null;
}

export interface OutFile {
  name: string;
  path: string;
  displayPath: string;
  isDir: boolean;
  size: number;
  lastModified: number;
}

export interface DraftMedia {
  path: string;
  name: string;
  kind: string;
  folder?: string | null;
}

export interface DraftInfo {
  name: string;
  difficulty: string;
  charter: string;
  composer: string;
}

export interface DraftClip {
  id: string;
  start: number;
  length: number;
}

export interface DraftLane {
  id: string;
  name: string;
  media: DraftMedia | null;
  start: number;
  length: number;
  kind: string;
  text: string;
  clips: DraftClip[];
}

export interface EditorDraft {
  id: string;
  name: string;
  created: number;
  updated: number;
  info: DraftInfo;
  chart: DraftMedia | null;
  music: DraftMedia | null;
  cover: DraftMedia | null;
  media: DraftMedia[];
  folders: unknown[];
  lanes: DraftLane[];
  dir?: string;
}

export interface NetDevice {
  alias: string;
  ip: string;
  port: number;
  protocol: string;
  fingerprint: string;
}

export interface NetReceived {
  name: string;
  path: string;
  displayPath: string;
  size: number;
}

export interface NetState {
  host: string;
  port: string;
  pin: string;
  clusterUrl: string;
  alias: string;
  callbackPort: number;
  devices: NetDevice[];
  received: NetReceived[];
  message: string;
  clusterRunning: boolean;
  clusterStatus: string;
  shareRunning?: boolean;
  sharePort?: number;
  shareToken?: string;
  shareUrls?: string[];
}

export interface PickedPath {
  path: string;
  name: string;
}
