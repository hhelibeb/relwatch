import { createApp } from 'vue'
import { createPinia } from 'pinia'
import { PiniaColada } from '@pinia/colada'
import App from './App.vue'
import ReleaseDetailWindow from './ReleaseDetailWindow.vue'
import TrayMenuWindow from './TrayMenuWindow.vue'
import './style.css'
import { installGlobalErrorHandlers } from './api/report-error'
import { PINIA_COLADA_OPTIONS } from './stores/colada'

const windowKind = new URLSearchParams(window.location.search).get('window')
const RootComponent =
  windowKind === 'release-detail'
    ? ReleaseDetailWindow
    : windowKind === 'tray-menu'
      ? TrayMenuWindow
      : App

const app = createApp(RootComponent)
const pinia = createPinia()
app.use(pinia)
app.use(PiniaColada, PINIA_COLADA_OPTIONS)
// 全局错误兜底必须先于 mount：挂载/首渲染期的异常也要能被捕获上报
installGlobalErrorHandlers(app)
app.mount('#app')
