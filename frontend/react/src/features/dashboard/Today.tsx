import { Clock3, Layers3, Gauge } from 'lucide-react'
import { useConsole } from '../../console/store'
import { drillPath, percentOf, type TodayReport } from '../../domain/report'
import { StatStrip, ViewLink } from '../../shared/Structure'
import { CountLink, Price, useNumbers } from './Metrics'

export function Today({ data, landscape }: { data: TodayReport; landscape: boolean }) {
  const { tr } = useConsole()
  const { locale, compact, count, stamp, time } = useNumbers()
  const t = data.today
  const period = { from: data.today_from, to: data.generated_at, timezone: data.timezone }
  const valid = Date.parse(period.from) < Date.parse(period.to)
  const usage = (is_stream?: boolean) =>
    valid ? drillPath('/admin/usage', period, { is_stream }) : undefined
  const fraction = (m: Pick<TodayReport['today'], 'cache_input_tokens' | 'cache_read_tokens'>) =>
    m.cache_input_tokens != null && m.cache_input_tokens > 0 && m.cache_read_tokens != null
      ? m.cache_read_tokens / m.cache_input_tokens
      : null
  const hitRate = fraction(t)
  const c = data.concurrency
  const observed = c && c.coverage !== 'unavailable'
  const interval =
    observed && c.observed_from && c.observed_through
      ? stamp(c.observed_from, data.timezone) + ' – ' + stamp(c.observed_through, data.timezone)
      : null
  const since = new Intl.DateTimeFormat(locale, { timeZone: data.timezone, dateStyle: 'medium' }).format(
    new Date(data.stats_since),
  )
  const ledger = tr('应计金额', 'Billable')
  const moneyLink = valid ? drillPath('/admin/cost-analysis', period) : null
  return (
    <>
      <StatStrip
        data={[
          [
            landscape ? tr('今日请求量', 'Requests today') : tr('请求量', 'Requests'),
            <CountLink
              label={count(t.request_count)}
              path={usage()}
              name={tr('查看今日请求', 'View today’s requests')}
            />,
            <>
              {tr('流式 ', 'Stream ')}
              {count(t.stream_requests)} · {tr('标准 ', 'Standard ')}
              {count(t.standard_requests)}
            </>,
          ],
          [
            tr('活跃用户', 'Active users'),
            <CountLink
              label={count(t.active_users)}
              path={valid ? drillPath('/admin/user-stats', period) : null}
              name={tr('查看今日用户分析', 'View today’s users')}
            />,
            <>
              {tr('新增 ', 'Created ')}
              {count(data.users.created_today)} · {tr('删除 ', 'Deleted ')}
              {count(data.users.deleted_today)}
            </>,
          ],
          [
            tr('Token 总量', 'Total tokens'),
            <span title={count(t.total_tokens)}>{compact(t.total_tokens)}</span>,
            <>
              {tr('输入 ', 'In ')}
              {compact(t.input_tokens)} · {tr('输出 ', 'Out ')}
              {compact(t.output_tokens)}
            </>,
          ],
          [
            tr('平均响应', 'Avg response'),
            time(t.avg_response_ms),
            tr('平均首字节 ', 'Avg first byte ') + time(t.avg_first_byte_ms),
          ],
          [
            ledger,
            <Price amount={t.billable_amount} />,
            moneyLink ? <ViewLink path={moneyLink}>{tr('费用明细', 'Cost details')}</ViewLink> : undefined,
          ],
        ]}
      />
      <section
        className="metric-groups"
        aria-label={tr('缓存、节点并发与累计数据', 'Cache, node concurrency and totals')}
      >
        <div className="cache-detail">
          <h3>
            {landscape && <Layers3 size={15} aria-hidden />}
            {tr('今日缓存命中率', 'Cache hit rate today')}
          </h3>
          <strong>
            {percentOf(hitRate, locale)}
            {landscape && hitRate != null && hitRate >= 0 && hitRate <= 1 && (
              <span className="cache-meter" aria-hidden>
                <i style={{ width: hitRate * 100 + '%' }} />
              </span>
            )}
          </strong>
          <small>
            {tr('读取 Token / 输入上下文 Token', 'Read tokens / input context tokens')}
            <br />
            {count(t.cache_read_tokens)} / {count(t.cache_input_tokens)}
          </small>
        </div>
        <div>
          <h3>
            {landscape && <Gauge size={15} aria-hidden />}
            {tr('当前节点 · 今日并发', 'This node · concurrency today')}
          </h3>
          <strong>
            {observed
              ? tr('平均 ', 'Avg ') + count(c.avg) + ' · ' + tr('峰值 ', 'Peak ') + count(c.peak)
              : '—'}
          </strong>
          <small>
            {observed
              ? c.coverage === 'partial'
                ? tr('仅部分时段', 'Partial observation')
                : tr('完整观测', 'Complete observation')
              : tr('暂无观测', 'No observation')}
            {interval && (
              <>
                <br />
                {interval}
              </>
            )}
          </small>
        </div>
        <div>
          <h3>
            {landscape && <Clock3 size={15} aria-hidden />}
            {tr('累计 · 自 ', 'Totals since ')}
            {since}
          </h3>
          <strong>
            {count(data.total.request_count)} {tr('次请求', 'requests')} ·{' '}
            <Price amount={data.total.billable_amount} />
          </strong>
          <small>
            {compact(data.total.total_tokens)} Token · {tr('缓存命中率 ', 'Cache hits ')}
            {percentOf(fraction(data.total), locale)}
            <br />
            {tr('当前用户总数 ', 'Current users ')}
            {count(data.users.total)}
          </small>
        </div>
      </section>
    </>
  )
}
