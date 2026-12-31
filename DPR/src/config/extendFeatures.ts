/**
 * 特色功能开关（顶栏 `Extend` 部分）。
 *
 * 只控制 Render 侧栏里对应入口是否显示；服务本身的启动 / 停止仍在各功能页里，
 * 免得在 Extend 页关掉入口时把正在跑的网上渲染 / 集群主节点一起掐断。
 *
 * 状态做成模块级单例：App.vue 的左栏与 ExtendView.vue 的开关必须读写同一份 ref，
 * 否则一边切了另一边不会跟着变（同目录下的 sectionGate.ts 也是这个思路）。
 */
import { useStorage } from '@vueuse/core';

export type ExtendFeatureKey = 'netRender' | 'cluster';

export interface ExtendFeature {
  key: ExtendFeatureKey;
  /** 路由名，同时也是侧栏的 i18n 键 */
  name: string;
  icon: string;
  /** 开关说明的 i18n 键 */
  tipKey: string;
}

const features = {
  netRender: useStorage<boolean>('DPRecorder.extend.net-render', true),
  cluster: useStorage<boolean>('DPRecorder.extend.cluster', true),
};

export const EXTEND_FEATURES: ExtendFeature[] = [
  {
    key: 'netRender',
    name: 'net-render',
    icon: 'mdi-lan-connect',
    tipKey: 'extend-net-render-tip',
  },
  {
    key: 'cluster',
    name: 'cluster',
    icon: 'mdi-server-network',
    tipKey: 'extend-cluster-tip',
  },
];

export function useExtendFeatures() {
  return features;
}
