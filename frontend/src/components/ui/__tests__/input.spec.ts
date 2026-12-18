import { createApp, h, nextTick, reactive } from 'vue'
import { describe, expect, it } from 'vitest'
import Input from '../input.vue'

describe('Input form attributes', () => {
  it('forwards each id and state only to the editable input including in masked mode', async () => {
    const fields = reactive({ type: 'password', id: 'new-key', disabled: true, masked: true })
    const root = document.createElement('div')
    const app = createApp({ render: () => h(Input, { ...fields, modelValue: 'example' }) })
    app.mount(root)
    try {
      expect(root.querySelectorAll('#new-key')).toHaveLength(1)
      const input = root.querySelector('input')!
      expect(input.id).toBe(fields.id)
      expect(input.disabled).toBe(true)
      expect(input.type).toBe('text')
      fields.id = 'edited-key'
      fields.disabled = false
      await nextTick()
      expect(input.id).toBe(fields.id)
      expect(input.disabled).toBe(false)
      fields.masked = false
      await nextTick()
      expect(root.querySelector('input')?.type).toBe('password')
      fields.type = 'url'
      await nextTick()
      expect(root.querySelector('input')?.type).toBe('url')
    } finally {
      app.unmount()
    }
  })
})
