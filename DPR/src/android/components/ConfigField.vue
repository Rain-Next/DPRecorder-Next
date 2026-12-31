<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import type { FieldDef, Pack } from '../types';
import { DEBUG_LINE_FIELDS, DEBUG_NOTE_FIELDS, WIDE_KEYS, parseNumberLike } from '../configUtil';

const props = defineProps<{
  field: FieldDef;
  modelValue: unknown;
  disabled?: boolean;
  skins?: Pack[];
  values?: Record<string, unknown>;
}>();

const emit = defineEmits<{
  (e: 'update:modelValue', value: unknown): void;
  (e: 'update-child', key: string, value: unknown): void;
}>();

const text = ref('');
const dialogOpen = ref(false);

const valueText = computed(() => (props.modelValue == null ? '' : String(props.modelValue)));
watch(valueText, (v) => {
  text.value = v;
}, { immediate: true });

const isSwitch = computed(() => props.field.type === 'Switch');
const isOptions = computed(() => props.field.type === 'Options');
const numeric = computed(() => props.field.type === 'Number' || props.field.type === 'Time');
const wide = computed(() => WIDE_KEYS.has(props.field.key));

const showGear = computed(() => {
  if (props.field.children?.length) {
    return props.field.gearAlways || props.modelValue === true;
  }
  if (props.field.key === 'chartDebugNote' || props.field.key === 'chartDebugLine') {
    return Number(props.modelValue || 0) > 0;
  }
  return false;
});

const debugItems = computed<[string, string][]>(() => {
  if (props.field.key === 'chartDebugLine') return DEBUG_LINE_FIELDS;
  if (props.field.key === 'chartDebugNote') return DEBUG_NOTE_FIELDS;
  return [];
});

const debugOn = computed(() => new Set(
  valueText.value.split(',').map((s) => s.trim().toLowerCase()).filter(Boolean),
));

const options = computed<string[]>(() => {
  if (props.field.key === 'resPackPath') {
    return ['[默认]', ...(props.skins ?? []).map((s) => s.path)];
  }
  return props.field.options ?? [];
});

const selectValue = computed(() => {
  const v = valueText.value;
  if (props.field.key === 'resPackPath') return v === '' || v === '默认' ? '[默认]' : v;
  return v;
});

const optionLabels = computed(() => {
  if (props.field.key === 'resPackPath') {
    const map = new Map<string, string>();
    map.set('[默认]', '[默认]');
    (props.skins ?? []).forEach((s) => map.set(s.path, `${s.display}（${s.fileCount} 项）`));
    return map;
  }
  return undefined;
});

function commit(raw: unknown) {
  emit('update:modelValue', raw);
}

function onSwitch() {
  if (props.disabled) return;
  commit(!(props.modelValue === true));
}

function onText(v: string) {
  text.value = v;
}

function commitText() {
  if (numeric.value) commit(parseNumberLike(text.value));
  else commit(text.value);
}

function onOption(v: unknown) {
  if (props.disabled) return;
  commit(String(v));
}

function toggleDebug(name: string, checked: boolean) {
  const set = new Set(debugOn.value);
  if (checked) set.add(name);
  else set.delete(name);
  const next = debugItems.value.map(([k]) => k).filter((k) => set.has(k)).join(',');
  emit('update:modelValue', next);
}
</script>

<template>
  <div class="m-field" :class="{ 'm-field--wide': wide }">
    <div class="m-field__label" :title="field.label">{{ field.label }}</div>
    <div class="m-field__control" :class="{ 'm-field__control--grow': wide }">
      <v-btn
        v-if="showGear"
        icon="mdi-cog-outline"
        size="x-small"
        variant="text"
        density="compact"
        color="grey-lighten-1"
        @click="dialogOpen = true"
      />

      <button
        v-if="isSwitch"
        type="button"
        class="m-toggle"
        :class="{ 'm-toggle--on': modelValue === true, 'm-toggle--disabled': disabled }"
        :disabled="disabled"
        @click="onSwitch"
      >
        {{ modelValue === true ? '✓' : '×' }}
      </button>

      <v-select
        v-else-if="isOptions || field.key === 'resPackPath'"
        :model-value="selectValue"
        :items="options"
        :item-title="optionLabels ? (v: string) => optionLabels?.get(v) ?? v : undefined"
        :disabled="disabled"
        density="compact"
        variant="outlined"
        hide-details
        :menu-props="{ maxHeight: 320 }"
        @update:model-value="onOption"
      />

      <v-text-field
        v-else
        :model-value="text"
        :disabled="disabled"
        :type="numeric ? 'text' : 'text'"
        :inputmode="numeric ? 'decimal' : 'text'"
        density="compact"
        variant="outlined"
        hide-details
        @update:model-value="onText"
        @keydown.enter="($event.target as HTMLInputElement)?.blur()"
        @blur="commitText"
      />
      <input
        v-if="field.type === 'Color' && valueText.startsWith('#')"
        :value="valueText"
        type="color"
        class="m-color-dot"
        :disabled="disabled"
        @input="commit(($event.target as HTMLInputElement).value)"
      />
    </div>

    <v-dialog v-model="dialogOpen" max-width="640">
      <v-card class="m-dialog-card">
        <v-card-title class="text-body-1 py-2 px-3">{{ field.label }}</v-card-title>
        <v-card-text class="pa-3">
          <div v-if="debugItems.length" class="m-grid m-grid--2">
            <div v-for="[name, label] in debugItems" :key="name" class="m-field">
              <div class="m-field__label">{{ label }}</div>
              <div class="m-field__control">
                <button
                  type="button"
                  class="m-toggle"
                  :class="{ 'm-toggle--on': debugOn.has(name) }"
                  @click="toggleDebug(name, !debugOn.has(name))"
                >
                  {{ debugOn.has(name) ? '✓' : '×' }}
                </button>
              </div>
            </div>
          </div>
          <div v-else class="m-grid m-grid--2">
            <ConfigField
              v-for="child in field.children"
              :key="child.key"
              :field="child"
              :model-value="values?.[child.key] ?? child.default"
              :skins="skins"
              :values="values"
              @update:model-value="(v: unknown) => emit('update-child', child.key, v)"
              @update-child="(k: string, v: unknown) => emit('update-child', k, v)"
            />
          </div>
        </v-card-text>
      </v-card>
    </v-dialog>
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
  line-height: 1;
  cursor: pointer;
  border-radius: 2px;
}

.m-toggle--on {
  background: #6d28d9;
  border-color: #a78bfa;
  color: #fff;
}

.m-toggle--disabled {
  opacity: 0.4;
  cursor: not-allowed;
}

.m-color-dot {
  width: 22px;
  height: 22px;
  padding: 0;
  border: none;
  background: transparent;
}
</style>
