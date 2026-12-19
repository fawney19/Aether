import { useEffect, useRef, useState } from 'react'
import { GripVertical, Pencil } from 'lucide-react'
import { useConsole } from '../../console/store'
import type { DirectoryModel, ProviderEntry } from './types'

// Pass native events to the existing pointer-capture and keyboard sort handlers.
// React's delegated listener would otherwise make the root the drag target.
export function Reorder({ entry, m }: { entry: ProviderEntry; m: DirectoryModel }) {
  const ref = useRef<HTMLButtonElement>(null)
  const { tr } = useConsole()
  const { id, name } = entry.provider
  const { drag, reorder, loading, canChange } = m
  useEffect(() => {
    const handle = ref.current
    const grab = (event: PointerEvent) => drag(id, event)
    const move = (event: KeyboardEvent) => reorder(id, event)
    handle?.addEventListener('pointerdown', grab)
    handle?.addEventListener('keydown', move)
    return () => {
      handle?.removeEventListener('pointerdown', grab)
      handle?.removeEventListener('keydown', move)
    }
  }, [id, drag, reorder])
  return (
    <button
      ref={ref}
      type="button"
      className="ranking-grip"
      disabled={loading || !canChange}
      aria-label={`${tr('调整优先级', 'Reorder')} · ${name}`}
      aria-keyshortcuts="ArrowUp ArrowDown"
      title={tr('拖动或用方向键排序', 'Drag or use the arrow keys to reorder')}
    >
      <GripVertical size={15} />
    </button>
  )
}

export function Rank({ entry, m }: { entry: ProviderEntry; m: DirectoryModel }) {
  const { tr, canOperateAdmin } = useConsole()
  const [editing, edit] = useState(false)
  const [invalid, warn] = useState(false)
  const ref = useRef<HTMLButtonElement>(null)
  const disabled = !canOperateAdmin || !m.canChange || m.loading
  const name = `${tr('组内优先级', 'Group priority')} · ${entry.provider.name}`
  useEffect(() => {
    edit(false)
    warn(false)
  }, [disabled, entry.rank, entry.provider.id])
  const locked = useRef(false)
  function finish(field: HTMLInputElement, restore = false) {
    if (locked.current || disabled) return
    const n = field.valueAsNumber
    if (!Number.isInteger(n) || n < 0 || n > 2147483647) {
      warn(true)
      return
    }
    locked.current = true
    if (entry.rank !== n) m.priority(entry.provider.id, n)
    edit(false)
    if (restore) requestAnimationFrame(() => ref.current?.focus())
  }
  if (editing && !disabled)
    return (
      <div className="rank-edit">
        <input
          aria-label={name}
          autoFocus
          defaultValue={entry.rank}
          type="number"
          min="0"
          max="2147483647"
          step="1"
          onFocus={e => e.target.select()}
          onBlur={e => finish(e.currentTarget)}
          aria-invalid={invalid}
          onChange={() => warn(false)}
          onKeyDown={e => {
            if (e.key === 'Enter') {
              e.preventDefault()
              finish(e.currentTarget, true)
            }
            if (e.key === 'Escape') {
              locked.current = true
              edit(false)
              requestAnimationFrame(() => ref.current?.focus())
            }
          }}
        />
        {invalid && (
          <small role="alert">
            {tr('请输入 0 至 2147483647 的整数', 'Use a whole number from 0 to 2147483647')}
          </small>
        )}
      </div>
    )
  return (
    <button
      ref={ref}
      type="button"
      className="rank-value"
      aria-label={name}
      disabled={disabled}
      onClick={() => {
        locked.current = false
        warn(false)
        edit(true)
      }}
    >
      {entry.rank}
      {!disabled && <Pencil size={12} />}
    </button>
  )
}
