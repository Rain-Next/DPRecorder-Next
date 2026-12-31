<script setup lang="ts">
import { ref, watch } from 'vue';

const props = defineProps<{
  modelValue: number | string;
  disabled?: boolean;
  inputmode?: 'decimal' | 'numeric';
}>();

const emit = defineEmits<{ (e: 'update:modelValue', v: number): void }>();

const text = ref(String(props.modelValue ?? 0));
const focused = ref(false);

watch(
  () => props.modelValue,
  (v) => {
    if (focused.value) return;
    const next = String(v ?? 0);
    if (next !== text.value) text.value = next;
  },
);

function onInput(raw: string) {
  text.value = raw;
  const t = raw.trim();
  if (t === '' || t === '-' || t === '.' || t === '-.') return;
  const n = Number(t);
  if (Number.isFinite(n)) emit('update:modelValue', n);
}

function onBlur() {
  focused.value = false;
  const n = Number(text.value.trim());
  if (!Number.isFinite(n) || text.value.trim() === '') {
    text.value = String(props.modelValue ?? 0);
  } else {
    text.value = String(n);
    emit('update:modelValue', n);
  }
}
</script>

<template>
  <v-text-field
    :model-value="text"
    :disabled="disabled"
    :inputmode="inputmode ?? 'decimal'"
    density="compact"
    variant="outlined"
    hide-details
    @focus="focused = true"
    @update:model-value="onInput(String($event ?? ''))"
    @blur="onBlur"
  />
</template>
