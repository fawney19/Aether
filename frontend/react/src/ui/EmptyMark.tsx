import type { LucideIcon } from 'lucide-react'

export function EmptyMark({ icon: Icon, error = false }: { icon: LucideIcon; error?: boolean }) {
  return (
    <span className="empty-mark" aria-hidden data-error={error || undefined}>
      <span>
        <Icon size={26} strokeWidth={1.5} />
      </span>
    </span>
  )
}
