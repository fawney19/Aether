import { Reading } from '../ui/Motion'
import { useState, type ReactNode } from 'react'
import { ArrowUpRight, RefreshCw } from 'lucide-react'
import { useConsole } from '../console/store'
import { PlainButton, NavLink, HeroCard, Chip, Button, Hint } from '../ui/Controls'
import { ScenePicker } from '../brand/ScenePicker'
import { Sky } from '../brand/Ambient'
import { resolveSkin } from '../skins/registry'
import { statusTone, type StatusTone } from './status'

export function PageTitle({
  title,
  details,
  children,
  hero = false,
  scenes = false,
}: {
  title?: string
  details?: ReactNode
  children?: ReactNode
  hero?: boolean
  scenes?: boolean
}) {
  const { info, options } = useConsole()
  const illustration = hero && resolveSkin(options.skin).header === 'panorama'
  return (
    <header className={illustration ? 'page-title illustrated' : 'page-title'}>
      {illustration && (
        <>
          {scenes ? <ScenePicker /> : <Sky theme={options.theme} />}
          <div className="shade" />
        </>
      )}
      <div className="page-heading">
        <h1>{title ?? info.title}</h1>
        {details && <p>{details}</p>}
      </div>
      {children && <div className="actions">{children}</div>}
    </header>
  )
}
export function Card({
  title,
  aside,
  children,
  flush = false,
}: {
  title?: ReactNode
  aside?: ReactNode
  children: ReactNode
  flush?: boolean
}) {
  return (
    <HeroCard render={props => <section {...props} />} className={'react-card' + (flush ? ' flush' : '')}>
      {(title || aside) && (
        <div className="block-header">
          <h2>{title}</h2>
          {aside}
        </div>
      )}
      {children}
    </HeroCard>
  )
}
export function StatStrip({
  data,
  markStatuses = false,
}: {
  data: Array<[string, ReactNode, ReactNode?]>
  markStatuses?: boolean
}) {
  return (
    <div className="stat-strip" data-count={data.length}>
      {data.map(([label, value, sub]) => {
        const tone = markStatuses ? statusTone(label) : 'plain'
        return (
          <div key={label}>
            <span data-status-tone={tone === 'plain' ? undefined : tone}>{label}</span>
            <strong>
              {typeof value === 'number' || typeof value === 'string' ? <Reading value={value} /> : value}
            </strong>
            {sub && <small>{sub}</small>}
          </div>
        )
      })}
    </div>
  )
}
export function Badge({
  children,
  tone = 'plain',
  marked = false,
}: {
  children: ReactNode
  tone?: StatusTone
  marked?: boolean
}) {
  return (
    <Chip className={'tag ' + tone} data-status-tone={marked ? tone : undefined}>
      {children}
    </Chip>
  )
}
export function Status({ value, children }: { value: string; children?: ReactNode }) {
  return (
    <Badge tone={statusTone(value)} marked>
      {children ?? value}
    </Badge>
  )
}
export function Refresh({ onRefresh, loading }: { onRefresh: () => Promise<void>; loading?: boolean }) {
  const [pending, setPending] = useState(false)
  const { tr } = useConsole()
  const busy = pending || loading
  return (
    <Hint text={tr('刷新', 'Refresh')}>
      <PlainButton
        type="button"
        aria-label={tr('刷新', 'Refresh')}
        className="tools-icon"
        disabled={busy}
        onPress={async () => {
          setPending(true)
          try {
            await onRefresh()
          } finally {
            setPending(false)
          }
        }}
      >
        <RefreshCw size={16} className={busy ? 'loader' : ''} />
      </PlainButton>
    </Hint>
  )
}
export function ViewLink({ path, children }: { path: string; children: ReactNode }) {
  return (
    <NavLink className="minor-link" href={path}>
      {children}
      <ArrowUpRight size={14} />
    </NavLink>
  )
}
export function Blank({ children, reset }: { children?: ReactNode; reset?: () => void }) {
  const { tr } = useConsole()
  return (
    <div className="blank">
      <p>{children ?? tr('暂无数据', 'No records')}</p>
      {reset && <Button onPress={reset}>{tr('清除筛选', 'Clear filters')}</Button>}
    </div>
  )
}
