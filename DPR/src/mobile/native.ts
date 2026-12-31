// 直接与 Kotlin DprBridgePlugin 通信的最底层封装。
// 必须在 `installAndroidBridge()` 覆盖 `window.__TAURI_INTERNALS__.invoke` 之前捕获原始 invoke，
// 否则会递归调用到兼容桥自己身上。
const internals = (window as unknown as { __TAURI_INTERNALS__?: Record<string, any> }).__TAURI_INTERNALS__;
const rawInvoke: ((cmd: string, args?: Record<string, unknown>) => Promise<unknown>) | undefined =
  internals?.invoke?.bind(internals);

export function getTauriInternals(): Record<string, any> | null {
  return internals ?? null;
}

export async function rawCall<T = unknown>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  if (!rawInvoke) throw new Error('原生调用不可用（未检测到 Tauri 运行时）');
  return (await rawInvoke(cmd, args)) as T;
}

export async function nativeCall<T = unknown>(method: string, args: Record<string, unknown> = {}): Promise<T> {
  const res = await rawCall<any>('plugin:dprbridge|call', { method, args: JSON.stringify(args) });
  if (res && typeof res === 'object' && 'ok' in res) {
    if (!res.ok) throw new Error(String(res.error || `原生调用失败：${method}`));
    return res.data as T;
  }
  return res as T;
}
