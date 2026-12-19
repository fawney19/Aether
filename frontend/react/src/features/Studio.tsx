import { useState } from 'react'
import { MotionStudio } from './MotionStudio'
import { Change } from '../ui/Motion'
import { Check, RotateCcw, ArrowRight } from 'lucide-react'
import { agents, skies, type Family } from '@/views/public/home/gateway'
import { agentPaths } from '@/views/public/home/agentPaths'
import { AgentSetup } from './AgentSetup'
import { useConsole } from '../console/store'
import { labPages } from '../console/lab'
import { AppearanceBody } from '../console/Appearance'
import { resolveSkin } from '../skins/registry'
import { Badge, Card, PageTitle, Status } from '../shared/Structure'
import { Copy } from '../shared/Copy'
import { Button, Input, Segments, Select, Switch } from '../ui/Controls'
import { Panel } from '../ui/Feedback'

const swatches = [
  'canvas',
  'surface',
  'soft',
  'line',
  'ink',
  'sub',
  'quiet',
  'active',
  'ok',
  'warn',
  'error',
  'action',
] as const

function Skins() {
  const { options, tr, lang } = useConsole()
  const skin = resolveSkin(options.skin)
  return (
    <div className="settings-pair">
      <div className="stack">
        <PageTitle
          hero
          title={lang === 'zh' ? skin.title : skin.id}
          details={tr(skin.subtitle, 'Active theme')}
        />
        <Card title={tr('界面配色', 'Color tokens')}>
          <div className="swatch-grid">
            {swatches.map(token => (
              <div className="swatch" key={token}>
                <i style={{ background: `var(--${token})` }} />
                <code>{token}</code>
                <Copy value={`var(--${token})`} label={`${tr('复制变量', 'Copy token')} ${token}`} />
              </div>
            ))}
          </div>
        </Card>
      </div>
      <Card>
        <AppearanceBody />
      </Card>
    </div>
  )
}
function Components() {
  const { tr } = useConsole()
  const [value, setValue] = useState('')
  const [selected, setSelected] = useState<Family>('openai')
  const [enabled, setEnabled] = useState(true)
  const [opened, setOpened] = useState(false)
  const index = Math.max(0, skies.findIndex(s => s.id === selected))
  const sky = skies[index]
  const agent = agents.find(a => a.family === sky.id) ?? agents[0]
  const reset = () => {
    setValue('')
    setSelected('openai')
    setEnabled(true)
  }
  const path =
    sky.id === 'openai'
      ? '/v1/responses'
      : sky.id === 'claude'
        ? '/v1/messages'
        : '/v1beta/models/{model}:generateContent'
  return (
    <div className="studio-grid controls-demo">
      <Card
        title={tr('模拟接入', 'Connection demo')}
        aside={
          <Button kind="text" onPress={reset}>
            <RotateCcw size={14} />
            {tr('重置', 'Reset')}
          </Button>
        }
      >
        <div className="stack">
          <label className="field">
            <span>{tr('名称', 'Name')}</span>
            <Input
              className="text-field"
              placeholder={tr('输入示例名称', 'Example name')}
              value={value}
              onChange={e => setValue(e.target.value)}
              maxLength={80}
            />
          </label>
          <div className="field">
            <span>{tr('接口格式', 'API format')}</span>
            <Select
              label={tr('接口格式', 'API format')}
              value={selected}
              onChange={setSelected}
              options={skies.map(s => ({ id: s.id, label: s.name }))}
            />
          </div>
          <Switch after label={tr('启用示例', 'Enable demo')} checked={enabled} onChange={setEnabled}>
            {tr('启用示例', 'Enable demo')}
          </Switch>
          <div className="actions">
            <Button kind="primary" onPress={() => setOpened(true)} disabled={!enabled}>
              {tr('预览弹窗', 'Show dialog')}
              <ArrowRight size={15} />
            </Button>
          </div>
        </div>
      </Card>
      <Card
        title={tr('接入预览', 'Live preview')}
        aside={
          <Badge tone={enabled ? 'good' : 'plain'} marked>
            {enabled ? tr('已启用', 'Enabled') : tr('已停用', 'Disabled')}
          </Badge>
        }
      >
        <div className="stack">
          <Change index={index} className="demo-route">
            <div className="demo-identity">
              <svg width={34} height={34} viewBox="0 0 40 40" aria-hidden>
                <path fill="currentColor" fillRule="evenodd" d={agentPaths[agent.id]} />
              </svg>
              <div>
                <h3>{value.trim() || agent.name}</h3>
                <p>
                  {sky.name} · {sky.method}
                </p>
              </div>
            </div>
            <div className="demo-code">
              <code>{path}</code>
              <Copy value={path} label={tr('复制接口路径', 'Copy API path')} />
            </div>
          </Change>
          <div className="field">
            <span>{tr('状态样式', 'Status styles')}</span>
            <div className="actions">
              <Status value="成功">{tr('成功', 'Success')}</Status>
              <Status value="处理中">{tr('处理中', 'In progress')}</Status>
              <Badge tone="warn" marked>
                {tr('待审核', 'Pending')}
              </Badge>
              <Status value="失败">{tr('失败', 'Failed')}</Status>
            </div>
          </div>
          <small>
            {tr(
              '这里的操作只影响示例，不会创建连接。',
              'This is a local sample. No connection will be created.',
            )}
          </small>
        </div>
      </Card>
      <Panel
        modal
        open={opened}
        onChange={setOpened}
        title={value.trim() || agent.name}
        description={tr(
          '仅预览组件，不会修改账户配置。',
          'Local preview only. Account settings will not be changed.',
        )}
      >
        <div className="demo-route">
          <h3>
            {sky.name} · {sky.method}
          </h3>
          <div className="demo-code">
            <code>{path}</code>
          </div>
        </div>
        <div className="panel-actions">
          <Button kind="primary" onPress={() => setOpened(false)}>
            <Check size={15} />
            {tr('完成', 'Done')}
          </Button>
        </div>
      </Panel>
    </div>
  )
}

export default function Studio() {
  const { info, tr, navigate } = useConsole()
  const current = labPages.find(tab => info.name === `lab-${tab.id}`) ?? labPages[0]
  if (current.id === 'gateway')
    return (
      <div className="react-view screen stack studio">
        <AgentSetup />
      </div>
    )
  return (
    <div className="react-view screen stack studio">
      <PageTitle title={tr(current.zh, current.en)}>
        <Segments
          label={tr('切换预览', 'Select preview')}
          value={current.id}
          options={labPages
            .filter(tab => tab.id !== 'gateway')
            .map(tab => ({ id: tab.id, label: tr(tab.zh, tab.en) }))}
          onChange={id => navigate(`/lab/${id}`)}
        />
      </PageTitle>
      {current.id === 'skins' ? <Skins /> : current.id === 'components' ? <Components /> : <MotionStudio />}
    </div>
  )
}
