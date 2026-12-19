import { useConsole } from '../../console/store'
import { personalBalances, type PersonalReport } from '../../domain/report'
import { StatStrip, ViewLink } from '../../shared/Structure'
import { CountLink, PersonalPrice, useNumbers } from './Metrics'

export function Personal({ data, timezone }: { data: PersonalReport; timezone: string }) {
  const { tr } = useConsole()
  const { count, compact, locale } = useNumbers()
  const { balance, detail } = personalBalances(data, locale)
  const today = data.today
  const monthRequests = data.period
    ? count(data.period.requests)
    : data.stats.find(s => s.name === '本月请求')?.value
  const monthTokens = data.period
    ? count(data.period.tokens)
    : data.stats.find(s => s.name === '本月 Token')?.value
  const keys = data.api_keys
  const cache = data.cache_stats
  return (
    <>
      <StatStrip
        data={[
          [
            tr('可用额度', 'Available credit'),
            <CountLink path="/dashboard/wallet" name={tr('钱包中心', 'Wallet')} label={balance} />,
            detail,
          ],
          [
            tr('活跃 API 密钥', 'Active API keys'),
            <CountLink
              path="/dashboard/api-keys"
              name={tr('管理密钥', 'Manage API keys')}
              label={count(keys?.active)}
            />,
            keys ? tr('共 ', 'Total ') + count(keys.total) : undefined,
          ],
          [
            tr('今日请求', 'Requests today'),
            <CountLink
              path={`/dashboard/usage?${new URLSearchParams({ preset: 'today', timezone, record_scope: 'dashboard' })}`}
              name={tr('今日请求明细', 'Requests today')}
              label={count(today?.requests)}
            />,
            `${compact(today?.tokens)} Token`,
          ],
          [
            tr('今日费用', 'Cost today'),
            <PersonalPrice value={today?.cost} />,
            <>
              {tr('本月 ', 'This month ')}
              <PersonalPrice value={data.monthly_cost} />
            </>,
          ],
        ]}
      />
      <div className="report-actions">
        {keys?.active === 0 && (
          <span>
            {keys.total
              ? tr('没有活跃的密钥，请检查密钥状态。', 'No active keys. Review your keys.')
              : tr(
                  '先创建一把个人密钥，再配置 Agent。',
                  'Create a personal key before configuring an agent.',
                )}
          </span>
        )}
        <ViewLink path="/dashboard/api-keys">{tr('我的密钥', 'My keys')}</ViewLink>
        <ViewLink path="/dashboard/models">{tr('可用模型', 'Models')}</ViewLink>
        <ViewLink path="/lab/gateway">{tr('配置 Agent', 'Configure agent')}</ViewLink>
        <ViewLink path="/dashboard/billing">{tr('我的套餐', 'My plan')}</ViewLink>
      </div>
      <section className="metric-groups" aria-label={tr('本月用量与缓存', 'Usage and cache this month')}>
        <div>
          <h3>{tr('本月请求', 'Monthly requests')}</h3>
          <strong>{monthRequests ?? '—'}</strong>
        </div>
        <div>
          <h3>{tr('本月 Token', 'Monthly tokens')}</h3>
          <strong>{monthTokens ?? '—'}</strong>
          <small>
            {tr('输入 ', 'In ')}
            {count(data.token_breakdown?.input)} · {tr('输出 ', 'Out ')}
            {count(data.token_breakdown?.output)}
          </small>
        </div>
        <div>
          <h3>{tr('缓存读取 / 写入 Token', 'Cache read / write tokens')}</h3>
          <strong>
            {compact(cache?.cache_read_tokens)} / {compact(cache?.cache_creation_tokens)}
          </strong>
          {cache && cache.cache_hit_rate != null && (
            <small>
              {tr('命中率 ', 'Hit rate ')}
              {count(cache.cache_hit_rate)}%
            </small>
          )}
        </div>
      </section>
    </>
  )
}
