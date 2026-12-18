import { useState } from 'react'
import { Ellipsis, type LucideIcon } from 'lucide-react'
import { Flyout, PlainButton } from '../ui/Controls'

export type MenuAction = {
  label: string
  icon: LucideIcon
  run: () => void
  disabled?: boolean
  danger?: boolean
}

// A single secondary menu keeps destructive actions out of the primary click path.
export function ActionMenu({ label, items }: { label: string; items: MenuAction[] }) {
  const [open, setOpen] = useState(false)
  if (!items.length) return null
  return (
    <Flyout
      label={label}
      className="secondary-actions"
      open={open}
      onChange={setOpen}
      trigger={<Ellipsis size={18} aria-hidden />}
    >
      {items.map(({ label, icon: Icon, run, disabled, danger }) => (
        <PlainButton
          key={label}
          className="secondary-item"
          disabled={disabled}
          data-danger={danger || undefined}
          onPress={() => {
            setOpen(false)
            run()
          }}
        >
          <Icon size={15} aria-hidden />
          {label}
        </PlainButton>
      ))}
    </Flyout>
  )
}
