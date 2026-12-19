import { useMemo } from 'react'
import { useConsole } from '../../console/store'
import { Reading } from '../../ui/Motion'
import { NavLink } from '../../ui/Controls'
import { ArrowUpRight } from 'lucide-react'
import { billable, displayMoney, type ReportRow } from '../../domain/report'
import type { OverviewAmount } from '@/api/overview'

export function useNumbers() {
  const { lang } = useConsole()
  return useMemo(() => {
    const locale = lang === 'zh' ? 'zh-CN' : 'en-US'
    const normal = new Intl.NumberFormat(locale, { maximumFractionDigits: 2 })
    const short = new Intl.NumberFormat(locale, { notation: 'compact', maximumFractionDigits: 2 })
    const count = (n: number | null | undefined) =>
      n == null || !Number.isFinite(n) ? '—' : normal.format(n)
    const compact = (n: number | null | undefined) => (n != null && n >= 1e5 ? short.format(n) : count(n))
    const time = (n: number | null | undefined) =>
      n == null || !Number.isFinite(n) ? '—' : n >= 1000 ? `${count(n / 1000)} s` : `${count(n)} ms`
    const stamp = (instant: string, zone: string) =>
      new Intl.DateTimeFormat(locale, {
        timeZone: zone,
        month: '2-digit',
        day: '2-digit',
        hour: '2-digit',
        minute: '2-digit',
        hourCycle: 'h23',
      }).format(new Date(instant))
    return { locale, count, compact, time, stamp }
  }, [lang])
}
export function PersonalPrice({ value }: { value: number | null | undefined }) {
  const { locale } = useNumbers()
  return value != null && Number.isFinite(value)
    ? displayMoney({ value, currency: 'USD', status: 'known' }, locale)
    : '—'
}
export function Price({
  amount,
  exact = false,
}: {
  amount: OverviewAmount | ReportRow['amount'] | null | undefined
  exact?: boolean
}) {
  const { tr } = useConsole()
  const { locale } = useNumbers()
  const parsed = amount && !('basis' in amount) ? amount : billable(amount)
  const note = {
    known: '',
    partial: tr('已知小计', 'Known subtotal'),
    estimated: tr('估算', 'Estimate'),
    'estimated-partial': tr('部分估算', 'Partial estimate'),
    unknown: tr('金额未知', 'Unknown'),
  }[parsed.status]
  const formatted = displayMoney(parsed, locale)
  return (
    <span className="report-price">
      {exact ? formatted : <Reading value={formatted} />}
      {note && <span className="report-note">{note}</span>}
    </span>
  )
}
export function CountLink({
  label,
  path,
  name,
  warning = false,
}: {
  label: string
  path?: string | null
  name: string
  warning?: boolean
}) {
  return path ? (
    <NavLink
      href={path}
      aria-label={`${name} · ${label}`}
      className="report-count"
      data-warning={warning || undefined}
    >
      <Reading value={label} />
      <ArrowUpRight size={13} aria-hidden />
    </NavLink>
  ) : (
    <span>
      <Reading value={label} />
    </span>
  )
}
