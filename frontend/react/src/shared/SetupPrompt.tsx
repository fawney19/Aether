import { ArrowRight, Box, Database, KeyRound, Plus, RefreshCw, TriangleAlert } from 'lucide-react'
import { EmptyMark } from '../ui/EmptyMark'
import { useConsole } from '../console/store'
import { Button } from '../ui/Controls'
import { ViewLink } from './Structure'

type Props = {
  area: 'pool' | 'models' | 'keys'
  failed?: boolean
  retry: () => void
  start?: () => void
}

export function SetupPrompt({ area, failed, retry, start }: Props) {
  const { tr, navigate, canOperateAdmin, groups } = useConsole()
  const providerAccess = groups.some(group => group.items.some(item => item.path === '/admin/providers'))
  const content = {
    pool: {
      Icon: Database,
      title: tr('尚未启用号池调度', 'No account pools enabled'),
      summary: canOperateAdmin
        ? tr(
            '在「提供商」中选择要管理的服务，点「更多操作 → 编辑提供商」，开启「号池调度模式」并保存。',
            'In Providers, choose a service and open More actions → Edit provider. Enable pool scheduling and save.',
          )
        : tr(
            '这里只显示开启了号池调度的提供商。',
            'Only providers with pool scheduling enabled are listed here.',
          ),
      action: tr('前往提供商', 'View providers'),
      failure: tr('无法加载号池列表', 'Could not load account pools'),
    },
    models: {
      Icon: Box,
      title: tr('模型目录还是空的', 'No models in the catalog'),
      summary: tr(
        '在这里定义 Agent 使用的模型名称和价格，再关联一家或多家提供商。',
        'Define the model names and prices agents use, then link each model to one or more providers.',
      ),
      action: tr('创建模型', 'Create model'),
      failure: tr('无法加载模型目录', 'Could not load the model catalog'),
    },
    keys: {
      Icon: KeyRound,
      title: tr('暂无独立密钥', 'No standalone keys'),
      summary: tr(
        '独立密钥有自己的钱包和限额。给自己的 Agent 使用时，可以直接创建个人 API 密钥。',
        'Standalone keys have their own wallet and limits. Use a personal API key to connect your own agent.',
      ),
      action: tr('创建独立密钥', 'Create standalone key'),
      failure: tr('无法加载独立密钥', 'Could not load standalone keys'),
    },
  }[area]
  const Icon = failed ? TriangleAlert : content.Icon
  return (
    <div className="blank setup-prompt" role={failed ? 'alert' : 'status'}>
      <EmptyMark icon={Icon} error={failed} />
      <div>
        <h2>{failed ? content.failure : content.title}</h2>
        {!failed && <p>{content.summary}</p>}
      </div>
      {failed ? (
        <Button onPress={retry}>
          <RefreshCw size={14} />
          {tr('重试', 'Retry')}
        </Button>
      ) : (
        <div className="actions">
          {area === 'pool' && providerAccess && (
            <Button kind="primary" onPress={() => navigate('/admin/providers')}>
              {content.action}
              <ArrowRight size={14} />
            </Button>
          )}
          {canOperateAdmin && start && (
            <Button kind="primary" onPress={start}>
              <Plus size={15} />
              {content.action}
            </Button>
          )}
          {area === 'keys' && (
            <ViewLink path="/dashboard/api-keys">{tr('我的 API 密钥', 'My API keys')}</ViewLink>
          )}
        </div>
      )}
    </div>
  )
}
