type Text = [zh: string, en: string]

export interface Section {
  id: string
  title: Text
  body: Text
  link?: string
}

export interface Chapter {
  id: string
  title: Text
  intro: Text
  sections: Section[]
}

function section(id: string, title: Text, zh: string, en: string, link?: string): Section {
  return { id, title, body: [zh, en], link }
}

export const chapters: Chapter[] = [
  {
    id: 'overview',
    title: ['快速开始', 'Quick start'],
    intro: ['从部署服务到发出第一条模型请求。已有账号的用户可以直接从配置流程开始。', 'Set up the gateway and make your first model request. If you already have an account, skip to configuration.'],
    sections: [
      section('production', ['部署与开发', 'Deployment and development'],
        '首次安装请先准备 Docker Compose。已有部署要保留原来的 .env、加密密钥和数据库，升级前先备份。以下初始化命令只用于新目录。',
        'Prepare Docker Compose for a fresh install. Keep the existing .env, encryption keys and database when moving an installation. Back up before upgrading. Use the initial setup commands only in a new directory.'),
      section('config-steps', ['配置流程', 'Configuration'],
        '管理员在模型管理中创建统一模型，再到提供商配置上游端点和密钥，关联模型后测试连接。个人用户在模型目录查看可用模型，在 API 密钥页创建调用密钥。以下示例使用环境变量 AETHER_API_KEY，返回该密钥可用的模型。',
        'Create a unified model, add a provider endpoint and key, then link the model and test the connection. In the personal console, check the model catalog and create an API key. This example reads AETHER_API_KEY from your environment and lists available models.', '/dashboard/api-keys'),
      section('reverse-proxy', ['反向代理', 'Reverse proxy'],
        '客户端填写本站的网关地址。部署时把 API 路径转发到网关，保留原始路径和认证头。使用流式输出时关闭代理缓冲，并让读取超时覆盖一次完整生成。',
        'Point clients at the public gateway. Forward API paths and authorization headers unchanged. Disable proxy buffering for streams and allow enough time for a full generation.'),
      section('async-tasks', ['异步任务', 'Async tasks'],
        '视频生成提交后会返回任务标识。打开个人控制台的异步任务，按模型和状态查找进度。系统调度任务由管理员在管理控制台查看。',
        'Video requests return a task ID. Filter personal jobs by model and status to follow progress. Administrators can inspect scheduled system jobs in the admin console.', '/dashboard/async-tasks'),
      section('proxy-config', ['代理配置', 'Outbound proxies'],
        '需要通过代理访问上游时，先在代理节点中验证连接，再为提供商选用该节点。遇到超时，先核对实际使用的节点、端点地址和区域。',
        'Verify a proxy node before assigning it to a provider. For timeouts, check the selected node, endpoint address and region.', '/admin/proxy-nodes'),
    ],
  },
  {
    id: 'architecture',
    title: ['架构说明', 'Architecture'],
    intro: ['一次请求从客户端到上游，再回到使用记录。选择下方步骤查看各层的职责。', 'Follow a request from the client to the provider and back to usage records. Select a stage to see its role.'],
    sections: [
      section('client', ['客户端', 'Client'],
        '客户端用个人 API 密钥和统一模型名调用网关。控制台使用独立的登录会话，用户不需要持有提供商密钥。',
        'Clients call the gateway with an API key and a unified model name. The console uses a separate sign-in session. Clients never need a provider credential.'),
      section('gateway', ['鉴权与准入', 'Access checks'],
        'Rust 网关识别请求格式，检查凭证、模型权限与额度。控制台的个人数据按登录身份读取，管理员按角色获得操作权限。',
        'The Rust gateway identifies the request format and checks credentials, model permissions and available quota. Console data is scoped to the signed-in user and administrative operations depend on role.'),
      section('routing', ['调度与路由', 'Routing'],
        '路由规则根据模型关联、端点格式和可用密钥选择候选。需要转换格式时，网关在转发前适配请求，并按客户端格式返回结果。',
        'Routing uses model links, endpoint formats and eligible keys to select candidates. When conversion is enabled, the gateway adapts the request and returns results in the client format.', '/admin/routing'),
      section('provider', ['上游执行', 'Provider'],
        '提供商端点实际执行推理。发生错误时，网关根据错误类型、剩余候选和重试预算决定是否切换。已经开始输出的流无法简单重放。',
        'The selected endpoint runs inference. Error type, remaining candidates and retry budget determine failover. A stream that has started cannot simply be replayed.'),
      section('usage', ['记录与计费', 'Usage and billing'],
        '使用记录汇总模型、耗时、用量和费用。排查问题时用请求 ID 对照调度过程。网关使用 PostgreSQL 持久化业务数据，并按部署配置使用 Redis。',
        'Usage records show model, duration, consumption and cost. Correlate a request ID with its routing history. The gateway stores durable data in PostgreSQL and uses Redis where configured.', '/dashboard/usage'),
    ],
  },
  {
    id: 'concepts',
    title: ['相关概念', 'Core concepts'],
    intro: ['统一模型是客户端使用的名称。提供商、端点和密钥共同决定请求可以发往哪里。', 'A unified model is the name a client uses. Providers, endpoints and keys determine where requests can go.'],
    sections: [
      section('create-model', ['创建统一模型', 'Create a unified model'],
        '在模型管理中创建稳定的对外名称，并配置计费与能力。客户端使用这个名称，后续调整上游时可以保持不变。',
        'Choose a stable public model name and configure pricing and capabilities. The client can keep that name when upstreams change.', '/admin/models'),
      section('add-provider', ['添加提供商', 'Add a provider'],
        '在提供商管理中创建服务来源。选择与上游一致的服务类型，保存后可以分别配置端点、密钥和模型。',
        'Choose a provider type matching your upstream service. After saving, configure its endpoints, keys and models separately.', '/admin/providers'),
      section('add-endpoint', ['添加端点', 'Add an endpoint'],
        '选择 API 格式并填写上游基础地址。检查地址是否已经包含版本路径，避免客户端与网关重复拼接路径。',
        'Choose the API format and enter the upstream base URL. Check version prefixes to avoid appending the same path twice.'),
      section('add-key', ['添加密钥', 'Add a key'],
        '在提供商下添加上游凭证，按需要限定可用格式和模型。先测试一个模型，再启用批量调度。',
        'Add credentials to the provider and restrict formats and models as needed. Test one model before routing production traffic.'),
      section('model-permission', ['模型权限', 'Model permissions'],
        '模型可见性受账号、调用密钥和上游可用范围共同影响。用实际调用账号检查模型目录，再核对调用密钥的限制。',
        'Model availability depends on the account, its API key and the available upstreams. Check the catalog with the calling account and review key restrictions.', '/dashboard/models'),
      section('link-model', ['关联模型', 'Link models'],
        '在提供商的模型列表中选择上游模型并关联统一模型。至少保留一条启用且有可用密钥的关联。',
        'Link the upstream model to a unified model in the provider list. Keep at least one enabled link with an eligible key.'),
      section('model-mapping', ['模型映射', 'Model mapping'],
        '当上游名称带有版本或区域后缀，可以把统一名称映射到实际调用名称。确认返回模型与预期一致。',
        'Map the public name to the upstream version or region-specific name and verify the model returned.'),
      section('reverse-proxy', ['客户端接入', 'Connect a client'],
        '在兼容 OpenAI 的客户端中填写本站的 /v1 基础地址与个人 API 密钥，再选择目录中的模型。',
        'Set the site’s /v1 base URL and your personal API key in an OpenAI-compatible client, then select a model from the catalog.'),
      section('priority-management', ['优先级管理', 'Priority'],
        '用路由组组合首选和备用来源。调整优先级后，通过使用记录确认新请求实际选中的提供商。',
        'Group primary and fallback sources in a routing group. Confirm the selected provider in usage records after changing priorities.', '/admin/routing'),
    ],
  },
  {
    id: 'strategy',
    title: ['关键策略', 'Policies'],
    intro: ['在稳定性、成本和数据保留之间做选择。调整后用少量请求核对实际效果。', 'Balance reliability, cost and retention. Verify changes with a small number of requests.'],
    sections: [
      section('request-logging', ['请求记录', 'Request logging'],
        '日常排查优先使用请求 ID、状态码和耗时。记录请求体会增加存储开销，启用前请确认数据范围和保留期限。',
        'Start with request IDs, status codes and latency. Recording payloads increases storage use. Review data scope and retention before enabling it.', '/admin/usage'),
      section('scheduling', ['调度模式', 'Scheduling'],
        '在提供商和路由组中设置候选顺序及分流规则。先确认每个候选可以独立工作，再检查异常时的备用选择。',
        'Configure candidate order and traffic distribution in providers and routing groups. Verify each candidate before testing fallback selection.', '/admin/routing'),
      section('rate-limit', ['访问限制', 'Access limits'],
        '核对用户和密钥允许的格式、模型与请求频率。收到 429 时先查看限额和上游返回的等待时间，避免连续重试。',
        'Check allowed formats, models and request rates for both the user and the key. For a 429, review quotas and the upstream retry interval.'),
      section('payload-cleanup', ['请求体压缩与清理', 'Payload retention'],
        '在系统设置中检查记录等级和清理周期。需要保留的业务数据应在缩短保留期限前完成备份。',
        'Review recording levels and cleanup intervals in system settings. Back up required data before shortening retention.', '/admin/system'),
      section('cron-tasks', ['定时任务', 'Scheduled jobs'],
        '管理员可以在异步任务中查看最近执行状态和错误。调整任务周期后检查下一轮执行，避免重复触发同一任务。',
        'Review recent runs and errors in admin tasks. Check the next run after editing a schedule to avoid triggering duplicate jobs.', '/admin/async-tasks'),
    ],
  },
  {
    id: 'advanced',
    title: ['高级功能', 'Advanced features'],
    intro: ['针对不同的上游调整协议、模型和运行策略。每次只改一项，方便通过请求记录追踪变化。', 'Adapt protocols, models and runtime policies for each upstream. Change one setting at a time to keep request records easy to compare.'],
    sections: [
      section('format-conversion', ['格式转换', 'Format conversion'],
        '当客户端协议与上游不同，检查全局转换设置及候选端点支持的格式。工具调用、多模态输入和流式事件需要分别验证。',
        'For different client and provider protocols, review conversion settings and endpoint support. Verify tools, multimodal input and streams separately.', '/admin/providers'),
      section('stream-policy', ['流式策略', 'Streaming policy'],
        '根据上游限制选择流式或非流式请求。首字等待时间过长时，检查反向代理缓冲和上游响应方式。',
        'Choose streaming or buffered requests according to upstream support. Review reverse-proxy buffering when the first response is slow.'),
      section('header-body-edit', ['编辑请求头和请求体', 'Request transformations'],
        '在端点设置中配置上游需要的字段，确认规则只作用于指定的格式。用最小请求验证修改后的字段。',
        'Configure fields required by the upstream at the endpoint. Scope rules to the intended format and test with a minimal request.'),
      section('model-mapping', ['精确模型映射', 'Exact model mapping'],
        '将一个统一模型关联到明确的上游名称，适合固定版本的模型。升级时先验证新名称是否支持原有能力。',
        'Use an explicit upstream name for a pinned model version. Verify capabilities before switching to a new name.'),
      section('regex-mapping', ['正则映射', 'Pattern mapping'],
        '批量处理版本后缀时，使用明确的起止边界。例如 ^demo-[0-9]+$ 可以匹配 demo-2，但不会匹配 demo-2-preview。',
        'Anchor version patterns. For example, ^demo-[0-9]+$ matches demo-2 and excludes demo-2-preview.'),
      section('capabilities', ['能力标签', 'Capabilities'],
        '只为支持目标能力的模型和密钥设置标签。部分模块还要求存在已启用且具备特定能力的密钥。',
        'Label only models and keys that support the requested capability. Some modules require an active key with a matching capability.'),
      section('balance-monitor', ['余额监控', 'Balance monitoring'],
        '查看提供商账户余额与最近更新时间。上游不支持余额查询时，以提供商账单为准。',
        'Check the provider balance and last update. Use provider billing records where balance queries are unavailable.', '/admin/providers'),
      section('config-export', ['配置导入与导出', 'Import and export'],
        '导入前先导出当前配置并核对版本。配置文件可能包含敏感内容，请限制访问并在隔离环境验证。',
        'Export the current configuration and check versions before importing. Restrict access to sensitive exports and validate them in isolation.', '/admin/system'),
      section('lock-key', ['锁定用户密钥', 'Lock a user key'],
        '在密钥管理中检查密钥所属用户和适用范围，再调整状态。更换密钥时先更新依赖它的客户端。',
        'Review key ownership and scope before changing its status. Update dependent clients before retiring a key.', '/admin/keys'),
    ],
  },
  {
    id: 'modules',
    title: ['模块管理', 'Modules'],
    intro: ['管理员可配置已部署的模块。个人入口会在相应模块启用后显示。', 'Administrators configure installed modules. Personal entries appear when their modules are active.'],
    sections: [
      section('management-tokens', ['访问令牌', 'Management tokens'],
        '在模块管理启用访问令牌后，用户可按需创建并限制使用范围。为每个集成单独创建令牌，停止使用时及时撤销。',
        'Enable management tokens in Modules. Create a separately scoped token for each integration and revoke it when no longer needed.', '/dashboard/management-tokens'),
      section('email-config', ['邮件配置', 'Email'],
        '填写邮件服务地址、端口、发件人与认证信息。先发送测试邮件，再启用依赖邮件的注册或通知功能。',
        'Set the mail server, port, sender and credentials. Send a test message before enabling email-dependent registration or notifications.', '/admin/email'),
      section('oauth-login', ['OAuth 登录', 'OAuth sign-in'],
        '在身份提供方登记控制台显示的回调地址，核对协议、域名和路径。配置客户端标识与密钥后，用独立会话验证登录。',
        'Register the callback URL displayed in the console with your identity provider. Match the scheme, host and path. Verify sign-in with a separate session.', '/admin/oauth'),
      section('ldap-auth', ['LDAP 认证', 'LDAP authentication'],
        '设置目录服务地址、搜索范围和用户属性映射。确认连接测试与测试账号登录均成功，再启用组织范围的认证。',
        'Set the directory address, search base and user attribute mapping. Verify connectivity and a test account before rolling out LDAP.', '/admin/ldap'),
    ],
  },
  {
    id: 'faq',
    title: ['常见问题', 'Troubleshooting'],
    intro: ['按请求路径定位问题。提供请求 ID 和发生时间即可帮助管理员查找记录。', 'Follow the request path. A request ID and timestamp help administrators locate the relevant record.'],
    sections: [
      section('failover', ['为什么没有故障转移？', 'Why did failover stop?'],
        '查看请求记录里的候选、错误类型和重试次数。没有剩余候选、客户端参数错误、重试预算耗尽或已经开始流式响应时，都可能停止切换。',
        'Review the candidates, error type and attempt count. Failover may stop when no alternative is eligible, parameters are invalid, retries are exhausted or streaming has begun.'),
      section('connection', ['请求不通时如何排查？', 'Why is my request failing?'],
        '先查看服务状态，再核对基础地址、API 格式、密钥状态和模型权限。若网关已有记录，请对照请求 ID 检查上游连接和代理节点。',
        'Check service status, base URL, API format, key status and model permissions. If the gateway recorded the request, use its ID to inspect the provider connection and proxy.', '/status'),
      section('missing-module', ['为什么没有某个菜单？', 'Why is a menu missing?'],
        '先确认当前处于个人还是管理控制台。管理员可以查看已部署的模块，个人菜单只显示已启用且可用的功能。配置更新后重新进入控制台。',
        'Check whether you are in the personal or admin workspace. Administrators can configure installed modules. Personal menus require active modules. Reopen the console after configuration changes.'),
    ],
  },
]

// Only the example snippets use this value. It never changes the API client.
export function guideApiBase(input: string) {
  try {
    const url = new URL(input.trim())
    if (!['http:', 'https:'].includes(url.protocol) || url.username || url.password ||
        url.search || url.hash || !/^\/[a-zA-Z0-9._~%/-]*$/.test(url.pathname)) return ''
    const path = url.pathname.replace(/\/+$/, '').replace(/\/v1$/, '')
    return `${url.origin}${path}/v1`
  } catch {
    return ''
  }
}

export function guidePath(chapter: Chapter) {
  return chapter.id === 'overview' ? '/guide' : `/guide/${chapter.id}`
}
