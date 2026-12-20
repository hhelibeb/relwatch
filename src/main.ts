import { createApp } from 'vue'
import { createPinia } from 'pinia'
import App from './App.vue'
import ReleaseDetailWindow from './ReleaseDetailWindow.vue'
import './style.css'
import { installGlobalErrorHandlers } from './api/report-error'

const windowKind = new URLSearchParams(window.location.search).get('window')
const RootComponent = windowKind === 'release-detail' ? ReleaseDetailWindow : App

const app = createApp(RootComponent)
app.use(createPinia())
// 全局错误兜底必须先于 mount：挂载/首渲染期的异常也要能被捕获上报
installGlobalErrorHandlers(app)
app.mount('#app')
