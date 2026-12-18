import { test } from 'node:test'
import assert from 'node:assert/strict'
import { statusTone } from '../src/shared/status.ts'

test('任务、健康监测和审批共用同一组状态语义', () => {
  for (const [tone, values] of Object.entries({
    info: ['处理中', '运行中', '未读'],
    good: ['已完成', '健康', '隧道在线', '已支付', '已处理', '已发放'],
    warn: ['待审核', '波动', '待发放'],
    bad: ['失败', '已拒绝', '离线', '不可用'],
    plain: ['总任务数', '已取消', '未启用', '已停用', '未使用', '未知'],
  }))
    for (const value of values) assert.equal(statusTone(value), tone, value)
})
