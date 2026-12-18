export type StatusTone = 'plain' | 'info' | 'good' | 'warn' | 'bad'

// Match full labels so negative forms such as 未启用 never inherit a positive tone.
const labels = new Map<string, StatusTone>()
function register(tone: StatusTone, values: string[]) {
  for (const value of values) labels.set(value, tone)
}
register('info', ['处理中', '运行中', '进行中', '未读'])
register('good', [
  '成功',
  '已完成',
  '完成',
  '已启用',
  '启用',
  '可用',
  '在线',
  '隧道在线',
  '健康',
  '正常',
  '运行正常',
  '已付款',
  '已支付',
  '已通过',
  '已处理',
  '已发放',
  '已读',
])
register('warn', ['波动', '延迟偏高', '待审核', '待审批', '待处理', '待发放', '待支付', '等待中', '排队中'])
register('bad', ['失败', '请求失败', '异常', '已拒绝', '拒绝', '错误', '离线', '不可用', '连接失败'])

export function statusTone(value: string): StatusTone {
  return labels.get(value) ?? 'plain'
}
