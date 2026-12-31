// Android 构建用的 `@tauri-apps/api/core` 构建期替身。
//
// Tauri 注入的 `window.__TAURI_INTERNALS__` 在 Android WebView 上不可写
// （`invoke` / `transformCallback` 都是 non-writable、non-configurable），
// 运行时 monkeypatch 会直接失效。Vite 在 Android 构建时把所有
// `@tauri-apps/api/core` 引用解析到本文件，让命令走 `bridge.ts` 的兼容分发。
import { getTauriInternals } from './native';

export {
  Channel,
  PluginListener,
  Resource,
  SERIALIZE_TO_IPC_FN,
  addPluginListener,
  checkPermissions,
  isTauri,
  requestPermissions,
} from '@tauri-apps/api/core';

type InvokeHandler = (cmd: string, args: Record<string, any>) => Promise<unknown>;

let invokeHandler: InvokeHandler | null = null;
let nextCallbackId = 1;
const callbacks = new Map<number, (arg: any) => void>();

export function setTauriInvokeHandler(handler: InvokeHandler | null): void {
  invokeHandler = handler;
}

export function registerCallback(callback: (arg: any) => void, once = false): number {
  const id = nextCallbackId++;
  const wrapped = once
    ? (arg: any) => {
        callbacks.delete(id);
        callback(arg);
      }
    : callback;
  callbacks.set(id, wrapped);
  return id;
}

export function getCallback(id: number): ((arg: any) => void) | undefined {
  return callbacks.get(id);
}

export function unregisterCallback(id: number): void {
  callbacks.delete(id);
}

export function transformCallback(callback?: (arg: any) => void, once = false): number {
  if (typeof callback !== 'function') return 0;
  return registerCallback(callback, once);
}

export async function invoke<T = unknown>(
  cmd: string,
  args: Record<string, any> = {},
  options?: unknown,
): Promise<T> {
  if (invokeHandler) {
    return (await invokeHandler(cmd, args ?? {})) as T;
  }
  // 兼容桥安装前/未安装时退回原生调用；桌面版不会加载本文件。
  const internals = getTauriInternals();
  if (internals?.invoke) {
    return (await internals.invoke(cmd, args, options)) as T;
  }
  throw new Error(`Android 原生兼容桥尚未就绪：${cmd}`);
}

export function convertFileSrc(filePath: string, protocol = 'asset'): string {
  const internals = getTauriInternals();
  if (typeof internals?.convertFileSrc === 'function') {
    try {
      return String(internals.convertFileSrc(filePath, protocol));
    } catch {
      /* ignore */
    }
  }
  return '';
}
