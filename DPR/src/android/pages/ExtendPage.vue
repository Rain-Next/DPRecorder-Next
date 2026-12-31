<script setup lang="ts">
import { EXTEND_FEATURES, navigate, setExtendFeature, store } from '../store';
</script>

<template>
  <div class="m-page">
    <div class="m-topbar">
      <div class="m-topbar__title">扩展功能</div>
    </div>

    <div class="m-scroll">
      <div class="m-card mb-3">
        <div class="m-row">
          <div class="m-extend-hero">
            <v-icon size="26" color="#a78bfa">mdi-tune-variant</v-icon>
          </div>
          <div style="flex: 1; min-width: 0">
            <div class="text-body-1" style="font-weight: 700">特色功能</div>
            <div class="m-muted">开关 DPRecorder 的特色功能入口，设置会记住。</div>
          </div>
        </div>
      </div>

      <div class="m-section">
        <div class="m-section__head" style="cursor: default"><div class="m-section__title">特色功能</div></div>
        <div class="m-section__body">
          <div v-for="item in EXTEND_FEATURES" :key="item.key" class="m-extend-item">
            <div style="flex: 1; min-width: 0">
              <div class="m-row" style="gap: 6px">
                <v-icon size="18" color="#a78bfa">{{ item.icon }}</v-icon>
                <b class="text-body-2">{{ item.label }}</b>
              </div>
              <div class="m-muted mt-1" style="line-height: 1.5">{{ item.tip }}</div>
            </div>
            <div class="m-extend-actions">
              <button
                type="button"
                class="m-toggle"
                :class="{ 'm-toggle--on': store.extend[item.key] }"
                :title="store.extend[item.key] ? '已启用' : '已关闭'"
                @click="setExtendFeature(item.key, !store.extend[item.key])"
              >
                {{ store.extend[item.key] ? '✓' : '×' }}
              </button>
              <v-btn
                size="x-small"
                variant="tonal"
                @click="navigate(item.key === 'netRender' ? 'net' : 'net')"
              >进入</v-btn>
            </div>
          </div>
          <div class="m-hint">
            这里的开关只控制「工具」面板里是否显示对应入口；服务的启动与停止仍在各自功能页内，关掉入口不会掐断正在跑的服务。
            Android 的集群渲染作为工作节点放在「网上渲染」页底部。
          </div>
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.m-extend-hero {
  width: 48px;
  height: 48px;
  display: flex;
  align-items: center;
  justify-content: center;
  background: #17171c;
  border: 1px solid rgba(255, 255, 255, 0.1);
  flex: none;
}
.m-extend-item {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 10px 0;
  border-bottom: 1px solid rgba(255, 255, 255, 0.06);
}
.m-extend-item:last-of-type {
  border-bottom: none;
}
.m-extend-actions {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 6px;
  flex: none;
}
.m-toggle {
  width: 44px;
  height: 28px;
  border: 1px solid rgba(255, 255, 255, 0.22);
  background: #232329;
  color: #8d8d98;
  font-size: 14px;
  font-weight: 700;
  cursor: pointer;
  border-radius: 2px;
}
.m-toggle--on {
  background: #6d28d9;
  border-color: #a78bfa;
  color: #fff;
}
</style>
