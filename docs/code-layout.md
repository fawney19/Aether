# 代码目录与改动入口

从一个用户请求看代码，先分清三件事。**网关**在 [apps/aether-gateway/src](../apps/aether-gateway/src) 组装请求所需的服务，**业务规则**在 [crates](../crates) 的领域库里计算，**存储适配器**实现查询和事务。网关采用模块化单体。同进程内通过 Rust 函数和数据结构调用，拆目录不会增加网络往返。

## 要改什么，先看哪里

| 需求 | 先看 | 需要一起考虑的部分 |
| --- | --- | --- |
| 新增账号优先级、评分或亲和策略 | [池内策略](../crates/aether-scheduling/pool/src/scheduler.rs)、[页内排序](../apps/aether-gateway/src/dispatch/pool_scheduler/ranking.rs) | 新增可配置的策略时同步 [配置解析](../crates/aether-scheduling/runtime/src/config.rs) 和 [池管理页](../frontend/src/features/pool/pages/PoolManagement.vue) |
| 百万账号下限制每次请求扫描的行数 | [扫描预算](../crates/aether-scheduling/dispatch/src/pool/scan.rs)、[候选分页](../apps/aether-gateway/src/dispatch/pool_scheduler/pages.rs) | 翻页要保留游标和预算。需要新排序键时检查 [数据合同](../crates/aether-scheduling/contracts/src/candidate_selection/mod.rs) 和数据库索引 |
| 优化跨组选择和失败重试 | [跨组候选策略](../crates/aether-scheduling/selection/src)、[调度接入](../apps/aether-gateway/src/dispatch/scheduler) | 区分选择上游组和组内选账号。后者由 [PoolKeyCursor](../apps/aether-gateway/src/dispatch/pool_scheduler.rs) 按需提供 |
| 调整鉴权、权限或 IP 规则 | [identity](../apps/aether-gateway/src/identity)、[IP 规则](../crates/aether-identity/src/ip_rules.rs) | 身份解析可以查询钱包访问状态。金额计算和资金分摊由计费与钱包提供 |
| 限制套餐每分钟请求数、并发或消费 | [准入规则](../crates/aether-admission/src/plans.rs)、[admission](../apps/aether-gateway/src/admission) | 验证超限、取消、重试、释放和转钱包场景 |
| 新增协议、请求或响应转换 | [格式库](../crates/aether-ai/formats/src)、[执行规划](../apps/aether-gateway/src/execution/serving/planner) | 覆盖流式及非流式路径。费用上界使用最终转换后的请求 |
| 增加计费方式或活动折扣 | [请求定价](../crates/aether-billing/src/request_pricing.rs)、[客户价格](../crates/aether-billing/pricing/src/customer.rs)、[费用上界](../crates/aether-billing/src/authorization.rs) | 同步预留、最终结算与重放。新增计量单位还要采集用量和更新报表 |
| 改日额度、赠金或余额的抵扣顺序 | [钱包](../crates/aether-wallet/src)、[钱包读取](../apps/aether-gateway/src/wallet)、[结算事务](../crates/aether-data/adapters/postgres/src/settlement.rs) | 同一请求重放时复用结算收据。检查余额、台账和额度一致性 |
| 增加日报、成本或渠道质量指标 | [统计规则](../crates/aether-analytics/src)、[聚合查询](../crates/aether-data/adapters/postgres/src/usage/insights.rs)、[报表页](../frontend/src/features/analytics/pages/ReportCenter.vue) | 区分客户应收、实际资金分摊和渠道采购成本。按个人与管理员权限分别验收 |

## 包名、目录和 Rust 模块

按目录就能推导包名。去掉开头的 `apps/` 或 `crates/`，把剩余路径中的斜杠换成连字符。Rust 导入时再将连字符换成下划线。例如 `crates/aether-scheduling/pool` 对应 `cargo test -p aether-scheduling-pool`，代码里用 `aether_scheduling_pool`。

### 模块之间如何协作

| 入口 | 本模块维护 | 调用方提供 |
| --- | --- | --- |
| [调度](../crates/aether-scheduling) | `selection` 选提供商与模型组，`routing` 解析路由策略，`pool` 负责组内排序与评分，`dispatch` 限制翻页和扫描，`runtime` 读取候选状态，`contracts` 定义候选和仓储接口 | [网关适配器](../apps/aether-gateway/src/dispatch/pool_scheduler) 提供请求上下文、候选页与执行结果。调度策略可单独测试 |
| [身份](../crates/aether-identity)和[准入](../crates/aether-admission) | 角色、IP 规则、套餐和时间窗口 | 网关识别用户和凭据，读取权益，登记和释放请求预留 |
| [提供商与模型](../crates/aether-provider) | [目录](../crates/aether-provider/catalog/src/repository)定义提供商、端点和账号，[模型同步](../crates/aether-provider/models)更新上游模型与关联。同步和调度使用相同的[模型名匹配规则](../crates/aether-provider/catalog/src/mapping.rs) | [模型目录](../crates/aether-ai/models)定义全局模型查询和价格校验。[视频任务合同](../crates/aether-video-tasks/contracts)单独定义视频任务存储接口 |
| [上游额度](../crates/aether-provider/quota) | 提供商月额度、免费额度和重置时间 | [账号池适配器](../crates/aether-provider/pool) 处理各提供商的账号状态和计量差异。用户余额在[钱包](../crates/aether-wallet)中维护 |
| [计费](../crates/aether-billing) | `contracts` 定义计价上下文与查询接口，`pricing` 校验价格和折扣，主包计算费用上界和应收 | 服务端提供用户资格、价格快照和标准用量。金额舍入统一使用 [aether-money](../crates/aether-money) |
| [用量](../crates/aether-usage) | `metering` 统一上游计量，`contracts` 定义队列格式和[用量事实](../crates/aether-usage/contracts/src/facts)，`runtime` 处理队列、重试与结算 | 账单计算和消费端复用同一组事件类型，计价规则可脱离队列测试 |
| [数据](../crates/aether-data) | `types` 定义驱动配置与错误，`contracts` 汇总各领域仓储接口，包括[用量读写和报表查询](../crates/aether-data/contracts/src/repository/usage)，`runtime` 选择后端，`adapters/postgres` 执行 SQL | 调度和计费分别直接引用所需合同。存储实现仍能通过 `aether_data_contracts::repository` 引用原类型 |
| [分析](../crates/aether-analytics) | 统计时间范围、用量趋势、渠道质量和成本归属 | 查询读取已落库的事实和汇总。报表请求与模型请求分开执行 |

新增折扣因子时先改定价和资格判定。扣款来源发生变化时再改钱包。需要新增持久化字段、管理表单或报表维度时，同步更新对应的存储和展示层。

### 旧包名迁移

工作区外的脚本、Cargo 依赖、Rust 导入和按模块过滤的日志需要同步修改。网关可执行文件仍叫 `aether-gateway`。本次调整沿用现有 HTTP 路径、数据库结构、Redis 键和用量事件版本。

| 旧包名 | 当前包名 | 目录 |
| --- | --- | --- |
| `aether-admission-core` | `aether-admission` | [crates/aether-admission](../crates/aether-admission) |
| `aether-api-metadata` | `aether-ai-metadata` | [crates/aether-ai/metadata](../crates/aether-ai/metadata) |
| `aether-billing-core` | `aether-billing-pricing` | [crates/aether-billing/pricing](../crates/aether-billing/pricing) |
| `aether-data-postgres` | `aether-data-adapters-postgres` | [crates/aether-data/adapters/postgres](../crates/aether-data/adapters/postgres) |
| `aether-data` | `aether-data-runtime` | [crates/aether-data/runtime](../crates/aether-data/runtime) |
| `aether-provider-core` | `aether-provider-catalog` | [crates/aether-provider/catalog](../crates/aether-provider/catalog) |
| `aether-model-fetch` | `aether-provider-models` | [crates/aether-provider/models](../crates/aether-provider/models) |
| `aether-runtime` | `aether-runtime-base` | [crates/aether-runtime/base](../crates/aether-runtime/base) |
| `aether-dispatch-core` | `aether-scheduling-dispatch` | [crates/aether-scheduling/dispatch](../crates/aether-scheduling/dispatch) |
| `aether-pool-core` | `aether-scheduling-pool` | [crates/aether-scheduling/pool](../crates/aether-scheduling/pool) |
| `aether-routing-core` | `aether-scheduling-routing` | [crates/aether-scheduling/routing](../crates/aether-scheduling/routing) |
| `aether-scheduler-core` | `aether-scheduling-selection` | [crates/aether-scheduling/selection](../crates/aether-scheduling/selection) |
| `aether-task-core` | `aether-task-contracts` | [crates/aether-task/contracts](../crates/aether-task/contracts) |
| `aether-testkit` | `aether-testing-harness` | [crates/aether-testing/harness](../crates/aether-testing/harness) |
| `aether-integration-tests` | `aether-testing-integration` | [crates/aether-testing/integration](../crates/aether-testing/integration) |
| `aether-loadtools` | `aether-testing-loadtools` | [crates/aether-testing/loadtools](../crates/aether-testing/loadtools) |
| `aether-test-support` | `aether-testing-support` | [crates/aether-testing/support](../crates/aether-testing/support) |
| `aether-usage-core` | `aether-usage-contracts` | [crates/aether-usage/contracts](../crates/aether-usage/contracts) |
| `aether-video-tasks-core` | `aether-video-tasks` | [crates/aether-video-tasks](../crates/aether-video-tasks) |

### Rust 调用方迁移

| 旧写法或场景 | 当前写法 |
| --- | --- |
| `aether_oauth::core` | 改用 [`aether_oauth::protocol`](../crates/aether-oauth/src/protocol)。从包根导入的协议类型仍可用。 |
| `aether_wallet::{ProviderBillingType, ProviderQuotaSnapshot}` | 改从 [`aether_provider_quota`](../crates/aether-provider/quota/src/lib.rs) 导入。调度使用的快照只包含额度字段。需要 `provider_id` 时保留 [`StoredProviderQuotaSnapshot`](../crates/aether-provider/quota/src/repository/types.rs)，用 `.snapshot()` 取出计算所需的值。 |
| 每次排序复制一份提供商状态 | 冷却、用量、延迟、最近使用时间和粘性账号都在 [`ProviderPoolRuntimeState.scheduling`](../crates/aether-scheduling/runtime/src/types.rs)。调用 [`run_pool_scheduler_with_runtime`](../crates/aether-scheduling/pool/src/scheduler.rs) 时按提供商借用该字段。已有的 `run_pool_scheduler` 仍接收状态映射的引用。 |
| 用 `Vec<PoolSchedulingPreset>` 初始化 `PoolSchedulingConfig.scheduling_presets` | 在构造配置时用 `presets.into()` 转为 `Arc<[PoolSchedulingPreset]>`，供同页候选共用。管理端的 `ProviderPoolConfig` 仍使用 `Vec`。 |
| 引用用量事件和计量类型 | [`aether_usage_contracts`](../crates/aether-usage/contracts/src/lib.rs) 提供队列消息 `UsageEvent` 和用于排序的独立结构 `UsageEventEnvelope`。[`aether_usage_metering`](../crates/aether-usage/metering/src/lib.rs) 提供计量映射。[`aether_usage_runtime`](../crates/aether-usage/runtime/src/lib.rs) 保留队列消息与计量类型的导出。 |

### 源文件命名

Rust 模块目录、文件和函数采用 `snake_case`，类型采用 `UpperCamelCase`，常量和静态变量采用 `UPPER_SNAKE_CASE`。二进制入口可匹配命令名，外部函数声明保留链接符号的拼写。

声明 `mod child;` 时，在 `child.rs` 和 `child/mod.rs` 中选择一个。子模块放在 `child/` 下。测试使用 `#[cfg(test)] mod tests;`，更多用例按场景放进 `tests/`。保留 `include_str!` 和 `include_bytes!` 读取 SQL、Lua 等资源的用法。Rust 源文件按模块树注册，避免用 `#[path]` 或 `include!` 绕开目录规则。

## 请求链路与后台任务

1. [api](../apps/aether-gateway/src/api) 匹配 HTTP 路由并解析请求。[identity](../apps/aether-gateway/src/identity) 识别调用人和权限，[admission](../apps/aether-gateway/src/admission) 校验请求及尝试级别的限额。
2. [执行规划](../apps/aether-gateway/src/execution/serving) 按需请求 [dispatch](../apps/aether-gateway/src/dispatch) 提供候选。池配置和状态读写由 [scheduling/runtime](../crates/aether-scheduling/runtime/src) 统一提供。[账号状态](../crates/aether-provider/pool/src/status.rs)与[额度判断](../crates/aether-provider/pool/src/quota.rs)由提供商库统一维护。请求只读当前页的调度信号，后台管理在[状态接口](../apps/aether-gateway/src/api/handlers/admin/provider/pool_admin/status.rs)组装完整快照。
3. [providers](../apps/aether-gateway/src/providers) 提供上游能力和账号信息。[执行层](../apps/aether-gateway/src/execution/runtime) 负责传输，流式路径分别处理[首帧预读](../apps/aether-gateway/src/execution/runtime/stream/execution/prefetch.rs)、[帧转发](../apps/aether-gateway/src/execution/runtime/stream/execution/framed.rs)和[终态用量交接](../apps/aether-gateway/src/execution/runtime/stream/execution/settlement.rs)。
4. [用量上报](../apps/aether-gateway/src/usage/reporting) 将请求结果交给[用量运行时](../crates/aether-usage/runtime/src)。[结算](../crates/aether-usage/runtime/src/settlement.rs)按请求时的价格快照处理。[候选轨迹写入队列](../apps/aether-gateway/src/dispatch/candidates/queue)单独负责合并、重试和落库。报表在查询时读取已记录的事实。
5. [background](../apps/aether-gateway/src/background) 维护后台任务。[bootstrap](../apps/aether-gateway/src/bootstrap) 负责配置、启动和命令行入口，[state](../apps/aether-gateway/src/state) 组装共享状态，[infrastructure](../apps/aether-gateway/src/infrastructure) 提供缓存、隧道和通知等设施。[observability](../apps/aether-gateway/src/observability) 提供诊断与指标，[privacy](../apps/aether-gateway/src/privacy) 处理隐私规则。

### 网关状态与数据访问

[装配](../apps/aether-gateway/src/state/assembly.rs)创建共享资源，[后台工作进程](../apps/aether-gateway/src/state/workers.rs)负责启动和停止任务。[亲和与限速状态](../apps/aether-gateway/src/state/affinity.rs)、[配置缓存](../apps/aether-gateway/src/state/settings.rs)和[并发许可](../apps/aether-gateway/src/state/concurrency.rs)各自维护读写行为。[指标采集](../apps/aether-gateway/src/state/metrics.rs)分别调用 PostgreSQL、Redis、用量和服务指标实现。

[仓储装配](../apps/aether-gateway/src/data/repositories/backends.rs)连接实际数据源。查找系统配置的合并加载与失效逻辑时看[系统仓储](../apps/aether-gateway/src/data/repositories/system.rs)。HTTP 健康检查、就绪检查和构建信息集中在 [api/status.rs](../apps/aether-gateway/src/api/status.rs)。

### 只修改某一个处理环节

| 改动 | 文件与边界 |
| --- | --- |
| 调整一次上游请求的处理 | [同步请求](../apps/aether-gateway/src/execution/runtime/sync/execution.rs) 的 `execute_sync_attempt` 和[流式请求](../apps/aether-gateway/src/execution/runtime/stream/execution/mod.rs) 的 `execute_stream_attempt` 负责单次尝试。[传输层](../apps/aether-gateway/src/execution/runtime/transport.rs) 的 `execute_sync_plan` 执行生成的计划。 |
| 增加模型目录来源 | [strategy.rs](../crates/aether-provider/models/src/strategy.rs) 选择获取策略。[catalog](../crates/aether-provider/models/src/catalog) 内的 `endpoints` 和 `urls` 选择端点并构建地址，`response` 解析分页，`metadata` 和 `cache` 维护元数据及缓存。包根保留原有导出。 |
| 增加协议兼容性测试 | [格式矩阵](../crates/aether-ai/formats/src/formats/shared/canonical_stream/format_matrix/tests) 按转换、工具、用量、结束标记等场景组织。Kiro 流解析状态位于 [state](../crates/aether-ai/formats/src/provider_compat/kiro_stream/state)。 |
| 调整传输快照与连接 | [snapshot](../crates/aether-provider/transport/src/snapshot) 存放映射和测试。[connection](../crates/aether-gateway/frontdoor/src/connection) 存放网关入口连接的单元测试。 |
| 验证 Redis 队列与限额 | [运行时状态测试](../crates/aether-runtime/state/src/tests) 覆盖流接收、死信转移、用量限制和清理。[流回复解析测试](../crates/aether-runtime/state/src/redis/stream/tests) 与 Redis 实现相邻。 |

### 两个容易混淆的例子

**套餐八折叠加限时五折。** 资格完全来自已有的可信字段时，在计费层解析规则，调用 `RequestPricing::record_with` 写入快照。路由倍率为 1.5 时，实际客户倍率为 0.6。默认策略只应用路由倍率，示例不会给真实用户自动打折。需要新增活动管理、领券或限量核销时，还需增加配置、接口、数据合同和并发核销事务。只有资金来源、额度或扣款规则改变时才改钱包。详见[计费示例](charging.md#给一个套餐增加活动折扣)。

**用户今天多付了多少钱。** 在[成本分析](../crates/aether-analytics/src/cost.rs)区分用量变化和均价变化，资金来源依据结算收据。成本或分摊缺失时保留未知状态。管理员可用[渠道指标](../crates/aether-analytics/src/channels.rs)查看上游质量。接口与数据范围见[每日洞察](daily-insights.md)。

## 用量采集、落库与结算

从 [用量运行时](../crates/aether-usage/runtime/src) 入手时，可以按问题定位到这几处。

| 问题 | 排查入口 |
| --- | --- |
| 如何记录首字节、流中断、错误或 token 数 | [write.rs](../crates/aether-usage/runtime/src/write.rs) 提供事件构造接口。[生命周期](../crates/aether-usage/runtime/src/write/lifecycle.rs)、[流状态](../crates/aether-usage/runtime/src/write/stream_status.rs)、[用量测量](../crates/aether-usage/runtime/src/write/measurement.rs) 和 [token 归一化](../crates/aether-usage/runtime/src/write/tokens.rs) 只处理事件数据 |
| 同一请求的多次更新如何排序 | [runtime.rs](../crates/aether-usage/runtime/src/runtime.rs) 组装和停止运行时。沿 [记录入口](../crates/aether-usage/runtime/src/runtime/recording.rs)、[提交](../crates/aether-usage/runtime/src/runtime/submission.rs) 和[按请求排序](../crates/aether-usage/runtime/src/runtime/ordered.rs) 查看处理过程 |
| 为什么响应成功却没看到账单 | 先检查[节点角色与队列配置](../apps/aether-gateway/src/bootstrap/usage_config.rs)，再看[入队或直接写入](../crates/aether-usage/runtime/src/runtime/persistence.rs)、[消费](../crates/aether-usage/runtime/src/worker.rs)及[结算收据](../crates/aether-usage/runtime/src/settlement.rs)。跨进程事件格式在 [event/wire.rs](../crates/aether-usage/contracts/src/event/wire.rs) |
| 为什么终态用量迟迟未写入 | 检查[终态并发限制](../crates/aether-usage/runtime/src/runtime/terminal_limits.rs)、[终态任务](../crates/aether-usage/runtime/src/runtime/terminal_worker.rs)和[重试](../crates/aether-usage/runtime/src/runtime/retry.rs)。用[进程级对账](charging.md#带账号池的进程级对账)分别核对 HTTP、结算和分摊数量 |

## 存储与前端目录

[PostgreSQL 用量仓储入口](../crates/aether-data/adapters/postgres/src/usage/mod.rs)保留仓储类型与合同实现。[read](../crates/aether-data/adapters/postgres/src/usage/read) 写查询，[write](../crates/aether-data/adapters/postgres/src/usage/write) 处理写入和锁，[mapping](../crates/aether-data/adapters/postgres/src/usage/mapping) 转换行、快照和正文，[counters](../crates/aether-data/adapters/postgres/src/usage/counters) 负责计数、聚合和刷新。相关 SQL 和数据库行为测试在 [usage/tests](../crates/aether-data/adapters/postgres/src/usage/tests)。

[工作台](../frontend/src/features/dashboard)包含个人首页和管理看板。[统计分析](../frontend/src/features/analytics)集中放置日报、成本分析、用户统计和用户详情。共用的[展示组件](../frontend/src/components/reporting)、[查询状态](../frontend/src/composables/reporting)和[格式化函数](../frontend/src/utils/reporting)分别放在公共层。两个功能目录之间没有直接导入。通用界面文案按语言放入 [i18n/ui](../frontend/src/i18n/ui)，生产构建独立缓存两个语言包。

登录后的路由页按业务放在 `frontend/src/features/<业务>/pages`。域内复用组件与状态放在同一功能目录。管理员与用户分别在 [admin.ts](../frontend/src/router/routes/admin.ts) 和 [dashboard.ts](../frontend/src/router/routes/dashboard.ts) 配置权限、参数和延迟加载。共用页面直接引用同一个组件。公开页面保留在 [views/public](../frontend/src/views/public)。

业务目录和分组使用小写连字符，Vue 文件使用 `PascalCase.vue`，TypeScript 实现使用 `lowerCamelCase.ts`。在登录后的功能目录中按下面的方式定位代码。

| 位置 | 内容 |
| --- | --- |
| `pages/` | 被路由直接加载的页面，如[成本分析](../frontend/src/features/analytics/pages/CostAnalysis.vue)。 |
| `components/` | 域内组件。复杂面板按子目录分组，如[请求详情](../frontend/src/features/usage/components/request-detail-drawer)。 |
| `composables/` | Vue 组合式函数。文件名与 `useXxx` 导出一致，如[报表筛选和滚动时间范围](../frontend/src/composables/reporting/useOverviewQuery.ts)。 |
| `utils/` | 不依赖页面生命周期的逻辑，如[报表查询转换](../frontend/src/utils/reporting/query.ts)。后台解析进程从 [bodyDocument.worker.ts](../frontend/src/features/usage/utils/bodyDocument.worker.ts) 进入，界面通过消息传入已翻译的占位文字。 |
| `types.ts`、`__tests__/` | 仅本业务使用的数据类型和就近维护的测试。 |

跨业务的输入输出类型放到 [types](../frontend/src/types)，例如[路由策略与决策记录](../frontend/src/types/routing.ts)和[日期范围](../frontend/src/types/dateRange.ts)。[时区转换](../frontend/src/utils/dateRange.ts)供报表和公共日期组件共用。`api`、公共组件、公共组合式函数、`lib`、`types` 和公共工具保持独立，单向由业务功能引用。

## 从旧路径迁移

| 原网关路径 | 当前归属 |
| --- | --- |
| `state/core.rs`、`data/state/core.rs` | `state/` 下的装配与各项行为，`data/repositories/` 下的仓储 |
| `api/core.rs`、`api/handlers/admin/system/core/` | `api/status.rs` 和 `api/handlers/admin/system/settings/` |
| `identity/roles.rs`、`identity/ip_rules.rs` | `crates/aether-identity/src/` |
| `dispatch/pool/`、`wallet/quota.rs` | `crates/aether-scheduling/runtime` 和 `providers/quota.rs`，提供商额度规则在 `crates/aether-provider/quota` |
| `control/auth`、`management_token_auth.rs` | `identity` |
| `handlers`、`control/route`、`router` | `api/handlers`、`api/control/route`、`api/router` |
| `handlers/admin/provider/pool/config.rs`、`pool/runtime` | `crates/aether-scheduling/runtime`，后台响应在 `api/handlers/admin/provider/pool_admin` |
| `request_candidate_queue.rs`、`request_candidate_runtime.rs` | `dispatch/candidates/queue`、`dispatch/candidates/runtime` |
| `ai_serving`、`execution_runtime`、`orchestration` | `execution/serving`、`execution/runtime`、`execution/orchestration` |
| `wallet_runtime` | `wallet` |
| `provider_plugin`、`model_fetch` | `providers/plugins`、`providers/model_fetch` |
| `main.rs` 内的启动、配置和命令实现 | `bootstrap` |

按 Rust 模块路径配置的日志过滤器需跟随新目录调整，例如 `aether_gateway::execution::runtime` 和 `aether_usage_runtime::runtime::persistence`。按包过滤的 `aether_gateway=info` 仍可用。显式指定日志目标的代码沿用原名称。

## 验证改动

[工作区检查](../apps/aether-gateway/tests/architecture/layout/workspace.rs)通过 Cargo 元数据校验包名、路径和工作区正常依赖的传递关系，区分测试依赖。检查会确定库、程序、示例、构建脚本和测试入口，从入口逐层查找子模块。[语法检查](../apps/aether-gateway/tests/architecture/layout/syntax.rs)解析源文件中的声明，覆盖平台及功能条件下的代码。它不展开宏，也不检查动态生成的源码。

[前端目录检查](../frontend/src/router/routes/__tests__/feature-layout.spec.ts)检查文件位置、组件与组合式函数命名、公共层依赖和后台解析器边界。[路由检查](../frontend/src/router/routes/__tests__/feature-pages.spec.ts)核对页面清单并验证关键路径的权限和延迟加载。

只验证布局时可以运行以下命令。

```sh
cargo test --locked -p aether-gateway --test architecture_guard -- architecture::layout::
(cd frontend && npm run test:run -- src/router/routes/__tests__)
```

从仓库根目录运行。新增模块使用标准 `mod` 声明，单元测试放在相应模块的 `tests.rs` 或 `tests/`。跨领域约束集中在[架构检查](../apps/aether-gateway/tests/architecture/layout.rs)和[领域依赖检查](../apps/aether-gateway/tests/architecture/workspace_tiers.rs)。

```sh
cargo test --locked -p aether-gateway --test architecture_guard
cargo test --locked -p aether-identity -p aether-provider-catalog -p aether-provider-quota -p aether-ai-models -p aether-video-tasks-contracts
cargo test --locked -p aether-scheduling-contracts -p aether-scheduling-pool -p aether-scheduling-dispatch -p aether-scheduling-selection -p aether-scheduling-runtime -p aether-scheduling-routing -p aether-provider-pool
RUST_MIN_STACK=16777216 cargo test --locked -p aether-gateway --lib -- dispatch::
cargo test --locked -p aether-money -p aether-billing-pricing -p aether-billing -p aether-wallet -p aether-admission
cargo test --locked -p aether-usage-contracts -p aether-usage-metering -p aether-usage-runtime
cargo test --locked -p aether-testing-integration --test usage_wire_billing
cargo test --locked -p aether-data-adapters-postgres --lib -- usage::
cargo test --locked -p aether-testing-integration --test charging_daily_e2e
(cd frontend && npm run type-check && npm run test:run)
```

百万账号基准见[池内调度复测](pool-scheduling.md#本地验证)。测量真实 HTTP 转换、额度查询及结算吞吐的命令见[计费性能复测](charging.md#性能复测)。日常开发和压测使用隔离的临时数据库。
