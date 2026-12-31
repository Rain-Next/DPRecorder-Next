<script setup lang="ts">
/**
 * 顶栏 Extender：特色功能总览。
 *
 * 网上渲染与集群渲染固定显示在 Extender 侧栏里，本页给出两个入口卡片；
 * 服务的启动 / 停止仍在各自功能页内。
 */
import { onMounted } from 'vue';
import { useRouter } from 'vue-router';
import { useI18n } from 'vue-i18n';
import { finishPageLoad } from '@/pageLoad';
import PhiGroup from '@/components/PhiGroup.vue';
import PhiSection from '@/components/PhiSection.vue';

const { t } = useI18n();
const router = useRouter();

const items = [
  { name: 'net-render', icon: 'mdi-lan-connect', titleKey: 'net-render', descKey: 'nr-subtitle' },
  { name: 'cluster', icon: 'mdi-server-network', titleKey: 'cluster', descKey: 'cl-subtitle' },
];

function openFeature(name: string) {
  router.push({ name });
}

onMounted(() => {
  finishPageLoad();
});
</script>

<template>
  <div class="render-view">
    <div class="render-view__scroll">
      <div class="config-root">
        <PhiSection id="sec-ext-hero" class="ext-hero" variant="hero" :collapsible="false">
          <template #head>
            <div class="ext-hero__inner">
              <div class="ext-hero__icon">
                <i class="mdi mdi-tune-variant"></i>
              </div>
              <div class="ext-hero__text">
                <div class="ext-hero__title">{{ t('extend-title') }}</div>
                <div class="ext-hero__sub">{{ t('extend-subtitle') }}</div>
              </div>
            </div>
          </template>
        </PhiSection>

        <PhiGroup id="grp-ext-features" :title="t('extend-features')">
          <div class="ext-list">
            <div v-for="item in items" :key="item.name" class="ext-item">
              <div class="ext-item__info">
                <div class="ext-item__name">
                  <i class="mdi" :class="item.icon"></i>
                  <span>{{ t(item.titleKey) }}</span>
                </div>
                <div class="ext-item__tip">{{ t(item.descKey) }}</div>
              </div>
              <div class="ext-item__actions">
                <v-btn variant="tonal" size="small" @click="openFeature(item.name)">
                  {{ t('extend-open') }}
                </v-btn>
              </div>
            </div>
          </div>
        </PhiGroup>
      </div>
    </div>
  </div>
</template>

<style scoped>
.render-view .ext-hero {
  margin-bottom: var(--phi-space-4);
}

.ext-hero__inner {
  display: flex;
  align-items: center;
  gap: var(--phi-space-4);
  padding: var(--phi-space-5) var(--phi-space-6);
}

.ext-hero__icon {
  display: flex;
  align-items: center;
  justify-content: center;
  width: 56px;
  height: 56px;
  flex: none;
  border: 0.5px solid var(--phi-border-l3);
  background: var(--phi-bg-layer-1);
  color: var(--phi-accent);
  font-size: 30px;
}

.ext-hero__text {
  min-width: 0;
  flex: 1;
}

.ext-hero__title {
  font-size: 1.4rem;
  font-weight: 600;
  color: var(--phi-label-primary);
  line-height: 1.3;
}

.ext-hero__sub {
  margin-top: 2px;
  font-size: 0.82rem;
  color: var(--phi-label-caption);
}

.ext-list {
  display: flex;
  flex-direction: column;
}

.ext-item {
  display: flex;
  align-items: center;
  gap: var(--phi-space-4);
  padding: var(--phi-space-4) var(--phi-space-5);
  border-bottom: 0.5px solid var(--phi-border-l2);
}

.ext-item:last-child {
  border-bottom: none;
}

.ext-item__info {
  flex: 1;
  min-width: 0;
}

.ext-item__name {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: 0.92rem;
  font-weight: 600;
  color: var(--phi-label-primary);
}

.ext-item__name .mdi {
  color: var(--phi-accent);
  font-size: 18px;
}

.ext-item__tip {
  margin-top: 4px;
  font-size: 0.78rem;
  color: var(--phi-label-caption);
  line-height: 1.5;
}

.ext-item__actions {
  display: flex;
  flex: none;
  align-items: center;
}
</style>
