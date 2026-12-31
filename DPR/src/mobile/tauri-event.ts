// Android 构建用的 `@tauri-apps/api/event` 构建期替身：进程内事件总线。
// 不经过 Tauri 的 `plugin:event|*` / `__TAURI_EVENT_PLUGIN_INTERNALS__`。
export interface Event<T = unknown> {
  event: string;
  id: number;
  payload: T;
}

export type UnlistenFn = () => void;
export type EventCallback<T = unknown> = (event: Event<T>) => void;

export const TauriEvent = {
  WINDOW_RESIZED: 'tauri://resize',
  WINDOW_MOVED: 'tauri://move',
  WINDOW_CLOSE_REQUESTED: 'tauri://close-requested',
  WINDOW_DESTROYED: 'tauri://destroyed',
  WINDOW_FOCUS: 'tauri://focus',
  WINDOW_BLUR: 'tauri://blur',
  WINDOW_SCALE_FACTOR_CHANGED: 'tauri://scale-change',
  WINDOW_THEME_CHANGED: 'tauri://theme-changed',
  WINDOW_CREATED: 'tauri://window-created',
  WINDOW_SUSPENDED: 'tauri://suspended',
  WINDOW_RESUMED: 'tauri://resumed',
  WEBVIEW_CREATED: 'tauri://webview-created',
  DRAG_ENTER: 'tauri://drag-enter',
  DRAG_OVER: 'tauri://drag-over',
  DRAG_DROP: 'tauri://drag-drop',
  DRAG_LEAVE: 'tauri://drag-leave',
} as const;

interface Listener {
  event: string;
  handler: EventCallback<any>;
}

const listeners = new Map<number, Listener>();
let nextListenerId = 1;

export function dispatchTauriEvent<T = unknown>(event: string, payload?: T): void {
  for (const [id, info] of [...listeners.entries()]) {
    if (info.event !== event) continue;
    try {
      info.handler({ event, id, payload: payload as T });
    } catch (err) {
      console.warn('[android-bridge] event handler error', event, err);
    }
  }
}

export async function listen<T = unknown>(
  event: string,
  handler: EventCallback<T>,
  _options?: { target?: unknown },
): Promise<UnlistenFn> {
  const id = nextListenerId++;
  listeners.set(id, { event, handler: handler as EventCallback<any> });
  return async () => {
    listeners.delete(id);
  };
}

export async function once<T = unknown>(
  event: string,
  handler: EventCallback<T>,
  options?: { target?: unknown },
): Promise<UnlistenFn> {
  let unlisten: UnlistenFn | null = null;
  const wrapped: EventCallback<T> = (evt) => {
    if (unlisten) void unlisten();
    handler(evt);
  };
  unlisten = await listen(event, wrapped, options);
  return unlisten;
}

export async function emit(event: string, payload?: unknown): Promise<void> {
  dispatchTauriEvent(event, payload);
}

export async function emitTo(_target: unknown, event: string, payload?: unknown): Promise<void> {
  dispatchTauriEvent(event, payload);
}
