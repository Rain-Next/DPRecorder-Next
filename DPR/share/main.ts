import '../src/design/tokens.css';
import '../src/design/config.css';
import './share.css';

import { createApp } from 'vue';
import { createVuetify } from 'vuetify';
import * as directives from 'vuetify/directives';
import { aliases, mdi } from 'vuetify/iconsets/mdi';
import 'vuetify/styles';
import '@mdi/font/css/materialdesignicons.css';
import { DeepDark } from '../src/theme';
import { applyPhiTheme } from '../src/design/theme';
import ShareApp from './ShareApp.vue';

applyPhiTheme();
const vuetify = createVuetify({
  directives,
  aliases,
  icons: { defaultSet: 'mdi', aliases, sets: { mdi } },
  theme: { defaultTheme: 'DeepDark', themes: { DeepDark } },
});

createApp(ShareApp).use(vuetify).mount('#app');
