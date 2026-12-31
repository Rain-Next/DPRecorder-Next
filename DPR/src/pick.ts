// Android 端点击导入：直接调用 Kotlin 桥的系统文件选择器。
// Kotlin `pick.chart` 会负责解包 / 复制谱面并返回 ChartEntry，`pick.files` 把选中的通用文件复制到缓存目录后返回真实路径。
import { nativeCall } from './mobile/native';
import { toastError } from './common';

/** 选择器是否正开着（防连点叠窗） */
let picking = false;

/**
 * 弹系统文件选择器并把选中的谱面变成可用的本地绝对路径。
 * 取消选择时返回 `null`。Kotlin 侧会解包 .pez/.zip 并返回摊开后的谱面目录/文件路径。
 */
export async function pickChartPath(): Promise<string | null> {
  if (picking) return null;
  picking = true;
  try {
    const entry = await nativeCall<{ path?: string } | null>('pick.chart');
    return entry && typeof entry.path === 'string' && entry.path ? entry.path : null;
  } catch (e) {
    toastError(e);
    return null;
  } finally {
    picking = false;
  }
}

/** 选文件夹：Android 的系统选择器不支持选目录，提示用户直接选谱面文件或压缩包。 */
export async function pickChartFolder(): Promise<string | null> {
  toastError(new Error('安卓不支持选择文件夹，请选择谱面文件或压缩包（.pez / .zip）'));
  return null;
}

/** 通用点击选择：把选中项（可多个）转成后端能打开的本地路径；取消返回空数组。 */
export async function pickLocalPaths(options?: {
  multiple?: boolean;
  directory?: boolean;
  title?: string;
  filters?: Array<{ name: string; extensions: string[] }>;
}): Promise<string[]> {
  if (picking) return [];
  if (options?.directory) {
    toastError(new Error('安卓不支持选择文件夹，请选择其中的文件'));
    return [];
  }
  picking = true;
  try {
    const paths = await nativeCall<string[]>('pick.files', {
      multiple: !!options?.multiple,
      mime: mimeFromFilters(options?.filters),
    });
    return Array.isArray(paths) ? paths : [];
  } catch (e) {
    toastError(e);
    return [];
  } finally {
    picking = false;
  }
}

function mimeFromFilters(filters?: Array<{ name: string; extensions: string[] }>): string {
  if (!filters?.length) return '*/*';
  const exts = filters.flatMap((f) => f.extensions ?? []).map((x) => x.toLowerCase().replace(/^\./, ''));
  if (!exts.length || exts.includes('*')) return '*/*';
  const audio = new Set(['mp3', 'ogg', 'wav', 'flac', 'm4a', 'aac']);
  const image = new Set(['png', 'jpg', 'jpeg', 'webp', 'bmp', 'gif']);
  const video = new Set(['mp4', 'webm', 'mov', 'mkv']);
  if (exts.every((e) => audio.has(e))) return 'audio/*';
  if (exts.every((e) => image.has(e))) return 'image/*';
  if (exts.every((e) => video.has(e))) return 'video/*';
  return '*/*';
}
