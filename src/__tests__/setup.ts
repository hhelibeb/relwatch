import { afterEach, beforeEach } from 'vitest'
import { createPinia, setActivePinia } from 'pinia'
import { PiniaColada } from '@pinia/colada'
import { config } from '@vue/test-utils'
import { closeAllContextMenus, endTransientUiInvalidation } from '../composables/contextMenuBus'
import { PINIA_COLADA_OPTIONS } from '../stores/colada'

beforeEach(() => {
  const pinia = createPinia()
  setActivePinia(pinia)
  config.global.plugins = [pinia, [PiniaColada, PINIA_COLADA_OPTIONS]]
})

afterEach(() => {
  closeAllContextMenus()
  endTransientUiInvalidation()
})
