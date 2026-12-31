import { invoke } from '@tauri-apps/api/core';
import { initDevtools, recordBridgeCall } from './devtools';

// 开发者选项与性能覆盖层是纯界面层：随 Android 桥接模块一起初始化，
// 不依赖 Vue 页面挂载顺序（连续点击左上角 5 次打开面板）。
if (typeof window !== 'undefined') {
  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', () => initDevtools(), { once: true });
  } else {
    initDevtools();
  }
}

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
  const start = performance.now();
  try {
    const response = await invoke<BridgeResponse<T>>('plugin:dprbridge|call', {
      method,
      args: JSON.stringify(args),
    });
    if (!response || !response.ok) {
      throw new Error(response?.error || 'Android 桥接调用失败');
    }
    return response.data as T;
  } finally {
    recordBridgeCall(method, performance.now() - start);
  }
}
