// Android 构建用的 `@tauri-apps/api/window` 轻量替身：
// 原版 `getCurrentWindow()` 依赖 `window.__TAURI_INTERNALS__.metadata.currentWindow`，
// 而 Android WebView 注入对象里这个字段并不存在，直接用会让 App 顶层脚本崩掉。
import { invoke } from './tauri-core';

export enum ProgressBarStatus {
  None = 'none',
  Normal = 'normal',
  Indeterminate = 'indeterminate',
  Paused = 'paused',
  Error = 'error',
}

export const UserAttentionType = {
  Critical: 1,
  Informational: 2,
} as const;

export class Window {
  label = 'main';

  constructor(label = 'main') {
    this.label = label;
  }

  async close(): Promise<void> {
    await invoke('plugin:window|close', { label: this.label });
  }

  async destroy(): Promise<void> {
    await this.close();
  }

  async minimize(): Promise<void> {
    await invoke('plugin:window|minimize', { label: this.label });
  }

  async unminimize(): Promise<void> {
    await invoke('plugin:window|unminimize', { label: this.label });
  }

  async maximize(): Promise<void> {
    await invoke('plugin:window|maximize', { label: this.label });
  }

  async unmaximize(): Promise<void> {
    await invoke('plugin:window|unmaximize', { label: this.label });
  }

  async toggleMaximize(): Promise<void> {
    await invoke('plugin:window|toggle_maximize', { label: this.label });
  }

  async setTitle(title: string): Promise<void> {
    await invoke('plugin:window|set_title', { label: this.label, value: title });
  }

  async setFullscreen(fullscreen: boolean): Promise<void> {
    await invoke('plugin:window|set_fullscreen', { label: this.label, value: fullscreen });
  }

  async setProgressBar(value: unknown): Promise<void> {
    await invoke('plugin:window|set_progress_bar', { label: this.label, value });
  }

  async isMaximized(): Promise<boolean> {
    return false;
  }

  async isMinimized(): Promise<boolean> {
    return false;
  }

  async isFullscreen(): Promise<boolean> {
    return false;
  }

  async isFocused(): Promise<boolean> {
    return true;
  }

  async onCloseRequested(_handler: (event: unknown) => void | Promise<void>): Promise<() => void> {
    return () => {};
  }

  async listen<T = unknown>(_event: string, _handler: (event: unknown) => void): Promise<() => void> {
    return () => {};
  }
}

export function getCurrentWindow(): Window {
  return new Window('main');
}

export async function getAllWindows(): Promise<Window[]> {
  return [getCurrentWindow()];
}

export function getCurrentWebviewWindow(): Window {
  return getCurrentWindow();
}
