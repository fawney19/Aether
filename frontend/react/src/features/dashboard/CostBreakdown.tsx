import { useMemo, useState } from 'react'
import type { ChartData } from 'chart.js'
import { useConsole } from '../../console/store'
import { costSeries, costParts } from '../../domain/costs'
import { displayMoney, percentOf } from '../../domain/report'
import { chartLimit } from '../../ui/trend'
import { Reading } from '../../ui/Motion'
import { useNumbers } from './Metrics'

type Daily = ChartData<'bar'>
type Providers = ChartData<'doughnut'>
type Props = { daily: Daily; providers: Providers | null; partial: boolean; empty: string }

const seriesColor = (i: number) => 'var(--cost-' + (i % 7) + ')'

/** The same datasets feed the classic charts and the landscape dashboard. */
export function CostBreakdown({ daily, providers, partial, empty }: Props) {
  const { tr } = useConsole()
  const { locale, compact } = useNumbers()
  const [selected, select] = useState<number>()
  const [pinned, pin] = useState<number>()
  const [preview, highlight] = useState<number>()
  const model = preview ?? pinned
  const { columns, peak } = useMemo(() => costSeries(daily), [daily])
  const limit = chartLimit(peak, 'cost')
  const parts = useMemo(() => costParts(providers), [providers])
  const last = columns.length - 1
  const index = Math.max(0, Math.min(selected ?? last, last))
  const day = columns[index]
  const money = (value: number | null) =>
    displayMoney({ value, status: value === null ? 'unknown' : 'known', currency: 'USD' }, locale)
  const tickStep = Math.max(1, Math.ceil(last / 5))
  const hasSeries = day && peak > 0
  const move = (target: HTMLElement, x: number) => {
    const bounds = target.getBoundingClientRect()
    if (bounds.width)
      select(Math.max(0, Math.min(last, Math.floor(((x - bounds.left) / bounds.width) * columns.length))))
  }
  return (
    <div className="cost-mix" data-split={!!providers || undefined}>
      {partial && (
        <p className="cost-warning">
          {tr('费用按已知金额小计，占比仅包含已知金额。', 'Totals and shares use known amounts only.')}
        </p>
      )}
      <section className="cost-models">
        <header>
          <h3>{tr('每日模型费用', 'Daily model cost')}</h3>
          {hasSeries && (
            <div>
              <span>
                {day.date}
                {partial && tr(' · 已知小计', ' · Known subtotal')}
              </span>
              <strong>
                <Reading value={money(day.total)} />
              </strong>
            </div>
          )}
        </header>
        {hasSeries ? (
          <>
            <div className="cost-chart">
              <div className="cost-scale" aria-hidden="true">
                {[limit, limit / 2, 0].map(value => (
                  <span key={value}>{value > 0 && value < 1 ? money(value) : '$' + compact(value)}</span>
                ))}
              </div>
              <div
                className="cost-plot"
                role="slider"
                tabIndex={0}
                aria-label={tr('逐日查看模型费用', 'Inspect daily model costs')}
                aria-valuemin={1}
                aria-valuemax={last + 1}
                aria-valuenow={index + 1}
                aria-valuetext={day.date + ' · ' + money(day.total)}
                onPointerMove={e => {
                  if (e.pointerType !== 'touch' || e.buttons) move(e.currentTarget, e.clientX)
                }}
                onPointerDown={e => move(e.currentTarget, e.clientX)}
                onKeyDown={event => {
                  const next = (
                    {
                      ArrowLeft: index - 1,
                      ArrowDown: index - 1,
                      ArrowRight: index + 1,
                      ArrowUp: index + 1,
                      Home: 0,
                      End: last,
                      PageUp: index + 7,
                      PageDown: index - 7,
                    } as Record<string, number>
                  )[event.key]
                  if (typeof next !== 'number') return
                  event.preventDefault()
                  select(Math.max(0, Math.min(last, next)))
                }}
              >
                {columns.map((column, i) => (
                  <div
                    className="cost-slot"
                    key={column.date + i}
                    data-current={i === index || undefined}
                    aria-hidden
                  >
                    <div className="cost-stack">
                      {column.values.map(
                        (value, j) =>
                          value !== null &&
                          value > 0 && (
                            <i
                              key={j}
                              data-dim={(model !== undefined && model !== j) || undefined}
                              style={{ height: (100 * value) / limit + '%', backgroundColor: seriesColor(j) }}
                            />
                          ),
                      )}
                    </div>
                    {column.total === null && <span className="cost-missing">–</span>}
                    {(i === 0 || i === last || (i % tickStep === 0 && last - i >= tickStep * 0.66)) && (
                      <span className="cost-tick" title={column.date}>
                        {column.date}
                      </span>
                    )}
                  </div>
                ))}
              </div>
            </div>
            <div className="cost-legend" onPointerLeave={() => highlight(undefined)}>
              {day.values.map((value, i) => (
                <button
                  type="button"
                  key={i}
                  aria-pressed={pinned === i}
                  onFocus={e => {
                    if (e.currentTarget.matches(':focus-visible')) highlight(i)
                  }}
                  onBlur={() => highlight(undefined)}
                  onPointerEnter={e => {
                    if (e.pointerType === 'mouse') highlight(i)
                  }}
                  onClick={() => {
                    highlight(undefined)
                    pin(pinned === i ? undefined : i)
                  }}
                >
                  <i style={{ backgroundColor: seriesColor(i) }} />
                  <span>{daily.datasets[i].label}</span>
                  <b>{value == null ? tr('未知', 'Unknown') : money(value)}</b>
                </button>
              ))}
            </div>
          </>
        ) : (
          <p className="report-empty">{empty}</p>
        )}
      </section>
      {providers && (
        <section className="cost-providers">
          <header>
            <h3>{tr('提供商费用分布', 'Cost by provider')}</h3>
            <small>{partial ? tr('已知金额占比', 'Known cost share') : tr('费用占比', 'Cost share')}</small>
          </header>
          {parts.length > 0 ? (
            <ul>
              {parts.map((part, i) => (
                <li key={i}>
                  <span>{part.name}</span>
                  <strong>{money(part.amount)}</strong>
                  <span>{percentOf(part.fraction, locale)}</span>
                  <div aria-hidden>
                    <i style={{ width: part.fraction * 100 + '%', backgroundColor: seriesColor(i) }} />
                  </div>
                </li>
              ))}
            </ul>
          ) : (
            <p className="report-empty">{empty}</p>
          )}
        </section>
      )}
    </div>
  )
}
