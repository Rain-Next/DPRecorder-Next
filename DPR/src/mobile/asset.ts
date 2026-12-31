import { nativeCall } from './native';

// 本地图片 / 视频经 Kotlin `file.image` 读成 data URL 后缓存。
// Android WebView 没有桌面端的 asset 协议，不能把文件路径直接塞给 <img>/<video>。
const cache = new Map<string, Promise<string>>();

export function loadFileDataUrl(path: string): Promise<string> {
  if (!path) return Promise.resolve('');
  let pending = cache.get(path);
  if (!pending) {
    pending = nativeCall<{ dataUrl?: string }>('file.image', { path })
      .then((res) => res?.dataUrl ?? '')
      .catch(() => {
        cache.delete(path);
        return '';
      });
    cache.set(path, pending);
  }
  return pending;
}

export function clearFileDataUrlCache(): void {
  cache.clear();
}
