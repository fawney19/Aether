import { useId, useMemo, useState } from 'react'
import { useConsole } from '../console/store'
import { Segments } from '../ui/Controls'
import { motion } from 'motion/react'
import { timing, useTiming } from '../ui/Timing'
import { ViewLink } from './Structure'
import { Reading } from '../ui/Motion'
import { chartSeries, type DailyPoint, type Dimension } from '../ui/trend'
import '../styles/trend.css'

export function Trend({
  series,
  detailPath,
  metric,
  onMetric,
}: {
  metric?: Dimension
  onMetric?: (field: Dimension) => void
  series: DailyPoint[]
  detailPath?: (index: number, field: Dimension) => string | undefined
}) {
  const { tr, lang } = useConsole()
  const { ease, rate } = useTiming()
  const transition = { duration: (timing.panel * rate) / 1000, ease }
  const [selected, select] = useState<Dimension>('requests')
  const [position, hover] = useState<number>()
  const id = 'trend' + useId().replace(/[^a-zA-Z0-9]/g, '')
  const options: { id: Dimension; label: string }[] = [
    { id: 'requests', label: tr('请求量', 'Requests') },
    ...(series.some(row => row.failed !== undefined)
      ? [{ id: 'failed' as const, label: tr('失败', 'Failed') }]
      : []),
    ...(series.some(row => row.cost !== undefined)
      ? [{ id: 'cost' as const, label: tr('费用', 'Cost') }]
      : []),
    { id: 'tokens', label: 'Token' },
    { id: 'response', label: tr('平均响应', 'Avg response') },
  ]
  const field = options.find(o => o.id === (metric ?? selected))?.id ?? 'requests'
  const { points, limit, paths } = useMemo(() => chartSeries(series, field), [series, field])
  const axis = useMemo(() => series.map(row => row.label).join('|'), [series])
  const [count, compact, money] = useMemo(() => {
    const locale = lang === 'zh' ? 'zh-CN' : 'en-US'
    return [
      new Intl.NumberFormat(locale, { maximumFractionDigits: 2 }),
      new Intl.NumberFormat(locale, { notation: 'compact', maximumFractionDigits: 1 }),
      new Intl.NumberFormat(locale, {
        style: 'currency',
        currency: 'USD',
        currencyDisplay: 'narrowSymbol',
        minimumFractionDigits: 2,
        maximumFractionDigits: 8,
      }),
    ]
  }, [lang])
  if (series.length < 2) return null
  const last = series.length - 1
  function pointAt(plot: HTMLElement, clientX: number) {
    const box = plot.getBoundingClientRect()
    if (box.width > 0)
      hover(Math.min(last, Math.max(0, Math.round((last * (clientX - box.left)) / box.width))))
  }
  const index = Math.min(last, position ?? last)
  const row = series[index]
  const point = points[index]
  const name = options.find(o => o.id === field)!.label
  const ms = field === 'response'
  const showUnit = ms && point.value != null
  const display = point.value == null ? '—' : (field === 'cost' ? money : count).format(point.value)
  const path = detailPath?.(index, field)
  const axisLabel = (n: number) => (field === 'cost' ? money.format(n) : compact.format(n))
  const aria = row.label + ' · ' + name + ' ' + display + (showUnit ? ' ms' : '')
  const x = point.x / 10 + '%'
  const labelCount = Math.min(7, series.length)
  const ticks = Array.from(
    new Set(Array.from({ length: labelCount }, (_, i) => Math.round((i * last) / (labelCount - 1)))),
  )
  return (
    <section className="trend" data-field={field} aria-label={tr('每日趋势', 'Daily trend')}>
      <div className="trend-heading">
        <div className="trend-value">
          <span>{row.label}</span>
          <strong>
            <Reading value={display} />
          </strong>
          <small>{showUnit ? 'ms' : name}</small>
          {path && (
            <ViewLink path={path}>
              {field === 'failed' ? tr('当日失败记录', 'Day’s failures') : tr('当日记录', 'Day’s requests')}
            </ViewLink>
          )}
        </div>
        <Segments
          label={tr('每日趋势指标', 'Daily metric')}
          value={field}
          options={options}
          onChange={onMetric ?? select}
        />
      </div>
      {paths.length === 0 ? (
        <div className="trend-unavailable">
          {tr('该时段没有这项指标的观测值。', 'No readings for this period.')}
        </div>
      ) : (
        <div className="trend-plot">
          <div className="trend-scale" aria-hidden>
            <span>{axisLabel(limit)}</span>
            <span>{axisLabel(limit / 2)}</span>
            <span>0</span>
          </div>
          <div
            className="trend-chart"
            role="slider"
            tabIndex={0}
            aria-label={tr('逐日查看', 'Browse by date')}
            aria-valuemin={1}
            aria-valuenow={index + 1}
            aria-valuemax={last + 1}
            aria-valuetext={aria}
            onKeyDown={event => {
              const next = (
                {
                  ArrowLeft: index - 1,
                  ArrowRight: index + 1,
                  ArrowDown: index - 1,
                  ArrowUp: index + 1,
                  Home: 0,
                  End: last,
                  PageUp: index + 7,
                  PageDown: index - 7,
                } as Record<string, number>
              )[event.key]
              if (typeof next !== 'number') return
              event.preventDefault()
              hover(Math.min(last, Math.max(0, next)))
            }}
            onPointerMove={e => {
              if (e.pointerType === 'touch' && !e.buttons) return
              pointAt(e.currentTarget, e.clientX)
            }}
            onPointerDown={e => {
              pointAt(e.currentTarget, e.clientX)
            }}
            // Keep the selected day when the pointer or keyboard moves to its link.
          >
            <svg viewBox="0 -5 1000 110" preserveAspectRatio="none" aria-hidden>
              <defs>
                <linearGradient id={id} x1="0" x2="0" y1="0" y2="1">
                  <stop stopColor="currentColor" stopOpacity=".18" />
                  <stop offset="1" stopColor="currentColor" stopOpacity=".01" />
                </linearGradient>
              </defs>
              {[0, 50, 100].map(y => (
                <path
                  key={y}
                  stroke="var(--line)"
                  vectorEffect="non-scaling-stroke"
                  strokeDasharray={y === 100 ? 'none' : '3 5'}
                  d={'M0 ' + y + 'H1000'}
                />
              ))}
              {/* Only morph a continuous run with the same dates. A gap gets new geometry. */}
              <g key={axis} className="trend-line">
                {paths.map(
                  ({ d, area, single, from, to }) =>
                    !single && (
                      <g key={from + '-' + to}>
                        <motion.path
                          initial={false}
                          animate={{ d: area }}
                          transition={transition}
                          fill={'url(#' + id + ')'}
                        />
                        <motion.path
                          initial={false}
                          animate={{ d }}
                          transition={transition}
                          vectorEffect="non-scaling-stroke"
                          stroke="currentColor"
                          fill="none"
                          strokeWidth="2"
                          strokeLinejoin="round"
                        />
                      </g>
                    ),
                )}
              </g>
            </svg>
            {points.map(
              (p, i) =>
                p.y !== null &&
                (points.length <= 32 || (points[i - 1]?.y == null && points[i + 1]?.y == null)) && (
                  <i
                    key={i}
                    className="trend-dot"
                    style={{ left: p.x / 10 + '%', top: (p.y + 5) / 1.1 + '%' }}
                  />
                ),
            )}
            <div className="trend-cursor" style={{ left: x }} data-selected={position != null || undefined}>
              {point.y !== null && (
                <i key={index} className="trend-dot" style={{ top: (point.y + 5) / 1.1 + '%' }} />
              )}
            </div>
            <div className="trend-labels" aria-hidden>
              {ticks.map(i => (
                <span key={i} style={{ left: points[i].x / 10 + '%' }}>
                  {series[i].label}
                </span>
              ))}
            </div>
          </div>
        </div>
      )}
    </section>
  )
}
