<script setup lang="ts">
/**
 * 顶栏 Extend：特色功能开关。
 *
 * 开关只决定 Render 侧栏里是否显示「网上渲染 / 集群渲染」入口，状态持久化；
 * 两个服务的启停仍在各自页面内，避免隐藏入口时顺手停掉正在跑的服务。
 */
import { computed, onMounted } from 'vue';
import { useRouter } from 'vue-router';
import { useI18n } from 'vue-i18n';
import { finishPageLoad } from '@/pageLoad';
import CfgSwitch from '@/components/CfgSwitch.vue';
import PhiGroup from '@/components/PhiGroup.vue';
import PhiSection from '@/components/PhiSection.vue';
import { EXTEND_FEATURES, useExtendFeatures } from '@/config/extendFeatures';

const { t } = useI18n();
const router = useRouter();
const features = useExtendFeatures();

const items = EXTEND_FEATURES.map((feature) => ({
  ...feature,
  enabled: computed({
    get: () => features[feature.key].value,
    set: (value: boolean) => {
      features[feature.key].value = value;
    },
  }),
}));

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
            <div v-for="item in items" :key="item.key" class="ext-item">
              <div class="ext-item__info">
                <div class="ext-item__name">
                  <i class="mdi" :class="item.icon"></i>
                  <span>{{ t(item.name) }}</span>
                </div>
                <div class="ext-item__tip">{{ t(item.tipKey) }}</div>
              </div>
              <div class="ext-item__actions">
                <CfgSwitch
                  v-model="item.enabled.value"
                  :label="t('extend-enable')"
                  :default="true"
                  small
                />
                <v-btn variant="tonal" size="small" @click="openFeature(item.name)">
                  {{ t('extend-open') }}
                </v-btn>
              </div>
            </div>
          </div>
          <div class="ext-hint">{{ t('extend-feature-tip') }}</div>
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
  gap: var(--phi-space-3);
}

.ext-hint {
  margin: var(--phi-space-3) var(--phi-space-5) var(--phi-space-4);
  font-size: 0.75rem;
  color: var(--phi-label-tertiary);
}
</style>
