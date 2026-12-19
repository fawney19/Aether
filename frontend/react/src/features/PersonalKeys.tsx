import { ListFilter, Copy, Download, Pencil, Plus, Power, TerminalSquare, Trash2 } from 'lucide-react'
import type { ApiKey } from '@/api/me'
import { formatRateLimitSimple, formatDateOnly, formatNumber, formatTimeAgo } from '@/utils/format'
import { useConsole } from '../console/store'
import { ActionMenu } from '../shared/ActionMenu'
import { Button, Hint } from '../ui/Controls'
import { Badge, PageTitle, Refresh, ViewLink } from '../shared/Structure'
import { ServerTable, type Pagination } from '../shared/ServerTable'

interface PersonalKeysModel {
  rows: ApiKey[]
  pages: Pagination
  loading: boolean
  failed: boolean
  reload: () => Promise<void>
  createKey: () => void
  edit: (item: ApiKey) => void
  remove: (item: ApiKey) => void
  toggle: (item: ApiKey) => void
  copy: (item: ApiKey) => void
  configure: (item: ApiKey) => void
  install: (item: ApiKey) => void
}
export function PersonalKeys(m: PersonalKeysModel) {
  const { tr, navigate } = useConsole()
  const title = tr('我的 API 密钥', 'My API keys')
  const copy = tr('复制完整密钥', 'Copy full key')
  return (
    <div className="screen stack personal-keys">
      <PageTitle title={title}>
        <Refresh onRefresh={m.reload} loading={m.loading} />
        <Button kind="primary" onPress={m.createKey}>
          <Plus size={16} />
          {tr('创建 API 密钥', 'Create API key')}
        </Button>
      </PageTitle>
      <div className="between setup-link">
        <span className="secondary">
          {tr('配置 Codex、Claude Code 或 Gemini CLI', 'Configure Codex, Claude Code or Gemini CLI')}
        </span>
        <ViewLink path="/lab/gateway">{tr('接入配置', 'Agent setup')}</ViewLink>
      </div>
      {m.failed && (
        <div className="data-alert" role="alert">
          {tr('无法加载密钥列表', 'Could not load your keys')}
          <Button onPress={m.reload}>{tr('重试', 'Retry')}</Button>
        </div>
      )}
      {(!m.failed || m.rows.length > 0) && (
        <ServerTable
          label={title}
          rows={m.rows}
          pages={m.pages}
          pending={m.loading}
          cacheKey="my-api-keys-page-size"
          empty={tr(
            '还没有 API 密钥。创建后可在 CLI 和其他应用中使用。',
            'Create your first API key to use Aether in your CLI or app.',
          )}
          columns={[
            {
              key: 'name',
              label: tr('名称与策略', 'Name and policy'),
              render: k => (
                <div className="key-policy">
                  <strong title={k.name}>{k.name}</strong>
                  <small>
                    {k.routing_group_name ||
                      (k.routing_group_id
                        ? tr('已绑定分组', 'Assigned group')
                        : tr('跟随默认', 'Default routing'))}
                    {k.created_at && ` · ${formatDateOnly(k.created_at)}`}
                  </small>
                  <small title={k.ip_rules?.join(', ')}>
                    IP · {k.ip_rules?.join(', ') || tr('不限制', 'Unrestricted')}
                  </small>
                </div>
              ),
            },
            {
              key: 'display',
              label: tr('密钥', 'Key'),
              render: k => (
                <div className="actions">
                  <code>{k.key_display || '••••••••'}</code>
                  <Hint text={copy}>
                    <Button kind="icon" aria-label={copy} onPress={() => m.copy(k)}>
                      <Copy size={14} />
                    </Button>
                  </Hint>
                </div>
              ),
            },
            {
              key: 'cost',
              label: tr('累计费用 / 请求数', 'Total cost / requests'),
              className: 'numeric',
              render: k => (
                <div>
                  {k.total_cost_usd == null ? '—' : `$${k.total_cost_usd.toFixed(4)}`}
                  <small>{k.total_requests == null ? '—' : formatNumber(k.total_requests)}</small>
                </div>
              ),
            },
            {
              key: 'status',
              label: tr('状态与限制', 'Status and limits'),
              render: k => (
                <div>
                  <Badge marked tone={k.is_active ? 'good' : 'plain'}>
                    {k.is_active ? tr('启用', 'Active') : tr('停用', 'Disabled')}
                  </Badge>
                  {k.is_locked && <Badge tone="warn">{tr('已锁定', 'Locked')}</Badge>}
                  <small>
                    {formatRateLimitSimple(k.rate_limit)} ·{' '}
                    {k.concurrent_limit
                      ? k.concurrent_limit + tr(' 并发', ' concurrent')
                      : tr('不限并发', 'Unlimited concurrency')}
                  </small>
                </div>
              ),
            },
            {
              key: 'last',
              label: tr('最后使用', 'Last used'),
              render: k => (k.last_used_at ? formatTimeAgo(k.last_used_at) : tr('从未使用', 'Never')),
            },
            {
              key: 'actions',
              label: tr('操作', 'Actions'),
              className: 'actions-col',
              render: k => {
                const actions = [
                  {
                    label: tr('查看近 7 天使用记录', 'View requests from the last 7 days'),
                    Icon: ListFilter,
                    handler: (key: ApiKey) =>
                      navigate(
                        `/dashboard/usage?${new URLSearchParams({
                          api_key_id: key.id,
                          preset: 'last7days',
                        })}`,
                      ),
                  },
                  {
                    label: tr('导入 CC Switch', 'Import to CC Switch'),
                    Icon: Download,
                    handler: m.configure,
                  },
                  {
                    label: tr('一键安装并配置 CLI', 'Install and configure CLI'),
                    Icon: TerminalSquare,
                    handler: m.install,
                  },
                  {
                    label: k.is_active ? tr('停用', 'Disable') : tr('启用', 'Enable'),
                    Icon: Power,
                    handler: m.toggle,
                    disabled: k.is_locked,
                  },
                  {
                    label: tr('删除', 'Delete'),
                    Icon: Trash2,
                    handler: m.remove,
                    disabled: k.is_locked,
                    danger: true,
                  },
                ]
                return (
                  <div className="actions">
                    <Button kind="text" disabled={k.is_locked} onPress={() => m.edit(k)}>
                      <Pencil size={14} /> {tr('编辑', 'Edit')}
                    </Button>
                    <ActionMenu
                      label={`${tr('更多操作', 'More actions')} · ${k.name}`}
                      items={actions.map(({ label, Icon, handler, disabled, danger }) => ({
                        label,
                        icon: Icon,
                        disabled,
                        danger,
                        run: () => handler(k),
                      }))}
                    />
                  </div>
                )
              },
            },
          ]}
        />
      )}
    </div>
  )
}
