import { invoke } from '@tauri-apps/api/core';

interface BridgeResponse<T> {
  ok: boolean;
  data?: T;
  error?: string;
}

/**
 * 调用 Android 侧 `DprBridgePlugin` 的唯一入口。
 * Kotlin 侧用 `DprBridge.handle` 分发方法名；复杂参数统一 JSON 字符串传输，
 * 规避 Tauri JSObject 嵌套对象在不同版本间的差异。
 */
export async function call<T = unknown>(method: string, args: Record<string, unknown> = {}): Promise<T> {
  const response = await invoke<BridgeResponse<T>>('plugin:dprbridge|call', {
    method,
    args: JSON.stringify(args),
  });
  if (!response || !response.ok) {
    throw new Error(response?.error || 'Android 桥接调用失败');
  }
  return response.data as T;
}
