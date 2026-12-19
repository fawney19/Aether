import { useEffect, useState } from 'react'
import {
  Check,
  ChevronRight,
  CircleAlert,
  Plus,
  Search,
  Settings2,
  SlidersHorizontal,
  Rows3,
  Table2,
  PanelsTopLeft,
  RotateCcw,
  ArrowRight,
  CircuitBoard,
  KeyRound,
  Layers,
  Globe2,
} from 'lucide-react'
import { motion } from 'motion/react'
import {
  providerSetup,
  providerCategory,
  type ProviderFilter,
} from '@/features/providers/utils/providerReadiness'
import { formatApiFormat, sortApiFormats } from '@/api/endpoints/types/apiFormat'
import { EmptyMark } from '../../ui/EmptyMark'
import { useConsole } from '../../console/store'
import { Button, Select, Segments } from '../../ui/Controls'
import { Refresh, PageTitle, Blank } from '../../shared/Structure'
import { PageControls } from '../../shared/ServerTable'
import { Compare } from './Compare'
import { directoryStatus, typeLabel } from './Nameplate'
import { ProviderInspector } from './Setup'
import { Reorder } from './Priority'
import type { DirectoryModel, ProviderEntry } from './types'
import { useTiming } from '../../ui/Timing'
import '../../styles/providers.css'

function Policy({ m }: { m: DirectoryModel }) {
  const { tr, canOperateAdmin } = useConsole()
  const g = m.group
  const mode = {
    cache_affinity: tr('缓存亲和', 'Cache affinity'),
    load_balance: tr('负载均衡', 'Load balancing'),
    fixed_order: tr('固定顺序', 'Fixed order'),
  }[g.mode]
  const selected = g.groups.find(group => group.id === g.selected)
  const label = (group: (typeof g.groups)[number]) => {
    const name =
      group.isDefault && group.name === 'system-default' ? tr('默认分组', 'Default group') : group.name
    const suffix = group.isDefault && group.name !== 'system-default' ? tr(' · 默认', ' · default') : ''
    return name + suffix + (!group.enabled ? tr(' · 停用', ' · disabled') : '')
  }
  if (!selected || !m.routingReady) {
    const pending = g.busy && !g.selected
    return (
      <div className="policy-missing" role="status">
        {pending
          ? tr('读取调度策略…', 'Loading policy…')
          : g.failed
            ? tr('调度分组加载失败。', 'Could not load policy groups.')
            : g.groups.length
              ? tr('请选择有效的调度分组。', 'Select an existing group.')
              : tr('先创建调度分组，再接入提供商。', 'Create a routing group before adding an upstream.')}
        {!pending &&
          (g.failed ? (
            <Button onPress={g.retry}>{tr('重试', 'Retry')}</Button>
          ) : g.groups.length ? (
            <Button onPress={g.openDefault}>{tr('打开默认分组', 'Open default group')}</Button>
          ) : canOperateAdmin ? (
            <Button onPress={g.createGroup}>
              <Plus size={15} />
              {tr('新建分组', 'New group')}
            </Button>
          ) : null)}
      </div>
    )
  }
  return (
    <>
      <div className="policy-strip" aria-label={tr('当前调度分组', 'Active routing group')}>
        <div className="policy-left">
          <SlidersHorizontal size={16} aria-hidden />
          {g.groups.length > 1 ? (
            <Select
              label={tr('切换调度分组', 'Switch routing group')}
              value={g.selected}
              disabled={g.busy}
              options={g.groups.map(item => ({ id: item.id, label: label(item) }))}
              onChange={g.changeGroup}
            />
          ) : (
            <strong title={selected.name}>{label(selected)}</strong>
          )}
          <span className="policy-mode">{mode}</span>
          <span className="policy-scope" title={m.modelNames.join(', ')}>
            {m.activeScope === 'selected'
              ? m.modelNames.length
                ? m.modelNames.join(', ')
                : tr('尚未选择模型', 'No model selected')
              : tr('默认模型策略', 'Default model policy')}
          </span>
        </div>
        {canOperateAdmin && (
          <div className="policy-actions">
            <Button kind="text" disabled={g.busy} onPress={g.editGroup}>
              <Settings2 size={15} />
              {tr('策略设置', 'Policy settings')}
            </Button>
            <Button kind="text" disabled={g.busy || g.selected === 'new'} onPress={g.createGroup}>
              <Plus size={15} />
              {tr('新建分组', 'New group')}
            </Button>
          </div>
        )}
      </div>
      {g.failed && (
        <div role="alert" className="data-alert">
          {tr('分组更新失败，仍在显示上次配置。', 'Group refresh failed. Showing previous settings.')}
          <Button onPress={g.retry}>{tr('重试', 'Retry')}</Button>
        </div>
      )}
    </>
  )
}

function Pending({ m }: { m: DirectoryModel }) {
  const { tr, canOperateAdmin } = useConsole()
  const g = m.group
  if (!canOperateAdmin || !g.dirty || g.selected === 'new') return null
  const groupName = g.groups.find(it => it.id === g.selected)?.name
  return (
    <div className="pending-policy" role="status">
      <span>
        <CircleAlert size={15} />
        {tr('分组修改尚未生效', 'Unsaved group changes')} ·{' '}
        {groupName === 'system-default' ? tr('默认分组', 'Default group') : groupName}
      </span>
      <div className="actions">
        <Button kind="text" disabled={g.busy} onPress={g.discard}>
          <RotateCcw size={14} />
          {tr('放弃修改', 'Discard')}
        </Button>
        <Button kind="primary" busy={g.saving} disabled={g.busy} onPress={g.save}>
          <Check size={15} />
          {tr('保存分组', 'Save group')}
        </Button>
      </div>
    </div>
  )
}

function NoProviders({ m }: { m: DirectoryModel }) {
  const { tr, canOperateAdmin } = useConsole()
  return (
    <section className="empty-providers">
      <EmptyMark icon={CircuitBoard} />
      <h2>
        {canOperateAdmin
          ? tr('接入第一家提供商', 'Connect your first provider')
          : tr('暂无提供商', 'No providers')}
      </h2>
      <p>
        {canOperateAdmin
          ? tr(
              '选择上游服务，再配置 Aether 可以调用的模型。',
              'Choose an upstream service and configure the models Aether can call.',
            )
          : tr(
              '管理员添加提供商后，可在此查看接入状态。',
              'You can review providers after an administrator adds them.',
            )}
      </p>
      <div className="empty-steps">
        <span>
          <Globe2 size={15} />
          {tr('端点', 'Endpoint')}
        </span>
        <ArrowRight size={14} />
        <span>
          <KeyRound size={15} />
          {tr('密钥或账号', 'Key or account')}
        </span>
        <ArrowRight size={14} />
        <span>
          <Layers size={15} />
          {tr('模型', 'Models')}
        </span>
      </div>
      {canOperateAdmin && m.routingReady && (
        <Button kind="primary" onPress={m.create} disabled={m.group.busy || m.group.selected === 'new'}>
          <Plus size={16} />
          {tr('新增提供商', 'Add provider')}
        </Button>
      )}
    </section>
  )
}

function Filters({ m }: { m: DirectoryModel }) {
  const { tr, canOperateAdmin } = useConsole()
  const labels = {
    all: tr('全部', 'All'),
    attention: tr('待处理', 'Needs attention'),
    complete: tr('配置齐全', 'Configured'),
    paused: tr('已停用', 'Disabled'),
  }
  return (
    <div className="directory-tools">
      <Segments<ProviderFilter>
        label={tr('按接入状态筛选', 'Filter by setup')}
        value={m.state}
        options={(Object.keys(labels) as ProviderFilter[]).map(id => ({
          id,
          label: (
            <>
              {labels[id]} <span>{m.counts[id]}</span>
            </>
          ),
          name: labels[id],
        }))}
        onChange={state => m.filters(m.query, state, m.format)}
      />
      <div className="directory-query">
        <label className="directory-search">
          <Search size={15} />
          <input
            type="search"
            value={m.query}
            placeholder={tr('名称或备注', 'Name or note')}
            aria-label={tr('查找提供商', 'Find provider')}
            onChange={e => m.filters(e.target.value, m.state, m.format)}
          />
        </label>
        <Select
          label={tr('接口格式', 'API format')}
          value={m.format}
          options={m.formats.map(f => ({ id: f.value, label: f.label }))}
          onChange={value => m.filters(m.query, m.state, value)}
        />
        {canOperateAdmin && (
          <Button disabled={m.loading || !m.pages.total} onPress={m.batch}>
            <Rows3 size={15} />
            {tr('批量操作', 'Bulk actions')}
          </Button>
        )}
      </div>
    </div>
  )
}

function DirectoryItem({
  entry,
  m,
  active,
  choose,
}: {
  entry: ProviderEntry
  m: DirectoryModel
  active: boolean
  choose: () => void
}) {
  const { tr, canOperateAdmin } = useConsole()
  const { provider: p } = entry
  const state = providerCategory(p, entry.included)
  const status = directoryStatus(entry, tr)
  const meta = sortApiFormats([...(p.api_formats ?? [])])
    .map(f => formatApiFormat(f))
    .join(' · ')
  const health = providerSetup(p)
  const detail = [typeLabel(p, tr), p.description || meta].filter(Boolean).join(' · ')
  const balance = entry.billing?.balance
  return (
    <li
      className={`catalog-item ${entry.dragClass}`}
      data-provider-sort-id={p.id}
      data-selected={active}
      data-phase={state}
    >
      {canOperateAdmin && m.rows.length > 1 && <Reorder entry={entry} m={m} />}
      <button type="button" className="catalog-main" aria-pressed={active} onClick={choose}>
        <span className="catalog-rank" title={tr('组内优先级', 'Group priority')}>
          {entry.rank}
        </span>
        <span className="catalog-id">
          <strong>{p.name}</strong>
          <small title={detail}>{detail}</small>
        </span>
        <span className="catalog-health">
          <span>{status}</span>
          {balance && <small>{balance}</small>}
          {!balance && !health.next && !health.needsReview && (
            <small>
              {p.active_models} {tr('个模型', 'models')}
            </small>
          )}
        </span>
        <ChevronRight size={14} />
      </button>
    </li>
  )
}

function revealInspector(reduce: boolean) {
  const panel = document.getElementById('selected-upstream')
  const list = panel?.previousElementSibling
  if (list && panel && panel.getBoundingClientRect().top >= list.getBoundingClientRect().bottom - 2) {
    panel.focus({ preventScroll: true })
    const target = panel.querySelector('.provider-setup li[data-requested]')
    if (target) target.scrollIntoView({ behavior: reduce ? 'instant' : 'smooth', block: 'center' })
    else panel.scrollIntoView({ behavior: reduce ? 'instant' : 'smooth', block: 'start' })
  }
}

function Directory({ m, entry, multiple }: { m: DirectoryModel; entry: ProviderEntry; multiple: boolean }) {
  const { tr } = useConsole()
  const { reduce } = useTiming()
  const [expanded, expand] = useState(false)
  useEffect(() => {
    if (!multiple || !m.requestedId || entry.provider.id !== m.requestedId) return
    expand(true)
    const frame = requestAnimationFrame(() => revealInspector(true))
    return () => cancelAnimationFrame(frame)
  }, [m.requestedId, multiple, entry.provider.id])
  return (
    <div className="directory-layout" data-multiple={multiple}>
      {multiple && (
        <section className="provider-collection" aria-label={tr('提供商目录', 'Provider catalog')}>
          <header>
            <strong>{tr('组内优先级', 'Group priority')}</strong>
            <small>{tr('数值小的优先', 'Lower values first')}</small>
          </header>
          <ol>
            {m.rows.map(row => {
              const active = entry.provider.id === row.provider.id
              return (
                <DirectoryItem
                  key={row.provider.id}
                  entry={row}
                  m={m}
                  active={active}
                  choose={() => {
                    m.select(row.provider.id)
                    expand(true)
                    requestAnimationFrame(() => revealInspector(reduce))
                  }}
                />
              )
            })}
          </ol>
          <PageControls pages={m.pages} pending={m.loading} cacheKey="provider-management-page-size" />
        </section>
      )}
      <div id="selected-upstream" className="selected-upstream" tabIndex={-1}>
        {multiple && expanded && (
          <Button
            kind="text"
            className="back-to-directory"
            onPress={() => {
              const highlighted = document.querySelector<HTMLElement>(
                '.catalog-item[data-selected="true"] .catalog-main',
              )
              highlighted?.focus({ preventScroll: true })
              highlighted?.scrollIntoView({ behavior: reduce ? 'instant' : 'smooth', block: 'center' })
            }}
          >
            {tr('返回目录', 'Back to list')}
          </Button>
        )}
        <motion.div
          key={entry.provider.id}
          initial={reduce ? false : { opacity: 0.7, y: 4 }}
          animate={{ opacity: 1, y: 0 }}
        >
          <ProviderInspector key={entry.provider.id} m={m} entry={entry} multiple={multiple} />
        </motion.div>
      </div>
    </div>
  )
}

export function Providers(m: DirectoryModel) {
  const { tr, canOperateAdmin } = useConsole()
  const filtered = !!m.query || m.state !== 'all' || m.format !== 'all'
  const selected = m.rows.find(row => row.provider.id === m.selectedId) ?? m.rows[0]
  const multiple = m.count > 1 || filtered
  const [compare, showComparison] = useState(false)
  const comparing = m.count > 1 && compare
  useEffect(() => {
    if (m.requestedId || m.count < 2) showComparison(false)
  }, [m.requestedId, m.count])
  function openCompared(id: string) {
    m.select(id)
    showComparison(false)
    requestAnimationFrame(() => {
      const panel = document.getElementById('selected-upstream')
      panel?.focus({ preventScroll: true })
      panel?.scrollIntoView({ behavior: 'instant', block: 'nearest' })
    })
  }
  const caption = !canOperateAdmin
    ? tr('审计视图 · 查看上游接入状态与组内调度。', 'Audit view · Inspect connections and routing settings.')
    : m.count > 1
      ? tr(
          '按当前分组查看接入状态，选择提供商调整配置。',
          'Review setup by routing group and select a provider to configure.',
        )
      : tr(
          '配置上游服务、接口和模型，按分组管理调度。',
          'Connect services, configure models and route by group.',
        )
  return (
    <div className="screen stack provider-screen" aria-busy={m.loading}>
      <PageTitle title={tr('提供商', 'Providers')} details={caption}>
        <Refresh onRefresh={m.reload} loading={m.loading} />
        {m.count > 1 && (
          <Button aria-pressed={comparing} onPress={() => showComparison(!comparing)}>
            {comparing ? <PanelsTopLeft size={15} /> : <Table2 size={15} />}
            {comparing ? tr('接入详情', 'Setup') : tr('对比', 'Compare')}
          </Button>
        )}
        {canOperateAdmin && m.count > 0 && (
          <Button
            kind="primary"
            disabled={m.group.busy || !m.routingReady || m.group.selected === 'new'}
            onPress={m.create}
          >
            <Plus size={15} />
            {tr('新增提供商', 'Add provider')}
          </Button>
        )}
      </PageTitle>
      <Policy m={m} />
      {m.stale && (
        <div className="data-alert" role="alert">
          {tr('刷新失败，仍在显示上次数据。', 'Refresh failed. Showing previous data.')}
          <Button onPress={m.reload}>{tr('重试', 'Retry')}</Button>
        </div>
      )}
      {multiple && <Filters m={m} />}
      {m.loading && !m.count ? (
        <div className="loading-providers" role="status">
          {tr('加载提供商…', 'Loading providers…')}
        </div>
      ) : m.failed ? (
        <div className="data-alert" role="alert">
          {tr('无法加载提供商。', 'Could not load providers.')}
          <Button onPress={m.reload}>{tr('重试', 'Retry')}</Button>
        </div>
      ) : selected && comparing ? (
        <Compare m={m} choose={openCompared} />
      ) : selected ? (
        <Directory m={m} entry={selected} multiple={multiple} />
      ) : filtered ? (
        <Blank reset={m.reset}>{tr('没有符合条件的提供商', 'No matching providers')}</Blank>
      ) : (
        <NoProviders m={m} />
      )}
      <Pending m={m} />
    </div>
  )
}
