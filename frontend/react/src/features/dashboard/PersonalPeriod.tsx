import { useMemo } from 'react'
import { useConsole } from '../../console/store'
import {
  identifiable,
  personalSummary,
  personalPath,
  type PersonalPeriod as Report,
  reportView,
  type ReportLocation,
} from '../../domain/report'
import { StatStrip, ViewLink } from '../../shared/Structure'
import { PageControls } from '../../shared/ServerTable'
import { Trend } from '../../shared/Trend'
import { NavLink } from '../../ui/Controls'
import { CountLink, PersonalPrice, useNumbers } from './Metrics'

/** Daily statistics for a single account. This endpoint has no provider or
 * failure breakdown. Use only the fields available to the signed-in user. */
export function PersonalPeriod({
  report,
  loading,
  query,
  onView,
}: { report: Report | null; loading: boolean } & ReportLocation) {
  const { tr } = useConsole()
  const { compact, count, locale, time } = useNumbers()
  const { page, pageSize, field } = reportView(query, false)
  const totals = useMemo(() => (report ? personalSummary(report) : null), [report])
  const trend = useMemo(() => {
    const dates = new Intl.DateTimeFormat(locale, { month: 'short', day: 'numeric', timeZone: 'UTC' })
    return (
      report?.daily_stats.map(day => ({
        label: dates.format(new Date(`${day.date}T00:00:00Z`)),
        requests: day.requests,
        tokens: day.tokens,
        cost: day.cost,
        response: day.requests > 0 && day.avg_response_time > 0 ? day.avg_response_time * 1000 : null,
      })) ?? []
    )
  }, [report, locale])
  const models = useMemo(
    () => [...(report?.model_summary ?? [])].sort((a, b) => b.cost - a.cost || b.requests - a.requests),
    [report],
  )
  if (loading || !report || !totals)
    return (
      <div role="status" className="report-empty">
        {tr('正在读取时段数据…', 'Loading this period…')}
      </div>
    )
  const { period } = report
  const selected =
    period.start_date === period.end_date ? period.start_date : `${period.start_date} – ${period.end_date}`
  const path = personalPath(report)
  const current = Math.max(1, Math.min(page, Math.ceil(models.length / pageSize)))
  return (
    <section className="report-period" aria-label={tr('个人用量分析', 'Personal usage analysis')}>
      <div className="report-toolbar">
        <div>
          <strong>
            {selected} · {report.timezone}
          </strong>
        </div>
        <ViewLink path={path}>{tr('查看使用记录', 'View requests')}</ViewLink>
      </div>
      {totals.requests === 0 ? (
        <p className="report-empty">
          {tr('此时段内没有请求，试试其他日期。', 'No requests during this period. Try other dates.')}
        </p>
      ) : totals.requests == null ? (
        <p className="report-empty">{tr('当前时段缺少请求统计。', 'Request totals are unavailable.')}</p>
      ) : (
        <>
          <StatStrip
            data={[
              [
                tr('请求量', 'Requests'),
                <CountLink
                  label={count(totals.requests)}
                  name={tr('查看时段请求', 'View requests')}
                  path={path}
                />,
              ],
              [
                tr('Token 总量', 'Total tokens'),
                <span title={count(totals.tokens)}>{compact(totals.tokens)}</span>,
              ],
              [tr('费用合计', 'Total cost'), <PersonalPrice value={totals.cost} />],
              [tr('活跃天数', 'Active days'), `${count(totals.days)} / ${count(period.days)}`],
            ]}
          />
          <Trend
            series={trend}
            metric={field}
            onMetric={value => onView({ metric: value === 'requests' ? undefined : value })}
            detailPath={index => personalPath(report, undefined, report.daily_stats[index].date)}
          />
          <section className="period-breakdown">
            <header>
              <h3>
                {tr('模型用量', 'Usage by model')} <small>{count(models.length)}</small>
              </h3>
              <small>{tr('按费用从高到低', 'Highest cost first')}</small>
            </header>
            {!models.length ? (
              <p className="report-empty">{tr('暂无模型明细。', 'No model breakdown available.')}</p>
            ) : (
              <>
                <div className="report-grid-wrap">
                  <table className="report-grid">
                    <thead>
                      <tr>
                        <th scope="col">{tr('模型', 'Model')}</th>
                        <th scope="col" data-rate={tr('平均响应', 'Avg response')}>
                          {tr('请求量', 'Requests')}
                        </th>
                        <th scope="col">Token</th>
                        <th scope="col">{tr('平均响应', 'Avg response')}</th>
                        <th scope="col">{tr('费用', 'Cost')}</th>
                      </tr>
                    </thead>
                    <tbody>
                      {models.slice((current - 1) * pageSize, current * pageSize).map(row => {
                        const latency = time(row.avg_response_time > 0 ? row.avg_response_time * 1000 : null)
                        return (
                          <tr key={row.model}>
                            <th scope="row">
                              {identifiable(row.model) ? (
                                <NavLink href={personalPath(report, row.model)}>{row.model}</NavLink>
                              ) : (
                                tr('未标识', 'Unidentified')
                              )}
                            </th>
                            <td data-rate={latency}>{count(row.requests)}</td>
                            <td title={count(row.tokens)}>{compact(row.tokens)}</td>
                            <td>{latency}</td>
                            <td>
                              <PersonalPrice value={row.cost} />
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
                    total: models.length,
                    goToPage: page => onView({ report_page: page === 1 ? undefined : String(page) }),
                    resize: size =>
                      onView({ report_size: size === 10 ? undefined : String(size), report_page: undefined }),
                  }}
                />
              </>
            )}
          </section>
        </>
      )}
    </section>
  )
}
