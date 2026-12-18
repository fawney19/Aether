import type { DailyReport, ChannelReport } from '@/api/dailyInsights'
import { dimensionNames, groupLabel, type Translate } from './format'

type Cell = string | number | boolean | null | undefined
export function csvCell(cell: Cell) {
  let text = String(cell ?? '')
  if (typeof cell === 'string' && /^\s*[=+@-]/.test(text) && !/^-?\d+(\.\d+)?$/.test(text)) text = `'${text}`
  return `"${text.replaceAll('"', '""')}"`
}

// Define each CSV column once so a translated header cannot drift from its value.
type Column<R> = [string, (row: R) => Cell]
function table<R>(rows: R[], columns: Column<R>[]): Cell[][] {
  return [
    columns.map(([title]) => title),
    ...rows.map(row => columns.map(([, read]) => read(row))),
  ]
}

function costRows(report: DailyReport, t: Translate): Cell[][] {
  const b = report.budget
  return [
    [t('月预算', 'Monthly budget'), b.limit, t('月累计', 'Month to date'), b.spent,
      t('预估月底', 'Projected month-end'), b.forecast, t('截至当日费用完整', 'Costs complete to date'), b.complete],
    [t('预算余额', 'Remaining budget'), b.remaining, t('剩余天数', 'Remaining days'), b.remaining_days,
      t('日均可用', 'Daily allowance'), b.daily_allowance, t('预估超支', 'Projected excess'), b.projected_excess,
      t('预测样本天数', 'Sample days'), b.sample_days],
    [t('开始时间（含）', 'From (inclusive)'), report.from, t('截止时间（不含）', 'Until (exclusive)'), report.until],
    [t('当日首字节 P95 (ms)', 'Selected day first byte P95 (ms)'), report.first_byte_p95_ms,
      t('当日响应 P95 (ms)', 'Selected day response P95 (ms)'), report.latency_p95_ms],
    [t('充值余额实扣变化', 'Recharge debit change'), report.allocation_change?.recharge,
      t('赠金实扣变化', 'Gift debit change'), report.allocation_change?.gift,
      t('套餐抵扣变化', 'Quota change'), report.allocation_change?.quota,
      t('透支变化', 'Overdraft change'), report.allocation_change?.overdraft],
    [t('应计变化', 'Billable change'), report.change?.delta,
      t('数量影响', 'Volume effect'), report.change?.volume, t('均价影响', 'Price effect'), report.change?.per_request],
    [],
    ...table(report.series, [
      [t('日期', 'Date'), d => d.day], [t('请求', 'Requests'), d => d.requests],
      [t('成功', 'Successful'), d => d.succeeded], [t('失败', 'Failed'), d => d.failed],
      [t('取消', 'Cancelled'), d => d.cancelled], ['Tokens', d => d.total_tokens],
      [t('输入 Tokens', 'Input tokens'), d => d.input_tokens], [t('输出 Tokens', 'Output tokens'), d => d.output_tokens],
      [t('缓存读取 Tokens', 'Cache read tokens'), d => d.cache_read_tokens],
      [t('缓存写入 Tokens', 'Cache write tokens'), d => d.cache_write_tokens],
      [t('基础价', 'Rated'), d => d.rated], [t('应计', 'Billable'), d => d.billable],
      [t('套餐抵扣', 'Quota'), d => d.quota], [t('赠金实扣', 'Gift debit'), d => d.gift],
      [t('充值余额实扣', 'Recharge debit'), d => d.recharge], [t('透支', 'Overdraft'), d => d.overdraft],
      [t('钱包消耗', 'Wallet consumed'), d => d.wallet_consumed], [t('钱包实扣', 'Wallet debit'), d => d.wallet_debit],
      [t('缓存全价估算', 'Estimated uncached cost'), d => d.cache_full],
      [t('缓存读取费用', 'Cache read cost'), d => d.cache_read], [t('缓存写入费用', 'Cache write cost'), d => d.cache_write],
      [t('缓存计价样本', 'Cache pricing samples'), d => d.cache_samples],
      [t('有用量记录', 'Measured'), d => d.measured], [t('已分摊', 'Allocated'), d => d.allocated],
      [t('已结算', 'Settled'), d => d.settled], [t('已计价', 'Priced'), d => d.priced],
      [t('已作废', 'Voided'), d => d.voided], [t('费用完整', 'Complete cost'), d => d.complete],
      [t('历史缺失', 'History gap'), d => d.history_gap],
      [t('首字节样本', 'First byte samples'), d => d.first_byte_samples],
      [t('首字节总时长 (ms)', 'First byte total (ms)'), d => d.first_byte_sum_ms],
      [t('响应样本', 'Response samples'), d => d.response_samples],
      [t('响应总时长 (ms)', 'Response total (ms)'), d => d.response_sum_ms],
    ]),
    [],
    ...table(report.groups, [
      [dimensionNames(t)[report.group_by], g => groupLabel(g, t)], ['ID', g => g.id],
      [t('其余分组', 'Remaining groups'), g => g.other],
      [t('前日请求', 'Previous requests'), g => g.previous.requests], [t('当日请求', 'Requests'), g => g.current.requests],
      [t('前日应计', 'Previous billable'), g => g.previous.billable], [t('当日应计', 'Billable'), g => g.current.billable],
      [t('变化', 'Change'), g => g.change?.delta], [t('数量影响', 'Volume effect'), g => g.change?.volume],
      [t('均价影响', 'Price effect'), g => g.change?.per_request],
      [t('当日已结算', 'Settled'), g => g.current.settled], [t('当日已计价', 'Priced'), g => g.current.priced],
      [t('当日已作废', 'Voided'), g => g.current.voided], [t('当日已分摊', 'Allocated'), g => g.current.allocated],
    ]),
  ]
}

function channelRows(report: ChannelReport, t: Translate): Cell[][] {
  const all = new Set(report.series)
  const rows = table([...report.series, ...report.providers], [
    [t('日期', 'Date'), r => r.day],
    [t('渠道', 'Channel'), r => all.has(r) ? t('全部', 'All') : r.label || r.provider_id || t('未分配', 'Unassigned')],
    ['ID', r => r.provider_id], [t('全站合计', 'All providers'), r => all.has(r)],
    [t('首次成功', 'First success'), r => r.first_success], [t('首次尝试', 'First attempts'), r => r.first_attempts],
    [t('重试请求', 'Retried requests'), r => r.retried], [t('挽回', 'Recovered'), r => r.recovered],
    [t('最终成功', 'Final success'), r => r.final_success], [t('最终失败', 'Final failed'), r => r.final_failed],
    [t('取消', 'Cancelled'), r => r.cancelled], [t('无轨迹', 'Missing trace'), r => r.missing_trace],
    [t('尝试数', 'Attempts'), r => r.attempts], [t('成功尝试', 'Successful attempts'), r => r.attempt_success],
    [t('失败尝试', 'Failed attempts'), r => r.attempts_failed], ['429', r => r.rate_limited], ['5xx', r => r.upstream_errors],
    [t('尝试 P95 (ms)', 'Attempt P95 (ms)'), r => r.latency_p95_ms],
    [t('尝试延迟样本', 'Attempt latency samples'), r => r.latency_samples],
    [t('首字节 P95 (ms)', 'First byte P95 (ms)'), r => r.first_byte_p95_ms],
    [t('首字节样本', 'First byte samples'), r => r.first_byte_samples],
    [t('已记录上游成本', 'Recorded upstream cost'), r => r.upstream_cost],
    [t('计价样本', 'Cost samples'), r => r.cost_samples], [t('最终请求', 'Final requests'), r => r.final_requests],
    [t('历史缺失', 'History gap'), r => report.gaps.includes(r.day)],
  ])
  if (!report.recoveries.length) return rows
  return [
    ...rows,
    [],
    ...table(report.recoveries, [
      [t('日期', 'Date'), () => report.date],
      [t('首试失败渠道', 'Failed first provider'), route => route.from_name],
      [t('首试渠道 ID', 'First provider ID'), route => route.from_id],
      [t('首次重试成功渠道', 'Successful retry provider'), route => route.to_name],
      [t('挽回渠道 ID', 'Recovery provider ID'), route => route.to_id],
      [t('挽回请求', 'Recovered requests'), route => route.requests],
    ]),
  ]
}

export function reportCsv(report: DailyReport | ChannelReport, t: Translate) {
  const rows: Cell[][] = [
    [t('日报日期', 'Report date'), report.date, t('时区', 'Time zone'), report.timezone, 'USD'],
    [t('范围', 'Scope'), 'budget' in report ? report.scope : 'channels', t('生成时间', 'Generated at'), report.generated_at],
    ...('budget' in report ? costRows(report, t) : channelRows(report, t)),
  ]
  return `\uFEFF${rows.map(row => row.map(csvCell).join(',')).join('\r\n')}`
}

export function downloadReport(report: DailyReport | ChannelReport, t: Translate) {
  const url = URL.createObjectURL(new Blob([reportCsv(report, t)], { type: 'text/csv;charset=utf-8' }))
  const a = document.createElement('a')
  a.href = url
  const name = 'budget' in report ? `${report.scope}-${report.group_by}` : 'channels'
  a.download = `aether-${name}-${report.date}.csv`
  a.click()
  setTimeout(() => URL.revokeObjectURL(url), 1000)
}
