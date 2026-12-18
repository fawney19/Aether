import { useState } from 'react'
import { PanelRight, RotateCcw } from 'lucide-react'
import { ConnectionCard } from './FirstConnection'
import { useConsole } from '../console/store'
import { tempos, type Tempo } from '../domain/workspace'
import { Card } from '../shared/Structure'
import { Trend } from '../shared/Trend'
import { Button, Segments, Switch } from '../ui/Controls'
import { Panel } from '../ui/Feedback'
import { timing, useTiming } from '../ui/Timing'
import type { Layers } from '../brand/GatewayLayers'
import '../styles/studio.css'

const observations = [
  [4814, 18, 126],
  [6120, 14, 109],
  [4998, 21, 184],
  [7903, 32, 223],
  [6451, 27, 153],
  [7148, 33, 136],
  [8469, 21, 241],
]

export function MotionStudio() {
  const { options, change, tr } = useConsole()
  const { rate, reduce, system } = useTiming()
  const [run, replay] = useState(0)
  const [open, setOpen] = useState(false)
  const [selected, select] = useState(0)
  const [done, finish] = useState([false, false, false])
  const rows = [
    [
      tr('API 端点', 'API endpoints'),
      tr('连接模型服务', 'Connect your provider'),
      tr('选择一个接口格式，再填入上游地址。', 'Choose an API format and enter your upstream URL.'),
    ],
    [
      tr('上游凭证', 'Credentials'),
      tr('为端点添加凭证', 'Assign credentials'),
      tr(
        '选择能访问这个端点的服务商密钥或授权账号。',
        'Choose a provider key or account with access to this endpoint.',
      ),
    ],
    [
      tr('模型关联', 'Model links'),
      tr('选择可用模型', 'Link your models'),
      tr(
        '关联模型后，Agent 就可以通过网关请求它。',
        'Link a model so your agent can request it through the gateway.',
      ),
    ],
  ]
  const layers = rows.map(([label], i) => ({ label, done: done[i] })) as Layers
  const complete = done.every(Boolean)
  const series = observations.map(([requests, tokens, response], i) => ({
    label: tr('6月' + (10 + i) + '日', 'Jun ' + (10 + i)),
    requests,
    tokens: tokens * 10000,
    response,
  }))
  function reset() {
    replay(n => n + 1)
    select(0)
    finish([false, false, false])
  }
  function advance() {
    if (complete) return reset()
    const next = done.map((v, i) => i === selected || v)
    const index = next.indexOf(false)
    finish(next)
    if (index !== -1) select(index)
  }
  const paceControl = (
    <Segments
      label={tr('速度', 'Speed')}
      value={options.tempo}
      disabled={reduce}
      options={(Object.keys(tempos) as Tempo[]).map(id => ({
        id,
        label: tr(tempos[id], { normal: 'Normal', quick: 'Quick', calm: 'Calm' }[id]),
      }))}
      onChange={tempo => change({ ...options, tempo })}
    />
  )
  const toggle = (
    <Switch
      className="reduce-motion-switch"
      label={tr('减少动态效果', 'Reduce motion')}
      checked={reduce}
      disabled={system}
      onChange={reduced => change({ ...options, reduced })}
    >
      {tr('减少动态效果', 'Reduce motion')}
    </Switch>
  )
  const replayButton = (
    <Button onPress={reset}>
      <RotateCcw size={15} />
      {tr('重播', 'Replay')}
    </Button>
  )
  return (
    <>
      <div className="motion-toolbar">
        <div className="actions">
          {paceControl}
          {toggle}
        </div>
        <div className="actions">
          <Button kind="text" onPress={() => setOpen(true)}>
            <PanelRight size={15} />
            {tr('打开抽屉', 'Open drawer')}
          </Button>
          {replayButton}
        </div>
      </div>
      <div className="motion-demo stack" key={run}>
        <ConnectionCard
          name={tr('模拟接入', 'Connection demo')}
          title={complete ? tr('三项配置已完成', 'All three steps complete') : rows[selected][1]}
          description={
            complete
              ? tr(
                  '演示到这里结束，没有写入任何提供商配置。',
                  'The demo is complete. No provider settings have changed.',
                )
              : rows[selected][2]
          }
          action={
            complete
              ? tr('再试一次', 'Try again')
              : done[selected]
                ? tr('下一项', 'Next step')
                : tr('模拟完成这一步', 'Complete this step')
          }
          selected={selected}
          layers={layers}
          onChange={select}
          onPress={advance}
        />
        <Card
          title={tr('每日趋势', 'Daily trend')}
          aside={<small>{tr('示例数据', 'Sample data')}</small>}
          flush
        >
          <Trend series={series} />
        </Card>
      </div>
      <Panel
        open={open}
        onChange={setOpen}
        title={tr('动效节奏', 'Motion timing')}
        description={tr('调节会应用到当前浏览器中的控制台。', 'Changes apply to this browser’s console.')}
      >
        <div className="stack">
          {paceControl}
          {toggle}
          <dl className="duration-list">
            {(Object.keys(timing) as (keyof typeof timing)[]).map((key, i) => (
              <div key={key}>
                <dt>{tr(['按下', '切换', '展开', '场景'][i], key)}</dt>
                <dd>
                  <span className="duration-track" aria-hidden>
                    <i style={{ width: (reduce ? 0 : (timing[key] / timing.scene) * 100) + '%' }} />
                  </span>
                  {Math.round(timing[key] * rate)} ms
                </dd>
              </div>
            ))}
          </dl>
        </div>
        <div className="panel-actions">
          <Button kind="primary" onPress={() => setOpen(false)}>
            {tr('完成', 'Done')}
          </Button>
        </div>
      </Panel>
    </>
  )
}
