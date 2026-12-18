import { createApp, h, nextTick, ref } from 'vue'
import { describe, expect, it } from 'vitest'
import { createI18n, translate } from '@/i18n'
import UserActionButtons from '../UserActionButtons.vue'

describe('User controls', () => {
  it.each([false, true])('updates read-only actions when role changes (mobile %s)', async (mobile) => {
    const root = document.createElement('div')
    const canOperate = ref(false)
    const app = createApp(() => h(UserActionButtons, {
      isActive: true,
      canOperateAdmin: canOperate.value,
      mobile,
    }))
    app.use(createI18n())
    app.mount(root)
    const titles = () => Array.from(root.querySelectorAll('button'), item => item.title)
    try {
      expect(titles()).toEqual(['API Keys'])
      canOperate.value = true
      await nextTick()
      expect(titles()).toContain(translate('ui.deleteUser'))
      expect(titles()).toContain(translate('ui.disableUser'))
      canOperate.value = false
      await nextTick()
      expect(titles()).toEqual(['API Keys'])
    } finally {
      app.unmount()
    }
  })
})
