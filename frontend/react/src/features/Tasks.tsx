import { Eye, ExternalLink, CircleX, Video, Zap, ArrowDownRight, X } from 'lucide-react'
import type { AsyncTaskItem, AsyncTaskStatus, AsyncTaskStatsResponse } from '@/api/asyncTasks'
import { formatDateTimeCompact } from '@/utils/format'
import { useConsole } from '../console/store'
import { Button, Hint, Input, Select } from '../ui/Controls'
import { Badge, PageTitle, StatStrip, Refresh } from '../shared/Structure'
import { ServerTable, type Pagination } from '../shared/ServerTable'
import type { StatusTone } from '../shared/status'

interface TasksModel {
  tasks: AsyncTaskItem[]
  stats: AsyncTaskStatsResponse | null
  running: number
  loading: boolean
  failed: boolean
  statsFailed: boolean
  pages: Pagination
  status: string
  query: string
  filter: (status: string, query: string) => void
  reload: () => Promise<void>
  open: (task: AsyncTaskItem) => void
  usage: (task: AsyncTaskItem) => void
  cancelling: string[]
  cancel: (task: AsyncTaskItem) => void
  canCancel: (status: string) => boolean
  isVideo: (task: AsyncTaskItem) => boolean
  name: (task: AsyncTaskItem) => string
  description: (task: AsyncTaskItem) => string
  statusLabel: (status: AsyncTaskStatus) => string
}

const filters: AsyncTaskStatus[] = [
  'queued',
  'running',
  'retrying',
  'succeeded',
  'failed',
  'cancelled',
  'skipped',
]
const tones: Record<AsyncTaskStatus, StatusTone> = {
  running: 'info',
  processing: 'info',
  submitted: 'info',
  retrying: 'warn',
  queued: 'warn',
  pending: 'warn',
  completed: 'good',
  succeeded: 'good',
  failed: 'bad',
  cancelled: 'plain',
  skipped: 'plain',
}

export function Tasks(m: TasksModel) {
  const { tr, lang, canOperateAdmin } = useConsole()
  const { tasks, stats, loading, pages, status, query, filter } = m
  const title = tr('异步任务', 'Async tasks')
  const filtered = status !== 'all' || !!query
  function source(task: AsyncTaskItem) {
    if (task.provider_name) return task.provider_name
    const known: Record<string, string> = {
      scheduled: tr('定时任务', 'Scheduled'),
      daemon: tr('常驻任务', 'Daemon'),
      on_demand: tr('按需执行', 'On demand'),
      fire_and_forget: tr('后台执行', 'Background'),
      manual: tr('手动触发', 'Manual'),
      cron: tr('定时触发', 'Cron'),
    }
    return (
      [...new Set([task.kind, task.trigger])]
        .filter((key): key is string => !!key)
        .map(key => known[key] ?? key)
        .join(' · ') ||
      task.owner_instance ||
      '—'
    )
  }
  function summary(task: AsyncTaskItem) {
    if (task.cancel_requested && m.canCancel(task.status))
      return tr('已提交取消请求', 'Cancellation requested')
    if (task.has_error || task.error_message)
      return canOperateAdmin
        ? task.error_message || tr('查看详情了解失败原因', 'Open details for the error')
        : tr('任务失败', 'Task failed')
    if (task.prompt || task.progress_message) return m.description(task)
    return task.id
  }
  const count = new Intl.NumberFormat(lang === 'zh' ? 'zh-CN' : 'en-US')
  const statusTotal = (id: AsyncTaskStatus, value: number | undefined) => {
    if (value == null) return '—'
    if (!value) return '0'
    const selected = status === id && !query
    return (
      <button
        type="button"
        className="report-count"
        data-warning={id === 'failed' || undefined}
        aria-pressed={selected}
        aria-label={`${m.statusLabel(id)} · ${count.format(value)}`}
        title={
          selected
            ? tr('清除筛选', 'Clear filters')
            : tr('查看此状态的全部任务', 'View all tasks with this status')
        }
        onClick={() => filter(selected ? 'all' : id, '')}
      >
        {count.format(value)}
        <ArrowDownRight size={14} aria-hidden />
      </button>
    )
  }
  return (
    <div className="stack screen task-screen">
      <PageTitle
        title={title}
        details={tr('全站任务统计，筛选仅影响下方列表。', 'Gateway totals. Filters apply to the list below.')}
      >
        <Refresh onRefresh={m.reload} loading={loading} />
      </PageTitle>
      <StatStrip
        data={[
          [
            tr('全部任务', 'All runs'),
            stats ? count.format(stats.total) : '—',
            stats?.registered_tasks != null
              ? tr('已注册任务类型 ', 'Registered types ') + count.format(stats.registered_tasks)
              : null,
          ],
          [tr('处理中', 'Running'), statusTotal('running', stats ? m.running : undefined)],
          [
            tr('排队中', 'Queued'),
            statusTotal(
              'queued',
              stats ? (stats.by_status.queued ?? stats.by_status.pending ?? 0) : undefined,
            ),
          ],
          [
            tr('已完成', 'Completed'),
            statusTotal(
              'succeeded',
              stats ? (stats.by_status.succeeded ?? stats.by_status.completed ?? 0) : undefined,
            ),
          ],
          [tr('失败', 'Failed'), statusTotal('failed', stats ? (stats.by_status.failed ?? 0) : undefined)],
        ]}
      />
      {(m.failed || m.statsFailed) && (
        <div role="alert" className="data-alert">
          <div>
            {m.statsFailed && (
              <p>
                {tr('任务统计加载失败。', 'Task totals could not be loaded.')}
                {stats && tr(' 显示上次统计。', ' Showing previous totals.')}
              </p>
            )}
            {m.failed && (
              <p>
                {tr('任务列表加载失败。', 'Task list could not be loaded.')}
                {tasks.length > 0 && tr(' 显示上次记录。', ' Showing previous records.')}
              </p>
            )}
          </div>
          <Button busy={loading} onPress={m.reload}>
            {tr('重试', 'Retry')}
          </Button>
        </div>
      )}
      <ServerTable
        rows={tasks}
        pending={loading}
        pages={pages}
        label={title}
        cacheKey="async-tasks-page-size"
        select={canOperateAdmin ? m.open : undefined}
        empty={
          m.failed
            ? tr('当前列表暂不可用', 'Task list unavailable')
            : filtered
              ? tr('没有匹配的任务', 'No matching tasks')
              : tr('暂无异步任务', 'No async tasks')
        }
        reset={filtered ? () => filter('all', '') : undefined}
        toolbar={
          <>
            <span className="task-matches" aria-live="polite">
              {loading
                ? tr('正在读取…', 'Loading…')
                : m.failed
                  ? '—'
                  : (filtered ? tr('当前匹配 ', 'Matching ') : tr('共 ', 'Total ')) +
                    count.format(pages.total)}
            </span>
            <Select
              label={tr('任务状态', 'Status')}
              value={status}
              onChange={s => filter(s, query)}
              options={[
                { id: 'all', label: tr('全部状态', 'All statuses') },
                ...filters.map(id => ({ id, label: m.statusLabel(id) })),
              ]}
            />
            <Input
              type="search"
              className="text-field task-query"
              aria-label={tr('任务键', 'Task key')}
              placeholder={tr('按任务键筛选', 'Filter by task key')}
              value={query}
              onChange={e => filter(status, e.target.value)}
            />
            {filtered && (
              <Button kind="text" onPress={() => filter('all', '')}>
                <X size={13} />
                {tr('清除筛选', 'Clear filters')}
              </Button>
            )}
          </>
        }
        columns={[
          {
            key: 'name',
            label: tr('任务', 'Task'),
            render: task => (
              <div className="task-prefix">
                {m.isVideo(task) ? <Video size={15} /> : <Zap size={15} />}
                <div>
                  <div className="task-text" title={m.name(task)}>
                    {m.name(task)}
                  </div>
                  <small className="task-text" title={summary(task)}>
                    {summary(task)}
                  </small>
                </div>
              </div>
            ),
          },
          {
            key: 'source',
            label: tr('来源 / 发起人', 'Source / initiator'),
            render: task => (
              <div className="task-source">
                <span>{source(task)}</span>
                {(task.username || task.created_by) && (
                  <small className="task-text">{task.username || task.created_by}</small>
                )}
              </div>
            ),
          },
          {
            key: 'status',
            label: tr('状态', 'Status'),
            render: task => (
              <>
                <Badge marked tone={tones[task.status]}>
                  {m.statusLabel(task.status)}
                </Badge>
                {task.progress_percent > 0 && m.canCancel(task.status) && (
                  <small>{task.progress_percent}%</small>
                )}
              </>
            ),
          },
          {
            key: 'config',
            label: tr('参数', 'Parameters'),
            render: task =>
              [
                task.duration_seconds != null ? `${task.duration_seconds} s` : '',
                task.attempt != null
                  ? tr('尝试 ', 'Attempt ') +
                    task.attempt +
                    (task.max_attempts != null ? ` / ${task.max_attempts}` : '')
                  : '',
                task.resolution,
                task.aspect_ratio,
              ]
                .filter(Boolean)
                .join(' · ') || '—',
          },
          {
            key: 'time',
            label: tr('创建 / 结束', 'Created / finished'),
            render: task => {
              const end = task.finished_at || task.completed_at
              return (
                <div>
                  {formatDateTimeCompact(task.created_at)}
                  {end && <small>{formatDateTimeCompact(end)}</small>}
                </div>
              )
            },
          },
          ...(canOperateAdmin
            ? [
                {
                  key: 'actions',
                  label: tr('操作', 'Actions'),
                  className: 'actions-col',
                  render: (task: AsyncTaskItem) => (
                    <div className="actions">
                      <Hint text={tr('任务详情', 'Task details')}>
                        <Button
                          kind="icon"
                          aria-label={tr('任务详情', 'Task details')}
                          onPress={() => m.open(task)}
                        >
                          <Eye size={16} />
                        </Button>
                      </Hint>
                      {m.isVideo(task) && (
                        <Hint text={tr('使用记录', 'Usage details')}>
                          <Button
                            kind="icon"
                            aria-label={tr('使用记录', 'Usage details')}
                            onPress={() => m.usage(task)}
                          >
                            <ExternalLink size={16} />
                          </Button>
                        </Hint>
                      )}
                      {m.canCancel(task.status) && (
                        <Hint
                          text={
                            task.cancel_requested
                              ? tr('已提交取消请求', 'Cancellation requested')
                              : tr('取消任务', 'Cancel task')
                          }
                        >
                          <Button
                            kind="icon"
                            busy={m.cancelling.includes(task.id)}
                            disabled={task.cancel_requested}
                            aria-label={
                              task.cancel_requested
                                ? tr('已提交取消请求', 'Cancellation requested')
                                : tr('取消任务', 'Cancel task')
                            }
                            onPress={() => m.cancel(task)}
                          >
                            <CircleX size={16} />
                          </Button>
                        </Hint>
                      )}
                    </div>
                  ),
                },
              ]
            : []),
        ]}
      />
    </div>
  )
}
