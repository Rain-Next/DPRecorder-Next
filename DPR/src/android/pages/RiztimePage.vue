<script setup lang="ts">
import { ref } from 'vue';
import { call } from '../bridge';
import type { PickedPath } from '../types';
import { ensureStorage, errText, store } from '../store';
import OutList from './OutList.vue';

const rizlinePath = ref('');
const rizlineProbe = ref<Record<string, any> | null>(null);
const rizlineName = ref('');
const phigrosPath = ref('');
const phigrosProbe = ref<Record<string, any> | null>(null);
const phigrosName = ref('');
const offset = ref('0');
const nonRiztimeBg = ref(true);
const noteOutline = ref(true);
const busy = ref(false);
const probing = ref(false);
const message = ref('');
const outRef = ref<InstanceType<typeof OutList> | null>(null);

function probeTitle(probe: Record<string, any> | null, fallback: string): string {
  if (!probe) return fallback;
  const name = String(probe.name || fallback);
  const diff = String(probe.diff || probe.difficulty || '');
  const lvl = Number(probe.lvl || 0);
  if (!diff) return name;
  if (lvl > 0) {
    const lvlText = Number.isInteger(lvl) ? String(lvl) : String(lvl);
    return `${name} · ${diff} ${lvlText}`;
  }
  return `${name} · ${diff}`;
}

function probeDetail(probe: Record<string, any> | null, rizline: boolean): string {
  if (!probe) return '';
  if (rizline) {
    return `${probe.notes ?? 0} 个音符 · ${probe.challenges ?? 0} 个挑战时段 · ${probe.themes ?? 0} 套主题色`;
  }
  const base = `${probe.notes ?? 0} 个音符`;
  return base + (probe.hasRiztime ? ' · 已含 Riztime（将被覆盖）' : '');
}

async function pickFile() {
  if (probing.value || busy.value) return;
  probing.value = true;
  message.value = '';
  try {
    const res = await call<PickedPath | null>('pick.any', { subdir: 'riztime_in' });
    if (!res) return;
    const o = await call<Record<string, any>>('tools.riztime.probe', { path: res.path });
    if (o.error || !o.kind) {
      message.value = '无法识别为 Rizline 或 Phigros 谱面：请检查文件格式';
      return;
    }
    if (o.kind === 'rizline') {
      rizlinePath.value = res.path;
      rizlineName.value = res.name;
      rizlineProbe.value = (o.rizline as Record<string, any>) ?? null;
    } else if (o.kind === 'phigros') {
      phigrosPath.value = res.path;
      phigrosName.value = res.name;
      phigrosProbe.value = (o.phigros as Record<string, any>) ?? null;
    } else {
      message.value = '无法识别为 Rizline 或 Phigros 谱面：请检查文件格式';
    }
  } catch (e) {
    message.value = `无法识别为 Rizline 或 Phigros 谱面：${errText(e)}`;
  } finally {
    probing.value = false;
  }
}

async function merge() {
  if (!rizlinePath.value || !phigrosPath.value) {
    message.value = '需要同时导入一张 Rizline 谱面和一张 Phigros 谱面';
    return;
  }
  if (busy.value) return;
  if (!(await ensureStorage())) {
    message.value = '需要授予「所有文件访问权限」才能输出谱面（可到设置页授权）';
    return;
  }
  busy.value = true;
  message.value = '';
  try {
    const res = await call<{ result: Record<string, any>; outDir: string }>('tools.riztime.merge', {
      rizlinePath: rizlinePath.value,
      phigrosPath: phigrosPath.value,
      offset: Number(offset.value) || 0,
      nonRiztimeBg: nonRiztimeBg.value,
      noteOutline: noteOutline.value,
    });
    const r = res.result ?? {};
    if (r.error) {
      message.value = `合并失败：${String(r.error).slice(0, 160)}`;
    } else {
      const p = String(r.path ?? '');
      message.value = `已生成谱面包（${r.notes ?? 0} 个音符）：${p.split('/').pop()} → ${res.outDir}`;
    }
    await outRef.value?.refresh();
  } catch (e) {
    message.value = `合并失败：${errText(e)}`;
  } finally {
    busy.value = false;
  }
}
</script>

<template>
  <div class="m-page">
    <div class="m-topbar">
      <div class="m-topbar__title">Riztime 合并</div>
      <div class="m-topbar__spacer" />
      <v-btn size="small" variant="tonal" color="primary" :loading="probing" :disabled="busy" @click="pickFile">
        选择谱面文件
      </v-btn>
    </div>

    <div class="m-scroll">
      <div class="m-hint">把一张 Rizline 谱面的 Riztime（挑战时段与主题色）写进一张 Phigros 谱面。选择文件后按内容自动分辨格式，放进对应的位置。</div>

      <div class="m-section">
        <div class="m-section__head"><div class="m-section__title">Rizline 谱面</div></div>
        <div class="m-section__body">
          <div class="m-row" style="gap: 8px">
            <v-btn size="small" variant="tonal" :color="rizlinePath ? undefined : 'primary'" :loading="probing" @click="pickFile">选择 Rizline 谱面</v-btn>
            <div style="flex: 1; min-width: 0">
              <div class="text-body-2">{{ rizlineProbe ? probeTitle(rizlineProbe, rizlineName || 'Rizline 谱面') : rizlineName || '未选择（Rizline 谱面包 / chart.json）' }}</div>
              <div v-if="rizlineProbe" class="m-muted">{{ probeDetail(rizlineProbe, true) }}</div>
            </div>
          </div>
        </div>
      </div>

      <div class="m-section">
        <div class="m-section__head"><div class="m-section__title">Phigros 谱面</div></div>
        <div class="m-section__body">
          <div class="m-row" style="gap: 8px">
            <v-btn size="small" variant="tonal" :color="phigrosPath ? undefined : 'primary'" :loading="probing" @click="pickFile">选择 Phigros 谱面</v-btn>
            <div style="flex: 1; min-width: 0">
              <div class="text-body-2">{{ phigrosProbe ? probeTitle(phigrosProbe, phigrosName || 'Phigros 谱面') : phigrosName || '未选择（.pez / .zip 谱面包）' }}</div>
              <div v-if="phigrosProbe" class="m-muted">{{ probeDetail(phigrosProbe, false) }}</div>
            </div>
          </div>
        </div>
      </div>

      <div class="m-section">
        <div class="m-section__head"><div class="m-section__title">Riztime</div></div>
        <div class="m-section__body">
          <div class="m-grid">
            <div class="m-field">
              <div class="m-field__label">Riztime 偏移（秒）</div>
              <div class="m-field__control">
                <v-text-field v-model="offset" density="compact" variant="outlined" hide-details inputmode="decimal" />
              </div>
            </div>
            <div class="m-field">
              <div class="m-field__label">非 Riztime 背景色</div>
              <div class="m-field__control">
                <button type="button" class="m-toggle" :class="{ 'm-toggle--on': nonRiztimeBg }" @click="nonRiztimeBg = !nonRiztimeBg">
                  {{ nonRiztimeBg ? '✓' : '×' }}
                </button>
              </div>
            </div>
            <div class="m-field">
              <div class="m-field__label">按键描边</div>
              <div class="m-field__control">
                <button type="button" class="m-toggle" :class="{ 'm-toggle--on': noteOutline }" @click="noteOutline = !noteOutline">
                  {{ noteOutline ? '✓' : '×' }}
                </button>
              </div>
            </div>
          </div>
          <div class="m-hint">
            偏移正值让挑战整体后移，负值相反。非 Riztime 背景色：关闭时非 Riztime 时段退回谱面原背景（虚化曲绘）。按键描边：输出谱面包自带按键描边设置，关闭则不写入。
          </div>
        </div>
      </div>

      <div v-if="message" class="m-hint" style="color: #a78bfa">{{ message }}</div>

      <OutList ref="outRef" kind="pez" hint="合并后的谱面包（.Riztime.pez）会出现在这里" />
    </div>

    <div class="m-bottom">
      <span class="m-muted" style="flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap">
        {{ probing ? '读取谱面…' : busy ? '合并中…' : message || '导入两张谱面后输出' }}
      </span>
      <v-btn
        size="small"
        variant="flat"
        color="primary"
        :disabled="!rizlinePath || !phigrosPath || busy || probing"
        :loading="busy"
        @click="merge"
      >
        输出谱面
      </v-btn>
    </div>
  </div>
</template>

<style scoped>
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
