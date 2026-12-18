import { useState } from 'react'
import {
  ArrowUpRight,
  ArrowRight,
  Blocks,
  Fingerprint,
  Globe2,
  KeyRound,
  Layers,
  Network,
  NotepadText,
  Pencil,
  Power,
  Settings2,
  Trash2,
  X,
} from 'lucide-react'
import { safeExternalWebUrl } from '@/utils/navigationSecurity'
import { isKeyManagedProviderType } from '@/features/providers/utils/providerTypeUtils'
import {
  providerSetup,
  type SetupStep,
  type ResourceState,
} from '@/features/providers/utils/providerReadiness'
import { useConsole } from '../../console/store'
import { Button, PlainButton } from '../../ui/Controls'
import { ActionMenu, type MenuAction } from '../../shared/ActionMenu'
import type { DirectoryModel, Provider, ProviderEntry } from './types'

type Copy = (zh: string, en: string) => string

export function typeLabel(p: Provider, tr: Copy) {
  const names = {
    custom: tr('自定义', 'Custom'),
    vertex_ai: 'Vertex AI',
    codex: 'Codex',
    chatgpt_web: 'ChatGPT Web',
    claude_code: 'Claude Code',
    gemini_cli: 'Gemini CLI',
    antigravity: 'Antigravity',
    kiro: 'Kiro',
    grok: 'Grok',
    xai: 'xAI',
    windsurf: 'Windsurf',
  }
  return names[p.provider_type || 'custom'] ?? p.provider_type
}

export function stageLabels(p: Provider, tr: Copy) {
  const key = isKeyManagedProviderType(p.provider_type)
  const custom = !p.provider_type || p.provider_type === 'custom'
  return {
    endpoints: {
      icon: Globe2,
      label: tr('API 端点', 'API endpoints'),
      total: p.total_endpoints,
      active: p.active_endpoints,
      action: custom ? tr('添加端点', 'Add endpoint') : tr('查看端点', 'Inspect endpoints'),
      missing: custom
        ? tr('选择接口格式，填写上游服务地址。', 'Choose the API format and enter the upstream URL.')
        : tr(
            '固定端点尚未生成，请检查提供商类型。',
            'Check the provider type. Its built-in endpoint is missing.',
          ),
      verb: tr('配置端点', 'Manage endpoints'),
    },
    credentials: {
      icon: key ? KeyRound : Fingerprint,
      label: key ? tr('上游密钥', 'Upstream keys') : tr('授权账号', 'Accounts'),
      total: p.total_keys,
      active: p.active_keys,
      action: key ? tr('添加密钥', 'Add key') : tr('添加账号', 'Add account'),
      missing: key
        ? tr(
            '添加提供商签发的密钥，选择可用的接口格式。',
            'Add a provider-issued key and select its API formats.',
          )
        : tr('授权一个上游账号，用于发起请求。', 'Authorize an upstream account to send requests.'),
      verb: key ? tr('管理密钥', 'Manage keys') : tr('管理账号', 'Manage accounts'),
    },
    models: {
      icon: Layers,
      label: tr('模型关联', 'Model links'),
      total: p.total_models,
      active: p.active_models,
      action: tr('关联模型', 'Link models'),
      missing: tr('选择要通过这家提供商调用的模型。', 'Choose the models to route to this provider.'),
      verb: tr('管理模型', 'Manage models'),
    },
  }
}

export function stageDetail(p: Provider, key: SetupStep, state: ResourceState, tr: Copy) {
  const step = stageLabels(p, tr)[key]
  if (state === 'unknown') return tr('数据不完整，请检查配置。', 'Incomplete data. Review the configuration.')
  if (state === 'inactive')
    return tr(
      '已配置 ' + step.total + ' 个，全部停用。',
      'All ' + step.total + ' configured entries are disabled.',
    )
  if (state === 'unmatched')
    return isKeyManagedProviderType(p.provider_type)
      ? tr('已启用的端点都没有匹配的密钥。', 'No enabled endpoint has a matching key.')
      : tr('已启用的端点都没有匹配的账号。', 'No enabled endpoint has a matching account.')
  if (state === 'present')
    return tr(step.active + ' 个已启用，共 ' + step.total + ' 个', step.active + ' enabled of ' + step.total)
  return step.missing
}

export function directoryStatus(entry: ProviderEntry, tr: Copy) {
  if (!entry.provider.is_active) return tr('全局停用', 'Disabled globally')
  if (entry.included === false) return tr('本组停用', 'Disabled in group')
  return setupLabel(entry.provider, tr)
}

export function setupLabel(p: Provider, tr: Copy) {
  const { next, resources, needsReview } = providerSetup(p)
  if (!next) return needsReview ? tr('检查端点', 'Check endpoints') : tr('配置齐全', 'Configured')
  const item = stageLabels(p, tr)[next]
  switch (resources[next]) {
    case 'unmatched':
      return isKeyManagedProviderType(p.provider_type)
        ? tr('密钥与端点不匹配', 'Key format mismatch')
        : tr('账号与端点不匹配', 'Account mismatch')
    case 'missing':
      return next === 'models'
        ? tr('待关联模型', 'Link models')
        : next === 'endpoints'
          ? tr('待配置端点', 'Needs an endpoint')
          : isKeyManagedProviderType(p.provider_type)
            ? tr('待添加密钥', 'Needs a key')
            : tr('待授权账号', 'Needs an account')
    case 'unknown':
      return tr('待核实', 'Check setup')
    default:
      return tr(item.label + '均已停用', item.label + ' disabled')
  }
}

export function setupAction(id: SetupStep, status: ResourceState) {
  if (status === 'missing' || id === 'endpoints') return id
  return id === 'models' ? ('model-list' as const) : ('key-list' as const)
}

export function Nameplate({ p, m }: { p: Provider; m: DirectoryModel }) {
  const { tr, canOperateAdmin, navigate } = useConsole()
  const [editing, edit] = useState(false)
  const [draft, setDraft] = useState('')
  const [busy, setBusy] = useState(false)
  const website = safeExternalWebUrl(p.website)
  const note = p.description?.trim()
  const name = tr('更多操作', 'More actions') + ' · ' + p.name
  const openNote = () => {
    setDraft(note ?? '')
    edit(true)
  }
  const menu: MenuAction[] = [
    { icon: Pencil, label: tr('编辑提供商', 'Edit provider'), run: () => m.edit(p) },
    {
      icon: NotepadText,
      label: note ? tr('编辑备注', 'Edit note') : tr('添加备注', 'Add note'),
      run: openNote,
    },
    { icon: Settings2, label: tr('余额监控与扩展', 'Balance & extensions'), run: () => m.ops(p) },
    {
      icon: Power,
      label: p.is_active ? tr('全局停用', 'Disable globally') : tr('全局启用', 'Enable globally'),
      run: () => m.toggle(p),
      danger: p.is_active,
    },
    { icon: Trash2, label: tr('删除提供商', 'Delete provider'), run: () => m.remove(p), danger: true },
  ]
  return (
    <>
      <header className="upstream-name">
        <div className="upstream-emblem">
          {p.provider_plugin_id ? <Blocks size={20} /> : <Network size={20} />}
        </div>
        <div className="identity">
          <h2>{p.name}</h2>
          <div className="name-meta">
            <span>{typeLabel(p, tr)}</span>
            {website && (
              <a href={website} target="_blank" rel="noreferrer">
                {new URL(website).hostname}
                <ArrowUpRight size={12} />
              </a>
            )}
            {!p.is_active && <span className="off">{tr('全局停用', 'Disabled globally')}</span>}
          </div>
        </div>
        <div className="provider-actions">
          <Button
            kind="text"
            onPress={() => navigate('/admin/usage?provider_id=' + encodeURIComponent(p.id))}
          >
            {tr('使用记录', 'Usage')}
            <ArrowUpRight size={14} />
          </Button>
          {canOperateAdmin && (
            <>
              <Button onPress={() => m.inspect(p.id)}>
                {tr('管理详情', 'Details')}
                <ArrowRight size={14} />
              </Button>
              <ActionMenu label={name} items={menu} />
            </>
          )}
        </div>
      </header>
      {editing && canOperateAdmin ? (
        <form
          className="provider-note"
          onSubmit={async e => {
            e.preventDefault()
            if (busy) return
            setBusy(true)
            try {
              if (await m.note(p, draft)) edit(false)
            } finally {
              setBusy(false)
            }
          }}
          onKeyDown={e => {
            if (e.key === 'Escape') edit(false)
          }}
        >
          <input
            autoFocus
            className="text-field"
            value={draft}
            onChange={e => setDraft(e.target.value)}
            aria-label={tr('提供商备注', 'Provider note')}
            placeholder={tr('输入备注', 'Enter a note')}
            disabled={busy}
          />
          <Button type="submit" busy={busy}>
            {tr('保存', 'Save')}
          </Button>
          <Button kind="icon" aria-label={tr('取消', 'Cancel')} onPress={() => edit(false)} disabled={busy}>
            <X size={16} />
          </Button>
        </form>
      ) : (
        note &&
        (canOperateAdmin ? (
          <PlainButton className="provider-description" onPress={openNote}>
            {note}
            <Pencil size={12} />
          </PlainButton>
        ) : (
          <p className="provider-description">{note}</p>
        ))
      )}
    </>
  )
}
