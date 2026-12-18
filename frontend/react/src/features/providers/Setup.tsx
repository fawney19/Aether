import { ArrowRight, Check, ChevronRight, TriangleAlert, Activity, Dot } from 'lucide-react'
import { isKeyManagedProviderType } from '@/features/providers/utils/providerTypeUtils'
import { providerSetup, type SetupStep } from '@/features/providers/utils/providerReadiness'
import { formatApiFormat, compareApiFormats } from '@/api/endpoints/types/apiFormat'
import { ViewLink } from '../../shared/Structure'
import { useConsole } from '../../console/store'
import { Button } from '../../ui/Controls'
import { Nameplate, stageLabels, stageDetail, setupAction } from './Nameplate'
import { Rank } from './Priority'
import type { DirectoryModel, ProviderEntry } from './types'
import { Switch } from '../../ui/Controls'

const sequence: SetupStep[] = ['endpoints', 'credentials', 'models']

function Resources({ entry, m }: { entry: ProviderEntry; m: DirectoryModel }) {
  const { tr, canOperateAdmin, info } = useConsole()
  const p = entry.provider
  const query = new URL(info.fullPath, location.origin).searchParams
  const requested = query.get('provider') === p.id ? query.get('stage') : null
  const { resources, next, needsReview } = providerSetup(p)
  const steps = stageLabels(p, tr)
  const enabled = sequence.filter(k => resources[k] === 'present').length
  return (
    <section className="provider-setup" aria-label={tr('接入进度', 'Setup progress')}>
      <header>
        <h3>
          {next && canOperateAdmin ? tr('完成接入', 'Complete setup') : tr('接入配置', 'Connection settings')}
        </h3>
        {next && (
          <div className="step-meter" aria-label={tr('已完成', 'Completed') + ' ' + enabled + ' / 3'}>
            <span>{enabled} / 3</span>
            {sequence.map(k => (
              <i key={k} data-valid={resources[k] === 'present'} />
            ))}
          </div>
        )}
      </header>
      <ol>
        {sequence.map(key => {
          const s = steps[key],
            state = resources[key],
            current = next === key,
            valid = state === 'present'
          const gated = key === 'credentials' && state === 'missing' && resources.endpoints === 'missing'
          const label = state === 'missing' ? s.action : s.verb
          const detail = stageDetail(p, key, state, tr)
          return (
            <li
              key={key}
              data-requested={key === requested || undefined}
              data-phase={valid ? 'done' : current ? 'now' : 'waiting'}
            >
              <div className="step-icon" aria-hidden>
                {valid ? <Check size={16} /> : <s.icon size={16} />}
              </div>
              <div className="step-text">
                <strong>{s.label}</strong>
                <p>{detail}</p>
              </div>
              {canOperateAdmin &&
                (!gated ? (
                  <Button
                    kind={current ? 'primary' : 'text'}
                    className="step-action"
                    onPress={() => m.inspect(p.id, setupAction(key, state))}
                  >
                    {label}
                    {current ? <ArrowRight size={15} /> : <ChevronRight size={14} />}
                  </Button>
                ) : (
                  <small className="blocked-step">{tr('先配置端点', 'Add an endpoint first')}</small>
                ))}
            </li>
          )
        })}
      </ol>
      {!next && !needsReview && (
        <p className="setup-verification">
          <Activity size={15} />
          {tr(
            '配置已齐全，实际调用结果见使用记录。',
            'Setup is complete. Check usage for real request results.',
          )}
        </p>
      )}
    </section>
  )
}

function Health({ entry }: { entry: ProviderEntry }) {
  const { tr } = useConsole()
  const { provider: p } = entry
  const endpoints = [...(p.endpoint_health_details ?? [])].sort((a, b) =>
    compareApiFormats(a.api_format, b.api_format),
  )
  const key = isKeyManagedProviderType(p.provider_type)
  if (!p.total_endpoints) return null
  const noCredentials =
    endpoints.length > 1 &&
    endpoints.length === p.total_endpoints &&
    endpoints.every(e => e.is_active && e.active_keys === 0)
  const rows = endpoints.map((e, i) => {
    const score = e.health_score
    const valid =
      e.is_active &&
      typeof e.active_keys === 'number' &&
      e.active_keys > 0 &&
      typeof score === 'number' &&
      Number.isFinite(score)
    const percent = valid ? Math.round(Math.max(0, Math.min(1, score)) * 100) : undefined
    const message = !e.is_active
      ? tr('已停用', 'Disabled')
      : e.active_keys === 0
        ? key
          ? tr('无可用密钥', 'No active key')
          : tr('无可用账号', 'No active account')
        : percent === undefined
          ? tr('暂无数据', 'No data')
          : percent + '%'
    const tone = !e.is_active
      ? 'quiet'
      : e.active_keys === 0
        ? 'warn'
        : !valid
          ? 'quiet'
          : score < 0.5
            ? 'error'
            : score < 0.8
              ? 'warn'
              : 'ok'
    return (
      <div className="endpoint-line" key={e.api_format + i}>
        <span>{formatApiFormat(e.api_format)}</span>
        {percent !== undefined && (
          <span className="health-scale" aria-hidden>
            <i style={{ width: percent + '%', background: 'var(--' + tone + ')' }} />
          </span>
        )}
        <strong style={{ color: 'var(--' + tone + ')' }}>{message}</strong>
      </div>
    )
  })
  return (
    <section className="provider-health">
      <h3>{tr('端点健康', 'Endpoint health')}</h3>
      {!endpoints.length && <p className="secondary">{tr('暂无端点健康数据', 'No endpoint health data')}</p>}
      {noCredentials ? (
        <details className="coverage-list">
          <summary>
            {key
              ? tr(endpoints.length + ' 个端点待配置密钥', endpoints.length + ' endpoints need keys')
              : tr(endpoints.length + ' 个端点待授权账号', endpoints.length + ' endpoints need an account')}
          </summary>
          {rows}
        </details>
      ) : (
        rows
      )}
    </section>
  )
}

function Funds({ entry }: { entry: ProviderEntry }) {
  const { tr } = useConsole()
  const { provider: p, billing: b } = entry
  const monthly = p.billing_type === 'monthly_quota'
  if (!monthly && !b) return null
  return (
    <section className="provider-funds">
      <h3>{tr('余额与额度', 'Balance and quota')}</h3>
      {b && (
        <>
          <div className="endpoint-line">
            <span>{tr('上游余额', 'Upstream balance')}</span>
            <strong>
              {b.loading ? tr('查询中…', 'Checking…') : (b.balance ?? tr('暂无数据', 'No data'))}
            </strong>
          </div>
          {b.error && <p className="funds-error">{b.error}</p>}
          {b.breakdown && (
            <small>
              {b.breakdown.currency} · {tr('余额', 'Balance')} {b.breakdown.balance.toFixed(2)} ·{' '}
              {tr('积分', 'Points')} {b.breakdown.points.toFixed(2)}
            </small>
          )}
          {b.extra.map(item => (
            <div className="endpoint-line" key={item.label} title={item.tooltip}>
              <span>
                {item.label} · {item.value}
              </span>
              <small>{item.countdown}</small>
            </div>
          ))}
          {b.expired ? (
            <small className="funds-error">{b.expired}</small>
          ) : (
            b.checkIn && (
              <small>
                {b.checkIn.message ||
                  (b.checkIn.success === false
                    ? tr('签到失败', 'Check-in failed')
                    : b.checkIn.success
                      ? tr('已签到', 'Checked in')
                      : tr('未查询签到', 'No check-in data'))}
              </small>
            )
          )}
        </>
      )}
      {monthly && (
        <div className="endpoint-line">
          <span>{tr('本月已用 / 额度', 'Monthly usage / limit')}</span>
          <strong>
            {'$'}
            {(p.monthly_used_usd ?? 0).toFixed(2)} /{' '}
            {p.monthly_quota_usd == null ? '—' : '$' + p.monthly_quota_usd.toFixed(2)}
          </strong>
        </div>
      )}
    </section>
  )
}

function Routing({ entry, m }: { entry: ProviderEntry; m: DirectoryModel }) {
  const { tr, canOperateAdmin, groups } = useConsole()
  const { provider: p } = entry
  const { group: g } = m
  const status = !p.is_active
    ? tr('全局已停用，所有分组均不参与调度。', 'Globally disabled in all groups.')
    : !m.routingReady
      ? tr('尚未获取分组策略。', 'No policy group loaded.')
      : !g.enabled
        ? tr('整个分组已停用。', 'The entire group is disabled.')
        : !entry.included
          ? tr('已从当前策略排除。', 'Excluded from this policy.')
          : undefined
  return (
    <section className="provider-routing">
      <h3>{tr('调度设置', 'Routing')}</h3>
      <div className="routing-row">
        <span>{tr('参与本组调度', 'Include in group')}</span>
        {entry.included == null ? (
          '—'
        ) : (
          <Switch
            label={p.name + tr(' 参与本组调度', ' included in group')}
            checked={entry.included}
            onChange={v => m.include(p.id, v)}
            disabled={!canOperateAdmin || !m.canChange}
          />
        )}
      </div>
      <div className="routing-row">
        <span>{tr('组内优先级', 'Group priority')}</span>
        <Rank key={m.editContext} entry={entry} m={m} />
      </div>
      {p.pool_advanced != null && groups.some(g => g.items.some(i => i.path === '/admin/pool')) && (
        <div className="routing-row">
          <span>{tr('号池调度', 'Pool scheduling')}</span>
          <ViewLink path={'/admin/pool?providerId=' + encodeURIComponent(p.id)}>
            {tr('查看号池', 'View pool')}
          </ViewLink>
        </div>
      )}
      {status && (
        <p className="routing-status">
          <TriangleAlert size={14} />
          {status}
        </p>
      )}
      {canOperateAdmin && (
        <p className="priority-hint">
          {tr(
            '数值越小，优先级越高。保存分组后生效。',
            'Lower values run first. Save the group to apply changes.',
          )}
        </p>
      )}
    </section>
  )
}

export function ProviderInspector({
  entry,
  m,
  multiple,
}: {
  entry: ProviderEntry
  m: DirectoryModel
  multiple: boolean
}) {
  const { tr, canOperateAdmin } = useConsole()
  const p = entry.provider
  return (
    <article
      className="provider-inspector"
      aria-label={tr('接入详情', 'Connection details') + ' · ' + p.name}
      data-shared={multiple}
    >
      <Nameplate p={p} m={m} />
      <div className="provider-body">
        <div className="setup-track">
          <Resources entry={entry} m={m} />
          <Health entry={entry} />
        </div>
        <div className="routing-track">
          <Routing entry={entry} m={m} />
          <Funds entry={entry} />
          {!canOperateAdmin && (
            <small className="readonly-label">
              <Dot size={18} />
              {tr('审计视图，仅供查看', 'Audit access · read only')}
            </small>
          )}
        </div>
      </div>
    </article>
  )
}
