import { defineConfig } from 'vite';
import vue from '@vitejs/plugin-vue';
import vuetify from 'vite-plugin-vuetify';

// 浏览器链接分享页：独立构建到 dist-share，由 Rust / Kotlin 的 HTTP 服务静态托管。
// base 用相对路径，页面在 `/s/<token>/` 下打开时资源请求会落到 `/s/<token>/assets/...`。
export default defineConfig({
  root: 'share',
  base: './',
  plugins: [vue(), vuetify({ autoImport: true })],
  build: {
    outDir: '../dist-share',
    emptyOutDir: true,
  },
});
