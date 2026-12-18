import { ChevronRight } from 'lucide-react'
import { providerCategory, providerSetup } from '@/features/providers/utils/providerReadiness'
import { useConsole } from '../../console/store'
import { Badge } from '../../shared/Structure'
import { ServerTable } from '../../shared/ServerTable'
import { PlainButton } from '../../ui/Controls'
import { directoryStatus, typeLabel } from './Nameplate'
import type { DirectoryModel, ProviderEntry } from './types'

function count(active: number, total: number) {
  if (!Number.isInteger(active) || !Number.isInteger(total) || active < 0 || total < active) return '—'
  return active + ' / ' + total
}

export function Compare({ m, choose }: { m: DirectoryModel; choose: (id: string) => void }) {
  const { tr } = useConsole()
  const balances = m.rows.some(e => !!e.billing || e.provider.billing_type === 'monthly_quota')
  const showHealth = m.rows.some(e => providerSetup(e.provider).measured || e.provider.unhealthy_endpoints)
  const open = (row: ProviderEntry) => choose(row.provider.id)
  const balance = ({ provider: p, billing: b }: ProviderEntry) => {
    if (b?.loading) return tr('查询中…', 'Checking…')
    if (b?.error || b?.expired) return tr('查询失败', 'Unavailable')
    if (b?.balance) return b.balance
    if (p.billing_type === 'monthly_quota' && p.monthly_quota_usd != null && p.monthly_used_usd != null)
      return (
        <span>
          {'$' + p.monthly_used_usd.toFixed(2) + ' / $' + p.monthly_quota_usd.toFixed(2)}
          <small>{tr('本月已用 / 额度', 'Monthly used / quota')}</small>
        </span>
      )
    return '—'
  }
  return (
    <div className="provider-comparison">
      <ServerTable
        label={tr('提供商对比', 'Compare providers')}
        rows={m.rows.map(row => ({ ...row, id: row.provider.id }))}
        pages={m.pages}
        pending={m.loading}
        select={open}
        cacheKey="provider-management-page-size"
        columns={[
          {
            key: 'name',
            label: tr('提供商', 'Provider'),
            render: row => (
              <PlainButton className="compare-name" onPress={() => open(row)}>
                <span>
                  <strong>{row.provider.name}</strong>
                  <small>{typeLabel(row.provider, tr)}</small>
                </span>
                <ChevronRight size={15} />
              </PlainButton>
            ),
          },
          {
            key: 'rank',
            label: tr('组内优先级', 'Group priority'),
            className: 'numeric',
            render: row => (m.routingReady ? row.rank : '—'),
          },
          {
            key: 'state',
            label: tr('接入状态', 'Setup'),
            render: row => {
              const stage = providerCategory(row.provider, row.included)
              return (
                <Badge tone={stage === 'attention' ? 'warn' : stage === 'complete' ? 'good' : 'plain'}>
                  {directoryStatus(row, tr)}
                </Badge>
              )
            },
          },
          {
            key: 'endpoints',
            label: tr('端点', 'Endpoints'),
            className: 'numeric',
            render: ({ provider: p }) => count(p.active_endpoints, p.total_endpoints),
          },
          {
            key: 'auth',
            label: tr('密钥或账号', 'Keys or accounts'),
            className: 'numeric',
            render: ({ provider: p }) => count(p.active_keys, p.total_keys),
          },
          {
            key: 'models',
            label: tr('模型', 'Models'),
            className: 'numeric',
            render: ({ provider: p }) => count(p.active_models, p.total_models),
          },
          ...(showHealth
            ? [
                {
                  key: 'health',
                  label: tr('异常端点', 'Unhealthy endpoints'),
                  className: 'numeric',
                  render: ({ provider: p }: ProviderEntry) =>
                    p.unhealthy_endpoints > 0 || providerSetup(p).measured ? p.unhealthy_endpoints : '—',
                },
              ]
            : []),
          ...(balances
            ? [
                {
                  key: 'balance',
                  label: tr('余额与额度', 'Balance and quota'),
                  className: 'numeric',
                  render: balance,
                },
              ]
            : []),
        ]}
      />
      <p>
        {tr(
          '资源数显示已启用数和总数。点击提供商，查看具体配置。',
          'Counts show enabled and total resources. Select a provider to see its setup.',
        )}
      </p>
    </div>
  )
}
