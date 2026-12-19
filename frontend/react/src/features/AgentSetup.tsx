import { useEffect, useMemo, useState } from 'react'
import { ArrowUpRight } from 'lucide-react'
import { ref } from 'vue'
import { meApi } from '@/api/me'
import { agents, skies } from '@/views/public/home/gateway'
import { useCliSetup, cliNames } from '@/views/public/homeConfig'
import { availableModels, canConfigureAgent } from '@/features/models/utils/availableModels'
import { AgentChoices } from '../shared/AgentChoices'
import { useConsole } from '../console/store'
import { Card, PageTitle, Refresh, ViewLink } from '../shared/Structure'
import { Copy } from '../shared/Copy'
import { Button, Segments, Select, NavLink } from '../ui/Controls'

interface Resources {
  base?: string
  models?: string[]
  keys?: number
}

function useAgentResources() {
  const [resources, set] = useState<Resources>()
  const [version, refresh] = useState(0)
  useEffect(() => {
    const controller = new AbortController()
    set(undefined)
    // Keep failures independent. A failed catalog must not erase a valid endpoint.
    void Promise.allSettled([
      meApi.getClientConfig().then(({ base_url }) => {
        const url = new URL(base_url)
        if (
          !['https:', 'http:'].includes(url.protocol) ||
          url.username ||
          url.password ||
          url.search ||
          url.hash
        )
          throw new Error('Invalid gateway URL')
        return url.href.replace(/\/+$/, '')
      }),
      availableModels(controller.signal).then(list => list.filter(canConfigureAgent).map(m => m.name)),
      meApi.getApiKeys().then(keys => keys.filter(k => k.is_active && !k.is_locked).length),
    ]).then(([config, models, keys]) => {
      if (controller.signal.aborted) return
      set({
        base: config.status === 'fulfilled' ? config.value : undefined,
        models: models.status === 'fulfilled' ? models.value : undefined,
        keys: keys.status === 'fulfilled' ? keys.value : undefined,
      })
    })
    return () => controller.abort()
  }, [version])
  return { resources, reload: async () => refresh(n => n + 1) }
}

export function AgentSetup() {
  const { tr, info, navigate, role } = useConsole()
  const query = new URL(info.fullPath, location.origin).searchParams
  const agent = agents.find(a => a.id === query.get('agent'))
  const family =
    skies.find(s => s.id === query.get('api')) ?? skies.find(s => s.id === agent?.family) ?? skies[0]
  const { resources, reload } = useAgentResources()
  const { base, models, keys } = resources ?? {}
  const requested = query.get('model')
  const model = requested
    ? models?.find(name => name === requested)
    : models?.length === 1
      ? models[0]
      : undefined
  const endpoint = base && (family.id === 'openai' ? `${base}/v1` : base)
  const setup = useMemo(
    () => (base && model ? useCliSetup(ref(family.cli), base, model) : null),
    [family.cli, base, model],
  )
  const templateFor = { codex: 'codex', claude: 'claudecode', gemini: 'geminicli' } as const
  const showTemplate = !agent || agent.id === templateFor[family.cli]
  const select = (values: { model?: string; api?: string }) => {
    const params = new URLSearchParams()
    if (agent) params.set('agent', agent.id)
    if (values.api || query.has('api')) params.set('api', values.api ?? family.id)
    const name = values.model ?? model
    if (name) params.set('model', name)
    navigate(`/lab/gateway?${params}`)
  }
  const missing = [
    !base && tr('网关地址', 'endpoint'),
    !models && tr('可用模型', 'models'),
    keys === undefined && tr('密钥状态', 'key status'),
  ].filter(Boolean)
  const choose = tr('选择模型', 'Choose a model')
  return (
    <>
      <PageTitle
        hero
        title={tr('Agent 接入', 'Agent setup')}
        details={tr(
          '使用当前账户的网关地址和可用模型。',
          'Use the gateway address and models available to this account.',
        )}
      >
        <NavLink className="next-page" href="/dashboard/api-keys">
          {tr('我的 API 密钥', 'My API keys')} <ArrowUpRight size={15} />
        </NavLink>
      </PageTitle>
      <AgentChoices selected={agent?.id} model={model} />
      <Card
        title={agent ? agent.name + tr(' · 接口格式', ' · API format') : tr('接口格式', 'API format')}
        aside={
          <Segments
            label={tr('选择格式', 'Choose format')}
            value={family.id}
            onChange={api => select({ api })}
            options={skies.map(s => ({ id: s.id, label: s.name }))}
          />
        }
      >
        <div className="between">
          <code>
            {family.name} · {family.method}
          </code>
          <Refresh loading={!resources} onRefresh={reload} />
        </div>
        {!resources && <p role="status">{tr('正在读取接入配置…', 'Loading setup…')}</p>}
        {resources && missing.length > 0 && (
          <div role="alert" className="data-alert">
            <span>
              {missing.join(tr('、', ', '))}
              {tr('加载失败。', ' unavailable.')}
            </span>
            <Button onPress={reload}>{tr('重试', 'Retry')}</Button>
          </div>
        )}
        {endpoint && (
          <div className="between">
            <code>{endpoint}</code>
            <Copy value={endpoint} label={tr('复制网关地址', 'Copy gateway URL')} />
          </div>
        )}
        {models && !models.length && (
          <div className="between">
            <p>{tr('当前账户暂无可用的对话模型。', 'This account has no available chat models.')}</p>
            <ViewLink path={role === 'admin' ? '/admin/models' : '/dashboard/models'}>
              {role === 'admin' ? tr('管理模型', 'Manage models') : tr('查看模型目录', 'Model catalog')}
            </ViewLink>
          </div>
        )}
        {!!models?.length && (
          <>
            {requested && !model && (
              <p role="status">
                {tr(
                  '之前选择的模型已不可用，请重新选择。',
                  'The previous model is unavailable. Choose another one.',
                )}
              </p>
            )}
            <div className="between">
              <Select
                label={choose}
                value={model ?? ''}
                onChange={name => select({ model: name })}
                options={models.map(name => ({ id: name, label: name }))}
              />
              {model && <Copy value={model} label={tr('复制模型 ID', 'Copy model ID')} />}
              <ViewLink path="/dashboard/models">{tr('查看可用模型', 'Available models')}</ViewLink>
            </div>
          </>
        )}
        {keys !== undefined && (
          <div className="between">
            <span>
              {keys
                ? `${tr('可用个人密钥', 'Active personal keys')} · ${keys}`
                : tr('当前没有启用的个人密钥。', 'No personal API key is active.')}
            </span>
            <ViewLink path="/dashboard/api-keys">
              {keys ? tr('管理密钥', 'Manage keys') : tr('前往密钥管理', 'Set up a key')}
            </ViewLink>
          </div>
        )}
      </Card>
      {setup && showTemplate && (
        <Card title={cliNames[family.cli] + tr(' 配置', ' setup')}>
          <p className="secondary">
            {tr(
              '将配置里的 your-api-key 替换为个人 API 密钥。',
              'Replace your-api-key with your personal API key.',
            )}
          </p>
          {setup.files.value.map(file => (
            <div key={file.path} className="setup-code">
              <div className="between">
                <code>{file.path}</code>
                <Copy value={file.content} label={`${tr('复制配置', 'Copy config')} ${file.path}`} />
              </div>
              <pre>{file.content}</pre>
            </div>
          ))}
        </Card>
      )}
      {agent && setup && endpoint && !showTemplate && (
        <Card title={agent.name + tr(' 接入参数', ' settings')}>
          <p className="secondary">
            {tr(
              '在支持自定义提供商的设置中填写下列参数，并使用个人 API 密钥。请确认工具支持所选接口格式。',
              'Use these values with your personal key if the tool supports custom providers and this API format.',
            )}
          </p>
          {[
            ['Base URL', endpoint],
            ['Model', model],
            ['API', family.method],
          ].map(([name, value]) => (
            <div key={name} className="between">
              <span>{name}</span>
              <code>{value}</code>
            </div>
          ))}
        </Card>
      )}
    </>
  )
}
