import type { ConfigState } from './types';

/** 与 Kotlin `RenderConfigData.isFieldVisible` 相同的显隐规则。 */
export function fieldVisible(key: string, state: ConfigState | null): boolean {
  if (!state) return true;
  if (key === 'noteOutline') return state.packs['appendant.outline'] === true;
  if (key === 'blockAreaLava') return state.packs['appendant.lava'] === true;
  if (key === 'renderUiMilthm') return state.packs['appendant.milthm'] === true;
  return true;
}

/** 与 Kotlin `RenderConfigData.isFieldEnabled` 相同的联动禁用规则。 */
export function fieldEnabled(key: string, values: Record<string, unknown>): boolean {
  const trail = values.preserveFramebuffer === true;
  const ghost = values.ghostEffect === true;
  const transparent = values.transparentBg === true;
  if (key === 'renderBg' || key === 'backgroundDim' || key === 'bgBlurriness') {
    return !(trail || ghost || transparent);
  }
  if (key === 'antiAliasing') return !(trail || ghost);
  if (key === 'chinese') return values.roman !== true;
  return true;
}

export const WIDE_KEYS = new Set(['fileNameFormat', 'resPackPath', 'watermark']);

export const DEBUG_LINE_FIELDS: [string, string][] = [
  ['id', '判定线序号'],
  ['parent', '父判定线'],
  ['height', '判定线高度'],
  ['ulp', '精度警告'],
  ['z', '层级'],
  ['aui', '界面归属'],
  ['anchor', '锚点'],
  ['kind', '类型'],
  ['rot', '角度'],
];

export const DEBUG_NOTE_FIELDS: [string, string][] = [
  ['line', '判定线序号'],
  ['time', '判定时刻'],
  ['height', '判定线高度'],
  ['base', '高度差'],
  ['angle', '角度'],
  ['speed', '速度'],
  ['above', '所在侧'],
  ['fake', '假按键'],
];

export function parseNumberLike(raw: string): number | string {
  const t = raw.trim();
  if (t === '') return '';
  if (/^[+-]?\d+$/.test(t)) {
    const n = Number(t);
    if (Number.isSafeInteger(n)) return n;
  }
  if (/^[+-]?(\d+\.?\d*|\.\d+)(e[+-]?\d+)?$/i.test(t)) return Number(t);
  return raw;
}
