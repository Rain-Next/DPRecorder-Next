<script setup lang="ts">
import { computed, onMounted, onUnmounted, reactive, ref } from 'vue';
import { call } from '../bridge';
import type { NetState, PickedPath } from '../types';
import { errText, formatSize, store, toast } from '../store';

const host = ref('');
const port = ref('1016');
const pin = ref('');
const clusterUrl = ref('');
const chartPath = ref('');
const chartName = ref('');
const busy = ref(false);
const message = ref('');
const devices = ref<NetState['devices']>([]);
const received = ref<NetState['received']>([]);
const callbackPort = ref(0);
const alias = ref('');
const clusterRunning = ref(false);
const clusterStatus = ref('');
const clusterBusy = ref(false);
const shareRunning = ref(false);
const shareUrls = ref<string[]>([]);
const sharePort = ref(0);
const shareBusy = ref(false);
let timer: number | undefined;

const canSend = computed(() => !!chartPath.value && !!host.value.trim() && callbackPort.value > 0 && !busy.value);

function applyState(s: NetState, fillInputs = false) {
  if (fillInputs) {
    host.value = s.host ?? '';
    port.value = s.port || '1016';
    pin.value = s.pin ?? '';
    clusterUrl.value = s.clusterUrl ?? '';
  }
  devices.value = s.devices ?? [];
  received.value = s.received ?? [];
  callbackPort.value = s.callbackPort;
  alias.value = s.alias;
  clusterRunning.value = s.clusterRunning;
  clusterStatus.value = s.clusterStatus;
  shareRunning.value = !!s.shareRunning;
  shareUrls.value = s.shareUrls ?? [];
  sharePort.value = s.sharePort ?? 0;
  if (s.message) message.value = s.message;
}

async function refresh(fillInputs = false) {
  try {
    applyState(await call<NetState>('net.state'), fillInputs);
  } catch {
    /* 轮询静默 */
  }
}

async function configure() {
  try {
    applyState(
      await call<NetState>('net.configure', {
        host: host.value,
        port: port.value,
        pin: pin.value,
        clusterUrl: clusterUrl.value,
      }),
    );
  } catch (e) {
    toast(errText(e), 'error');
  }
}

async function startServer() {
  try {
    applyState(await call<NetState>('net.startServer'));
  } catch (e) {
    message.value = `本地回调服务启动失败：${errText(e)}`;
  }
}

async function toggleShare() {
  shareBusy.value = true;
  try {
    applyState(await call<NetState>(shareRunning.value ? 'net.shareStop' : 'net.shareStart', { port: 1016 }));
  } catch (e) {
    message.value = `链接分享服务失败：${errText(e)}`;
  } finally {
    shareBusy.value = false;
  }
}

async function regenShare() {
  try {
    applyState(await call<NetState>('net.shareRegen'));
    toast('已生成新链接，旧链接已失效', 'success');
  } catch (e) {
    toast(errText(e), 'error');
  }
}

async function copyShare(url: string) {
  try {
    await navigator.clipboard.writeText(url);
    toast('链接已复制', 'success');
  } catch {
    message.value = `请长按复制：${url}`;
  }
}

async function search() {
  await configure();
  busy.value = true;
  try {
    applyState(await call<NetState>('net.search'));
    message.value = '已发送局域网搜索，等待电脑端回应…';
  } catch (e) {
    message.value = `搜索失败：${errText(e)}`;
  } finally {
    busy.value = false;
  }
}

async function connect() {
  if (!host.value.trim()) {
    message.value = '请先填写电脑的局域网 IP';
    return;
  }
  await configure();
  busy.value = true;
  try {
    applyState(await call<NetState>('net.connect', { host: host.value.trim(), port: port.value.trim() || '1016' }));
  } catch (e) {
    message.value = `连接失败：${errText(e)}`;
  } finally {
    busy.value = false;
  }
}

async function pickChart() {
  try {
    const res = await call<PickedPath | null>('pick.netChart');
    if (!res) return;
    chartPath.value = res.path;
    chartName.value = res.name;
    message.value = `已选择谱面：${res.name}`;
  } catch (e) {
    message.value = `选择失败：${errText(e)}`;
  }
}

async function send() {
  if (!canSend.value) return;
  await configure();
  busy.value = true;
  message.value = '正在发送谱面…';
  try {
    applyState(
      await call<NetState>('net.send', {
        host: host.value.trim(),
        port: port.value.trim() || '1016',
        pin: pin.value.trim(),
        path: chartPath.value,
      }),
    );
    message.value = '谱面已发送，等待电脑端渲染并回传成片…';
  } catch (e) {
    message.value = `发送失败：${errText(e)}`;
  } finally {
    busy.value = false;
  }
}

async function toggleCluster() {
  clusterBusy.value = true;
  try {
    if (clusterRunning.value) {
      await call('cluster.stop');
      clusterRunning.value = false;
      clusterStatus.value = '已停止';
    } else {
      await configure();
      await call('cluster.start', { url: clusterUrl.value.trim(), name: alias.value });
      clusterRunning.value = true;
      clusterStatus.value = '正在连接主节点…';
    }
  } catch (e) {
    toast(errText(e), 'error');
  } finally {
    clusterBusy.value = false;
  }
}

function selectDevice(d: NetState['devices'][number]) {
  host.value = d.ip;
  port.value = String(d.port);
  message.value = `已选择设备：${d.alias}`;
}

async function openFile(path: string) {
  try {
    await call('tasks.openOutput', { uri: `file://${path}` });
  } catch (e) {
    toast(errText(e), 'error');
  }
}

onMounted(async () => {
  await refresh(true);
  await startServer();
  timer = window.setInterval(refresh, 800);
});

onUnmounted(() => {
  if (timer) window.clearInterval(timer);
  void call('net.stopServer').catch(() => undefined);
});
</script>

<template>
  <div class="m-page">
    <div class="m-topbar">
      <div class="m-topbar__title">网上渲染</div>
      <div class="m-topbar__spacer" />
      <v-chip size="x-small" variant="tonal" color="primary">本机回调端口：{{ callbackPort || '—' }}</v-chip>
    </div>

    <div class="m-scroll">
      <div class="m-hint">
        手机通过 LocalSend 协议把谱面发到局域网里的电脑（桌面端 DPR「网上渲染」服务），电脑渲染完成后自动回传成片到本机 {{ store.outDir }}。
      </div>

      <!-- 链接分享（本机作为服务端） -->
      <div class="m-section">
        <div class="m-section__head"><div class="m-section__title">链接分享（本机渲染）</div></div>
        <div class="m-section__body">
          <div class="m-hint">
            同一 WiFi 下的设备用浏览器打开下面的链接上传谱面，手机直接用本机引擎渲染，完成后在页面下载成片。与 LocalSend 发送模式并存。
          </div>
          <div class="m-btn-row mt-2">
            <v-btn size="small" variant="tonal" :loading="shareBusy" @click="toggleShare">
              {{ shareRunning ? '停止链接分享' : '启动链接分享' }}
            </v-btn>
            <v-btn v-if="shareRunning" size="small" variant="text" @click="regenShare">刷新链接</v-btn>
          </div>
          <div v-if="shareRunning" class="mt-2">
            <div v-for="url in shareUrls" :key="url" class="m-list-row" style="gap: 8px">
              <a :href="url" target="_blank" rel="noopener" style="flex: 1; min-width: 0; overflow-wrap: anywhere; font-size: 12px">{{ url }}</a>
              <v-btn size="x-small" variant="text" @click="copyShare(url)">复制</v-btn>
            </div>
          </div>
          <div v-else class="m-hint mt-2">启动后生成带令牌的分享链接（默认端口 1016）。</div>
        </div>
      </div>

      <!-- 电脑地址 -->
      <div class="m-section">
        <div class="m-section__head"><div class="m-section__title">电脑（主节点）</div></div>
        <div class="m-section__body">
          <div class="m-grid">
            <div class="m-field">
              <div class="m-field__label">电脑局域网 IP</div>
              <div class="m-field__control m-field__control--grow">
                <v-text-field v-model="host" density="compact" variant="outlined" hide-details placeholder="192.168.1.10" />
              </div>
            </div>
            <div class="m-field">
              <div class="m-field__label">端口</div>
              <div class="m-field__control">
                <v-text-field v-model="port" density="compact" variant="outlined" hide-details inputmode="numeric" />
              </div>
            </div>
            <div class="m-field">
              <div class="m-field__label">PIN（可选）</div>
              <div class="m-field__control">
                <v-text-field v-model="pin" density="compact" variant="outlined" hide-details />
              </div>
            </div>
          </div>
          <div class="m-btn-row mt-2">
            <v-btn size="small" variant="tonal" :loading="busy" @click="search">搜索局域网</v-btn>
            <v-btn size="small" variant="tonal" :loading="busy" :disabled="!host.trim()" @click="connect">连接测试</v-btn>
            <v-btn size="small" variant="text" @click="configure">保存地址</v-btn>
          </div>
          <div class="m-hint">默认端口 1016。也可以在电脑端用 LocalSend 直接发送谱面；这里由手机主动发送并等待回传。</div>
        </div>
      </div>

      <!-- 发现的电脑 -->
      <div class="m-section">
        <div class="m-section__head"><div class="m-section__title">发现的电脑</div></div>
        <div class="m-section__body">
          <div v-if="!devices.length" class="m-muted">点「搜索局域网」或手动填写电脑 IP 后点「连接测试」</div>
          <div
            v-for="d in devices"
            :key="d.ip + ':' + d.port"
            class="m-list-row"
            :class="{ 'm-list-row--active': host === d.ip && port === String(d.port) }"
            style="cursor: pointer"
            @click="selectDevice(d)"
          >
            <div style="flex: 1; min-width: 0">
              <div class="text-body-2">{{ d.alias }}</div>
              <div class="m-muted">{{ d.ip }}:{{ d.port }} · {{ d.protocol }}</div>
            </div>
            <span v-if="host === d.ip && port === String(d.port)" class="text-caption" style="color: #a78bfa">已选择</span>
          </div>
        </div>
      </div>

      <!-- 集群渲染 -->
      <div v-if="store.extend.cluster" class="m-section">
        <div class="m-section__head"><div class="m-section__title">集群渲染（作为工作节点）</div></div>
        <div class="m-section__body">
          <div class="m-grid">
            <div class="m-field m-field--wide">
              <div class="m-field__label">主节点地址</div>
              <div class="m-field__control m-field__control--grow">
                <v-text-field v-model="clusterUrl" density="compact" variant="outlined" hide-details placeholder="http://192.168.1.10:1017" />
              </div>
            </div>
          </div>
          <div class="m-btn-row mt-2">
            <v-btn size="small" :variant="clusterRunning ? 'tonal' : 'flat'" :color="clusterRunning ? undefined : 'primary'" :loading="clusterBusy" @click="toggleCluster">
              {{ clusterRunning ? '停止工作节点' : '作为工作节点连接' }}
            </v-btn>
            <span class="m-muted">
              {{ clusterStatus || '填写桌面端「集群渲染」主节点地址（如 http://192.168.1.10:1017），连接后本机接收任务并渲染回传' }}
            </span>
          </div>
        </div>
      </div>

      <!-- 要发送的谱面 -->
      <div class="m-section">
        <div class="m-section__head"><div class="m-section__title">要发送的谱面</div></div>
        <div class="m-section__body">
          <div class="m-btn-row">
            <v-btn size="small" variant="tonal" color="primary" @click="pickChart">选择谱面</v-btn>
            <span class="m-muted">{{ chartPath ? chartName : '未选择（.pez / .zip 谱面包或单文件谱面）' }}</span>
          </div>
        </div>
      </div>

      <!-- 收到的成片 -->
      <div class="m-section">
        <div class="m-section__head"><div class="m-section__title">收到的成片 · {{ store.outDir }}</div></div>
        <div class="m-section__body">
          <div v-if="!received.length" class="m-muted">电脑端回传的成片（.mp4）会保存到 {{ store.outDir }}</div>
          <div v-for="f in received" :key="f.path" class="m-list-row" style="cursor: pointer" @click="openFile(f.path)">
            <div style="flex: 1; min-width: 0">
              <div class="text-body-2">{{ f.name }}</div>
              <div class="m-muted">{{ f.displayPath }} · {{ formatSize(f.size) }}</div>
            </div>
            <span class="m-muted">点击打开</span>
          </div>
        </div>
      </div>
    </div>

    <div class="m-bottom">
      <span class="m-muted" style="flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap">
        {{ busy ? '处理中…' : message || '选择谱面并发送到电脑渲染' }}
      </span>
      <v-btn size="small" variant="flat" color="primary" :disabled="!canSend" :loading="busy" @click="send">
        发送并渲染
      </v-btn>
    </div>
  </div>
</template>
