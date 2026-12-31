<script setup lang="ts">
import { onMounted, ref } from 'vue';
import { call } from '../bridge';
import type { EditorDraft } from '../types';
import { errText, formatTime, loadImageDataUrl, navigate, toast } from '../store';

interface DraftListItem {
  draft: EditorDraft;
  coverPath: string | null;
}

const items = ref<(DraftListItem & { coverUrl?: string })[]>([]);
const loading = ref(false);
const busy = ref(false);

async function refresh() {
  loading.value = true;
  try {
    const list = await call<DraftListItem[]>('editor.list');
    items.value = await Promise.all(
      (list ?? []).map(async (it) => ({
        ...it,
        coverUrl: await loadImageDataUrl(it.coverPath),
      })),
    );
  } catch (e) {
    toast(errText(e), 'error');
  } finally {
    loading.value = false;
  }
}

async function createNew() {
  if (busy.value) return;
  busy.value = true;
  try {
    const draft = await call<EditorDraft>('editor.create');
    navigate('editor', draft.id);
  } catch (e) {
    toast(errText(e), 'error');
  } finally {
    busy.value = false;
  }
}

async function importChart() {
  if (busy.value) return;
  busy.value = true;
  try {
    const draft = await call<EditorDraft | null>('pick.editorChart');
    if (draft) {
      navigate('editor', draft.id);
    }
  } catch (e) {
    toast(errText(e), 'error');
  } finally {
    busy.value = false;
  }
}

async function remove(draft: EditorDraft) {
  try {
    await call('editor.delete', { id: draft.id });
    await refresh();
    toast(`已删除「${draft.name}」`, 'success');
  } catch (e) {
    toast(errText(e), 'error');
  }
}

onMounted(() => void refresh());
</script>

<template>
  <div class="m-page">
    <div class="m-topbar">
      <div class="m-topbar__title">编辑窗口</div>
      <span class="m-muted">{{ items.length }} 份草稿</span>
      <div class="m-topbar__spacer" />
      <v-btn size="small" variant="text" :loading="loading" @click="refresh">刷新</v-btn>
    </div>

    <div class="m-scroll">
      <div class="m-hint">点草稿卡片打开编辑器；草稿保存在应用私有目录，换设备前记得先导出 .pez。</div>

      <div class="m-draft-grid">
        <div
          v-for="it in items"
          :key="it.draft.id"
          class="m-draft-card"
          @click="navigate('editor', it.draft.id)"
        >
          <div class="m-draft-card__cover">
            <img v-if="it.coverUrl" :src="it.coverUrl" alt="" />
            <v-icon v-else size="32" color="grey-darken-1">mdi-image-outline</v-icon>
          </div>
          <div class="m-draft-card__body">
            <div class="text-body-2" style="overflow: hidden; text-overflow: ellipsis; white-space: nowrap">{{ it.draft.name }}</div>
            <div class="m-muted">{{ formatTime(it.draft.updated) }}</div>
            <div class="m-row mt-1">
              <v-btn size="x-small" variant="text" color="primary" @click.stop="navigate('editor', it.draft.id)">打开</v-btn>
              <v-spacer />
              <v-btn size="x-small" variant="text" color="error" @click.stop="remove(it.draft)">删除</v-btn>
            </div>
          </div>
        </div>

        <div class="m-draft-card m-draft-card--action" @click="createNew">
          <v-icon size="32" color="primary">mdi-plus</v-icon>
          <div class="text-body-2 mt-1">新建草稿</div>
          <div class="m-muted">从空白开始</div>
        </div>

        <div class="m-draft-card m-draft-card--action" @click="importChart">
          <v-icon size="32" color="primary">mdi-import</v-icon>
          <div class="text-body-2 mt-1">导入谱面</div>
          <div class="m-muted">选 .pez / .zip 新建草稿</div>
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.m-draft-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(150px, 1fr));
  gap: 10px;
}
.m-draft-card {
  background: #17171c;
  border: 1px solid rgba(255, 255, 255, 0.12);
  border-radius: 2px;
  overflow: hidden;
  cursor: pointer;
}
.m-draft-card--action {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  min-height: 150px;
  text-align: center;
  border-style: dashed;
  padding: 12px;
}
.m-draft-card__cover {
  width: 100%;
  aspect-ratio: 1.8;
  background: #101014;
  display: flex;
  align-items: center;
  justify-content: center;
  overflow: hidden;
}
.m-draft-card__cover img {
  width: 100%;
  height: 100%;
  object-fit: cover;
}
.m-draft-card__body {
  padding: 8px;
}
</style>
