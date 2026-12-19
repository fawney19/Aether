import { useMemo } from 'react'
import { resolveSkin } from '../../skins/registry'
import { ChevronDown, ChevronUp, CircleAlert } from 'lucide-react'
import { useConsole } from '../../console/store'
import { NavLink, Segments } from '../../ui/Controls'
import { ViewLink, StatStrip } from '../../shared/Structure'
import { PageControls } from '../../shared/ServerTable'
import { Trend } from '../../shared/Trend'
import { CountLink, Price, useNumbers } from './Metrics'
import {
  drillPath,
  failureFocus,
  scopeName,
  percentOf,
  success,
  reportRows,
  orderRows,
  rowPath,
  type PeriodReport,
  reportView,
  type ReportLocation,
  type ReportSort,
} from '../../domain/report'
import type { DailyPoint } from '../../ui/trend'
import '../../styles/report.css'

function Breakdown({ report, query, onView }: { report: PeriodReport } & ReportLocation) {
  const { tr } = useConsole()
  const { locale, count } = useNumbers()
  const { dimension, sort, direction, page, pageSize } = reportView(
    query,
    true,
    report.summary.failed_request_count > 0,
  )
  const groups = [
    { id: 'provider', label: tr('提供商', 'Provider') },
    { id: 'model', label: tr('模型', 'Model') },
    { id: 'date', label: tr('日期', 'Date') },
  ] as const
  const rows = useMemo(() => reportRows(report, dimension), [report, dimension])
  const ordered = useMemo(() => orderRows(rows, sort, direction), [rows, sort, direction])
  const title = groups.find(g => g.id === dimension)?.label ?? groups[0].label
  const headings = [
    { key: 'requests', label: tr('请求量', 'Requests') },
    { key: 'failed', label: tr('失败', 'Failed') },
    { key: 'success', label: tr('成功率', 'Success') },
    { key: 'amount', label: tr('应计金额', 'Billable') },
  ] as const
  const current = Math.max(1, Math.min(Math.ceil(ordered.length / pageSize), page))
  const sortBy = (column: ReportSort) => {
    onView({
      order_by: column,
      order: sort === column && direction === 'descending' ? 'asc' : undefined,
      report_page: undefined,
    })
  }
  const header = (column: ReportSort, label: string) => {
    const Arrow = direction === 'descending' ? ChevronDown : ChevronUp
    return (
      <th
        key={column}
        scope="col"
        aria-sort={sort === column ? direction : undefined}
        data-rate={column === 'requests' ? tr('成功率', 'Success') : undefined}
      >
        <button type="button" onClick={() => sortBy(column)}>
          {label}
          {sort === column && <Arrow aria-hidden size={13} />}
        </button>
      </th>
    )
  }
  return (
    <section className="period-breakdown">
      <header>
        <h3>
          {tr('请求分布', 'Breakdown')} <small>{count(rows.length)}</small>
        </h3>
        <Segments
          label={tr('分组维度', 'Group by')}
          value={dimension}
          options={groups}
          onChange={value =>
            onView({
              group_by: value === 'provider' ? undefined : value,
              order_by: undefined,
              order: undefined,
              report_page: undefined,
            })
          }
        />
      </header>
      {rows.length ? (
        <>
          <div className="report-grid-wrap">
            <table className="report-grid">
              <thead>
                <tr>
                  {dimension === 'date' ? header('date', title) : <th scope="col">{title}</th>}
                  {headings.map(h => header(h.key, h.label))}
                </tr>
              </thead>
              <tbody>
                {ordered.slice((current - 1) * pageSize, current * pageSize).map(row => {
                  const name = row.name || tr('未标识', 'Unidentified')
                  const link = rowPath(row)
                  const successLabel = percentOf(row.terminal ? row.success / row.terminal : null, locale)
                  return (
                    <tr key={row.key}>
                      <th scope="row">
                        {link ? (
                          <NavLink href={link} aria-label={`${tr('查看请求', 'View requests')} · ${name}`}>
                            {name}
                          </NavLink>
                        ) : (
                          name
                        )}
                      </th>
                      <td data-rate={successLabel}>{count(row.requests)}</td>
                      <td>
                        {row.failed > 0 ? (
                          <CountLink
                            name={`${name} · ${tr('失败请求', 'Failed requests')}`}
                            label={count(row.failed)}
                            path={rowPath(row, true)}
                            warning
                          />
                        ) : (
                          count(row.failed)
                        )}
                      </td>
                      <td title={`${count(row.success)} / ${count(row.terminal)}`}>{successLabel}</td>
                      <td>
                        <Price exact amount={row.amount} />
                      </td>
                    </tr>
                  )
                })}
              </tbody>
            </table>
          </div>
          <PageControls
            pending={false}
            pages={{
              current,
              pageSize,
              total: ordered.length,
              goToPage: page => onView({ report_page: page === 1 ? undefined : String(page) }),
              resize: size =>
                onView({ report_size: size === 10 ? undefined : String(size), report_page: undefined }),
            }}
          />
        </>
      ) : (
        <p className="report-empty">
          {tr('当前时段没有这个维度的明细。', 'No details for this dimension in the selected period.')}
        </p>
      )}
    </section>
  )
}

function FailureSummary({ report }: { report: PeriodReport }) {
  const { tr, options } = useConsole()
  const { locale, count } = useNumbers()
  const focus = useMemo(() => failureFocus(report), [report])
  if (!focus) return null
  const name = focus.provider
  const failed = count(focus.failed)
  const all = count(focus.totalFailed)
  const share = percentOf(focus.share, locale)
  if (resolveSkin(options.skin).dashboard === 'landscape') {
    const portion = focus.failed / focus.totalFailed
    return (
      <aside className="failure-summary share-comparison">
        <header>
          <h3>{tr('失败分布', 'Failure breakdown')}</h3>
          <strong>{name}</strong>
        </header>
        <div className="share-row">
          <span>{tr('请求占比', 'Share of traffic')}</span>
          <b>{share}</b>
          <div aria-hidden>
            <i style={{ width: `${focus.share * 100}%` }} />
          </div>
        </div>
        <div className="share-row incident">
          <span>{tr('失败占比', 'Share of failures')}</span>
          <b>{percentOf(portion, locale)}</b>
          <div aria-hidden>
            <i style={{ width: `${portion * 100}%` }} />
          </div>
        </div>
        <p>
          {tr(
            `全站 ${all} 次失败中，${failed} 次来自该提供商。`,
            `${failed} of ${all} failures were on this provider.`,
          )}
        </p>
        <ViewLink path={focus.path}>{tr(`查看这 ${failed} 次失败`, `Inspect ${failed} failures`)}</ViewLink>
      </aside>
    )
  }
  return (
    <div className="failure-summary">
      <p>
        <strong>{name}</strong>
        {tr(
          ` 处理了 ${share} 的请求。全站 ${all} 次失败中，有 ${failed} 次来自该提供商。`,
          ` handled ${share} of requests and accounted for ${failed} of ${all} failures.`,
        )}
      </p>
      <ViewLink path={focus.path}>{tr(`查看这 ${failed} 次失败`, `Inspect ${failed} failures`)}</ViewLink>
    </div>
  )
}

export function PeriodAnalysis({
  report,
  trend,
  loading,
  query,
  onView,
}: ReportLocation & {
  report: PeriodReport | null
  trend: DailyPoint[]
  loading: boolean
}) {
  const { tr } = useConsole()
  const { locale, count, compact, time, stamp } = useNumbers()
  if (loading || !report)
    return (
      <div role="status" className="report-empty">
        {tr('正在读取时段数据…', 'Loading this period…')}
      </div>
    )
  const { summary: s, range, coverage } = report
  const records = (status?: 'failed' | 'cancelled' | 'active') => drillPath('/admin/usage', range, { status })
  const when = scopeName(range, locale)
  const gaps = !!coverage.unrecoverable_bucket_count
  const dailyOnly = !s.request_count && report.days.some(day => day.request_count > 0)
  const exhausted = !s.request_count && !dailyOnly
  const notices = []
  if (dailyOnly)
    notices.push(
      tr(
        '时段汇总为零，但每日明细中有请求。请核对使用记录。',
        'The period total is zero, but daily data includes requests. Check the request records.',
      ),
    )
  if (gaps)
    notices.push(
      tr(
        '部分历史记录缺失，以下只统计可读取的数据。',
        'Some history is missing. Only available records are counted.',
      ),
    )
  if (coverage.usage_available_count < coverage.request_count)
    notices.push(
      `${tr('有用量数据 ', 'Usage reported ') + count(coverage.usage_available_count)} / ${count(
        coverage.request_count,
      )}`,
    )
  if (coverage.pricing_available_count < coverage.request_count)
    notices.push(
      `${tr('已知价格 ', 'Priced ') + count(coverage.pricing_available_count)} / ${count(
        coverage.request_count,
      )}`,
    )
  if (coverage.settled_count < coverage.request_count)
    notices.push(
      `${tr('已结算 ', 'Settled ') + count(coverage.settled_count)} / ${count(coverage.request_count)}`,
    )
  return (
    <section className="report-period" aria-label={tr('时段分析', 'Period analysis')}>
      <div className="report-toolbar">
        <div>
          <strong>{when}</strong>
          <small>
            {tr('更新于 ', 'Updated ')}
            {stamp(report.generatedAt, range.timezone)}
          </small>
        </div>
        <div>
          <ViewLink path={records()}>{tr('使用记录', 'Requests')}</ViewLink>
          <ViewLink path={drillPath('/admin/operations', range)}>{tr('分析性能', 'Performance')}</ViewLink>
          <ViewLink path={drillPath('/admin/cost-analysis', range)}>{tr('成本分析', 'Costs')}</ViewLink>
        </div>
      </div>
      {notices.length > 0 && (
        <div className="report-coverage">
          <CircleAlert size={15} aria-hidden />
          {notices.join(' · ')}
        </div>
      )}
      {exhausted ? (
        <p className="report-empty">
          {gaps
            ? tr('当前时段没有可核实的请求数据。', 'No verifiable data for this range.')
            : tr('此时段内没有请求，试试其他日期。', 'No requests during this period. Try other dates.')}
        </p>
      ) : (
        <>
          <StatStrip
            data={[
              [
                tr('请求量', 'Requests'),
                <CountLink
                  name={tr('查看时段请求', 'View period requests')}
                  label={count(s.request_count)}
                  path={records()}
                />,
                s.in_flight_request_count ? (
                  <NavLink href={records('active')}>
                    {tr('进行中 ', 'In progress ')}
                    {count(s.in_flight_request_count)}
                  </NavLink>
                ) : (
                  tr('无进行中请求', 'None in progress')
                ),
              ],
              [
                tr('成功率', 'Success rate'),
                percentOf(success(s), locale),
                <span
                  title={tr(
                    '已结束请求包括成功、失败和取消。进行中的请求不计入成功率。',
                    'Finished requests include successes, failures and cancellations. In-flight requests are excluded.',
                  )}
                >
                  {tr('成功 ', 'Succeeded ')}
                  {count(s.success_rate.numerator)} · {tr('已结束 ', 'Finished ')}
                  {count(s.success_rate.denominator)}
                </span>,
              ],
              [
                tr('失败请求', 'Failures'),
                <CountLink
                  name={tr('仅查看失败请求', 'See failed requests')}
                  path={s.failed_request_count ? records('failed') : null}
                  label={count(s.failed_request_count)}
                  warning
                />,
                s.cancelled_request_count ? (
                  <NavLink href={records('cancelled')}>
                    {tr('已取消 ', 'Cancelled ')}
                    {count(s.cancelled_request_count)}
                  </NavLink>
                ) : (
                  tr('无取消请求', 'None cancelled')
                ),
              ],
              [
                tr('Token 总量', 'Total tokens'),
                <span title={count(s.total_tokens)}>{compact(s.total_tokens)}</span>,
                tr('平均响应 ', 'Avg response ') + time(s.latency_ms.avg),
              ],
              [
                tr('应计金额', 'Billable'),
                <Price amount={s.billable_amount} />,
                tr('按请求发起时间', 'By request start time'),
              ],
            ]}
          />
          <FailureSummary report={report} />
          {trend.length > 1 && (
            <Trend
              series={trend}
              metric={reportView(query).field}
              onMetric={field => onView({ metric: field === 'requests' ? undefined : field })}
              detailPath={(index, field) => {
                const day = report.days[index]
                return day
                  ? drillPath('/admin/usage', day.range, {
                      status: field === 'failed' ? 'failed' : undefined,
                    })
                  : undefined
              }}
            />
          )}
          <Breakdown key={when} report={report} query={query} onView={onView} />
        </>
      )}
    </section>
  )
}
