import { ScenePicker } from '../brand/ScenePicker'
import { resolveSkin } from '../skins/registry'
import { useConsole } from '../console/store'
import { Button } from '../ui/Controls'
import { StatStrip, Refresh } from '../shared/Structure'
import { Today } from './dashboard/Today'
import { Personal } from './dashboard/Personal'
import { useNumbers } from './dashboard/Metrics'
import type { TodayReport, PersonalReport } from '../domain/report'
import '../styles/report.css'

interface OverviewModel {
  admin: boolean
  today: TodayReport | null
  personal: PersonalReport | null
  loading: boolean
  error: string
  timezone: string
  reload: () => Promise<void>
}

export function Overview({ admin, today, personal, loading, error, timezone, reload }: OverviewModel) {
  const { tr, options } = useConsole()
  const landscape = resolveSkin(options.skin).dashboard === 'landscape'
  const { stamp } = useNumbers()
  const heading = admin ? tr('今日概况', 'Today') : tr('我的用量', 'My usage')
  const scope = (
    <small className="usage-scope">
      <span>{today?.timezone ?? timezone}</span>
      {admin && today && (
        <span>
          {tr('更新于 ', 'Updated ')}
          {stamp(today.generated_at, today.timezone)}
        </span>
      )}
    </small>
  )
  const actions = (
    <div className="actions">
      {scope}
      <Refresh onRefresh={reload} loading={loading} />
    </div>
  )
  const hasSnapshot = admin ? !!today : !!personal
  return (
    <div className="screen stack dashboard-overview" aria-busy={loading}>
      {error && (
        <div role="alert" className="data-alert">
          <span>
            {error}
            {hasSnapshot && tr(' 正在显示上次获取的数据。', ' Showing the last successful result.')}
          </span>
          <Button onPress={reload} busy={loading}>
            {tr('重试', 'Retry')}
          </Button>
        </div>
      )}
      {landscape && !hasSnapshot && error && <h1>{tr('仪表盘', 'Dashboard')}</h1>}
      {(hasSnapshot || !error) && (
        <section className="usage-strip" aria-label={heading} data-scope={admin ? 'admin' : 'personal'}>
          {landscape ? (
            <header className="usage-landscape">
              <h1 className="sr-only">{tr('仪表盘', 'Dashboard')}</h1>
              <ScenePicker />
              <div className="shade" />
              {actions}
            </header>
          ) : (
            <div className="usage-heading">
              <h2>{heading}</h2>
              {actions}
            </div>
          )}
          {admin && today ? (
            <Today data={today} landscape={landscape} />
          ) : !admin && personal ? (
            <Personal data={personal} timezone={timezone} />
          ) : (
            <StatStrip
              data={(admin
                ? [
                    tr('请求量', 'Requests'),
                    tr('活跃用户', 'Active users'),
                    tr('Token 总量', 'Total tokens'),
                    tr('平均响应', 'Avg response'),
                    tr('应计金额', 'Billable'),
                  ]
                : [
                    tr('可用额度', 'Available credit'),
                    tr('活跃 API 密钥', 'Active API keys'),
                    tr('今日请求', 'Requests today'),
                    tr('今日费用', 'Cost today'),
                  ]
              ).map(name => [name, <span className="metric-placeholder" />])}
            />
          )}
        </section>
      )}
    </div>
  )
}
