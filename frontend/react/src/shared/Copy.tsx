import { useConsole } from '../console/store'
import { useState } from 'react'
import { useConfirmation } from '../ui/Motion'
import { Check, Copy as CopyIcon } from 'lucide-react'
import { PlainButton, Input, Hint } from '../ui/Controls'
import { Panel, useNotify } from '../ui/Feedback'

export function Copy({ value, label = '复制' }: { value: string; label?: string }) {
  const { tr } = useConsole()
  const notify = useNotify()
  const [done, confirm] = useConfirmation(value)
  const [failed, setFailed] = useState(false)
  return (
    <>
      <Hint text={done ? tr('已复制', 'Copied') : label}>
        <PlainButton
          type="button"
          aria-label={label}
          className="tools-icon copy-value"
          data-done={done || undefined}
          onPress={async () => {
            try {
              await navigator.clipboard.writeText(value)
              confirm()
              notify({ message: tr('已复制', 'Copied') })
            } catch {
              setFailed(true)
            }
          }}
        >
          {done ? <Check size={16} /> : <CopyIcon size={15} />}
        </PlainButton>
      </Hint>
      <Panel
        title={tr('复制内容', 'Copy')}
        description={tr(
          '浏览器未允许自动复制，可选中下方内容复制。',
          'Select the text below to copy it manually.',
        )}
        modal
        open={failed}
        onChange={setFailed}
      >
        <Input
          aria-label={label}
          className="text-field"
          value={value}
          readOnly
          onFocus={e => e.target.select()}
        />
      </Panel>
    </>
  )
}
