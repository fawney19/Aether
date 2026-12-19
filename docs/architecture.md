# Aether 架构与代码审查

[代码目录与改动入口](code-layout.md)按业务场景列出文件位置、依赖方向和验证命令。

网关在进程内组织一次模型请求。调度、鉴权规则、计费、钱包和统计各自用 Rust 库封装，队列和数据库保留独立的运行时实现。[包名迁移表](code-layout.md#旧包名迁移)列出构建脚本和导入路径的变动。

## 从哪里开始

Cargo 工作区包含 55 个包。网关直接依赖其中 34 个包，在进程内组装 HTTP、调度、存储、执行、用量和后台任务。数量来自 `cargo metadata --locked --no-deps --format-version 1`，只统计工作区成员和它们声明的常规依赖，包含可选项。查找一项业务规则时，先看对应的领域库和数据合同，再沿着网关入口找调用方。

池内决策只借用[当前页的调度状态](../crates/aether-scheduling/runtime/src/types.rs)。[跨组选择](../crates/aether-scheduling/selection)和模型同步共用[模型名匹配规则](../crates/aether-provider/catalog/src/mapping.rs)。调度可读取提供商额度，用户资金由钱包管理。计费与结算通过[用量事实](../crates/aether-usage/contracts/src/facts)交换数据。[报表查询接口](../crates/aether-data/contracts/src/repository/usage)位于数据层。调整日报字段时，计费和调度无需引入报表模块。

| 改动目标 | 主要入口 | 边界 |
| --- | --- | --- |
| 浏览器交互、加载和错误状态 | [frontend/src/features](../frontend/src/features)、[frontend/src/api](../frontend/src/api) | 组件负责交互，组合函数管理状态，API 层调用管理接口 |
| 登录会话与个人任务 | [控制台 API](api/console-session.md)、[会话校验](../apps/aether-gateway/src/identity/session.rs) | 个人和管理端共用会话规则，个人任务按登录账号读取 |
| 管理路由与权限分类 | [gateway/control](../crates/aether-gateway/control)、[网关控制入口](../apps/aether-gateway/src/api/control) | 一个路由定义同时供分类和处理使用，按方法、路径和动作匹配 |
| 提供商和模型能力 | [provider/catalog](../crates/aether-provider/catalog)、[ai](../crates/aether-ai) | 保持规则可独立测试，格式转换与提供商绑定分别维护 |
| 管理用例和系统导入 | [api/handlers/admin](../apps/aether-gateway/src/api/handlers/admin)、[aether-admin](../crates/aether-admin) | 管理层协调校验、持久化和审计。可复用的输入处理在领域库中实现 |
| 账号池与调度 | [池内调度入口](../apps/aether-gateway/src/dispatch/pool_scheduler.rs)、[扫描预算](../crates/aether-scheduling/dispatch/src/pool/scan.rs)、[策略](../crates/aether-scheduling/pool/src/scheduler.rs)、[性能与上线检查](pool-scheduling.md) | 网关按页取账号、校验、组装窗口。池内策略与跨组的[候选排序](../crates/aether-scheduling/selection/src)分开维护 |
| 选择上游和发送请求 | [planner](../apps/aether-gateway/src/execution/serving/planner)、[execution/runtime](../apps/aether-gateway/src/execution/runtime) | 规划器决定目标，执行节点解析本机地址并选择传输方式 |
| 数据读写 | [数据合同](../crates/aether-data/contracts)、[PostgreSQL](../crates/aether-data/adapters/postgres)、[内存实现](../crates/aether-data/runtime) | 查询形状在合同中声明。事务和聚合下推到适配器 |
| 每日洞察、预算与渠道质量 | [统计领域库](../crates/aether-analytics)、[前端报表](../frontend/src/features/analytics)、[统计口径和接口](daily-insights.md) | 报表只读取请求和结算事实，预算与项目归属在分析模块维护 |
| 用量与运行状态 | [usage](../crates/aether-usage)、[runtime](../crates/aether-runtime) | 区分用量事件、异步处理和短期协调状态 |
| 身份、权限与请求限额 | [鉴权](../apps/aether-gateway/src/identity)、[准入](../apps/aether-gateway/src/admission)、[规则与时间窗口](../crates/aether-admission/src/plans.rs) | 权限按请求校验。套餐限额按用户加载，预留按请求和尝试管理 |
| 计费与钱包 | [请求定价](../crates/aether-billing/src/request_pricing.rs)、[定价规则](../crates/aether-billing/pricing/src)、[钱包](../crates/aether-wallet/src) | 计价决定应收，钱包决定资金来源。扩展折扣见[准入、计费与结算](charging.md) |
| 结算与对账 | [用量处理](../crates/aether-usage/runtime/src/settlement.rs)、[数据库事务](../crates/aether-data/adapters/postgres/src/settlement.rs) | 独立记录客户应收、实际资金分摊和渠道采购成本。重复结算读取已有收据 |
| 隧道与可选插件宿主 | [aether-tunnel](../apps/aether-tunnel)、[plugins/runtime](../plugins/runtime) | 进程独立运行。内置提供商无需部署插件宿主 |

## 提供商插件

下图的箭头表示调用或数据传递方向。管理操作和模型流量共享兼容性规则，各自使用独立的 HTTP 客户端路径。

```mermaid
flowchart LR
    UI[插件中心与提供商表单] --> API[PluginRoute]
    API --> Admin[管理用例]
    Admin --> Policy[插件能力与格式规则]
    Admin --> Coordination[变更协调与绑定复核]
    Coordination --> Catalog[提供商目录与事务]
    Admin --> Client[宿主管理客户端]
    Client --> Host[Go 插件宿主]
    Caller[模型请求] --> Planner[请求规划器]
    Planner --> Policy
    Planner --> Plan[ExecutionPlan]
    Plan --> Executor[PlanRequest]
    Executor --> Builtin[内置上游]
    Executor --> Host
    Host --> Plugin[已激活插件]
```

### 审查发现与处理

| 影响 | 原有行为和后果 | 现在的约束 |
| --- | --- | --- |
| 高 | PostgreSQL 的健康摘要省略代理、传输配置和自动获取模型状态。启用不兼容的密钥后，绑定检查可能仍通过 | [路由摘要](../crates/aether-provider/catalog/src/repository/types.rs)只返回提供商 ID 和三个标志。数据库按提供商聚合启用的密钥，内存实现遵循相同语义 |
| 高 | 多个网关实例的本地缓存独立。拿到变更租约后，旧记录仍可能覆盖另一个实例刚写入的绑定或代理配置 | [变更协调](../apps/aether-gateway/src/api/handlers/admin/provider_plugins/coordination.rs)在租约内绕过本地缓存和较早的在途读。替换整条提供商记录时比对原始快照，端点和密钥校验只复核类型和绑定。激活与卸载也检查停用的提供商 |
| 高 | 单条密钥和批量操作的校验不一致。批量启用、设置代理或导入可以引入冲突 | [写入路径](../apps/aether-gateway/src/api/handlers/admin/provider_plugins/writes.rs)共享校验。批量更新先检查整批，导入按行返回失败原因并继续处理其余记录 |
| 中 | 目录刷新失败会留下旧的可安装版本。分页中断、重复或乱序响应也可能让用户基于过时的状态继续操作 | [分页读取](../frontend/src/api/providerPlugins.ts)校验总数和重复版本。[目录](../frontend/src/features/providers/composables/usePluginCatalog.ts)只接受最近一次请求的结果，失败时清空。[已安装列表](../frontend/src/features/providers/composables/usePluginInventory.ts)刷新失败时保留只读快照。取消确认不会触发变更 |
| 中 | 旧清单由宿主推断提供商类型，表单可能隐藏可用的已有绑定 | [表单兼容性](../frontend/src/features/providers/utils/pluginCompatibility.ts)和[核心策略](../crates/aether-provider/catalog/src/plugin.rs)区分推断和显式声明，同时检查认证方式、原生格式和能力 |
| 中 | 宿主 URL、超时、响应限制和版本回退与业务处理交织。连接预热和发送请求各自解析目标 | [宿主管理客户端](../apps/aether-gateway/src/providers/plugins/host.rs)负责管理协议。[请求构造](../apps/aether-gateway/src/execution/runtime/transport/request.rs)为预热和发送解析相同的目标与客户端选项 |

### 写入顺序和一致性范围

1. [管理入口](../apps/aether-gateway/src/api/handlers/admin/provider_plugins.rs)使用[共享路由](../crates/aether-gateway/control/src/provider_plugins.rs)解析请求。登记仓库和安装版本不切换流量，下载期间不占用绑定变更租约。
2. 更新已有提供商时，先取得提供商租约并重新读取。若服务端准备写入期间原记录有变化，返回 HTTP 409。修改端点或可能冲突的密钥时只校验提供商类型和绑定。涉及绑定的写入再取得共享租约。兼容所有绑定的密钥写入可直接执行。
3. 绑定时核对已激活版本、启用的端点与密钥设置。创建托管端点或解除绑定时，提供商记录与相关端点变更在同一仓储操作内提交。解除绑定只停用托管占位地址对应的端点。
4. 切换插件版本前，批量读取所有关联提供商的端点和路由摘要。整插件卸载要求先解除绑定。删除单个版本时，有绑定就由宿主在自身锁内检查该版本处于非激活状态。
5. 已发出的请求继续由原版本处理。部署说明和本地演练见[插件宿主运维文档](operations/provider-plugin-center.md)。

租约只协调遵循同一协议的写入方。多网关要共享运行状态和同一个逻辑宿主。比较的基准是网关收到请求后读取的记录，无法识别浏览器打开表单至提交期间的所有修改。直接写数据库、直接操作宿主、清理已删除对象的引用和恢复备份有独立的写入流程。恢复前后应核对目标环境的插件版本与绑定。PostgreSQL 事务覆盖本地数据，宿主切换是独立操作。

## 模型请求的规划和发送

1. [Chat](../apps/aether-gateway/src/execution/serving/planner/standard/normalize/chat.rs) 和 [Responses](../apps/aether-gateway/src/execution/serving/planner/standard/normalize/responses.rs) 在规划阶段生成具名的 [`OpenAiProviderConversion`](../crates/aether-ai/formats/src/formats/shared/standard_normalize.rs) 参数。两者共享 Gemini 工具定义保留规则。Responses 传入客户端格式和历史范围，Chat 仍按自身的输入兼容规则处理。旧的按位置传参入口保留供其他调用方使用。
2. [插件规划器](../apps/aether-gateway/src/execution/serving/planner/plugin_relay.rs)根据提供商及原生格式选择转发路径。新计划携带插件标识，执行节点按本机配置解析宿主。
3. [执行层](../apps/aether-gateway/src/execution/runtime/transport.rs)让连接预热与请求发送共用 `PlanRequest::resolve`，统一地址与传输选项。请求头、压缩和请求体构造留到发送阶段。
4. [响应处理](../apps/aether-gateway/src/execution/runtime/transport/response.rs)和[流式转换](../apps/aether-gateway/src/execution/runtime/stream_pump.rs)使用同一份 JSON 解析逻辑。Connect 以帧传输，按原协议保留。明确标注为 JSON 的损坏数据会返回错误，未标注类型的响应仅在解析成功时转换。[大小限制](../apps/aether-gateway/src/execution/runtime/transport/limits.rs)集中处理传输字节、解压后字节、Base64 和结果序列化上限。

### 池内调度

[请求规划器](../apps/aether-gateway/src/execution/serving/planner/candidate_materialization.rs)将选定的提供商组交给 [PoolKeyCursor](../apps/aether-gateway/src/dispatch/pool_scheduler.rs)，需要重试时再取下一项。新增池内排序策略从 [scheduling/pool](../crates/aether-scheduling/pool/src/scheduler.rs) 开始。涉及候选集合或数据访问时再调整调度页、数据合同与存储适配器。用户鉴权、格式转换、结算和分析模块不依赖具体的账号查找方式。扫描限制、缓存有效期、索引与复测步骤见[大账号池调度](pool-scheduling.md)。

### 请求准入与结算

[鉴权入口](../apps/aether-gateway/src/identity/gate.rs)处理身份拒绝和模型访问权限。[套餐准入](../apps/aether-gateway/src/admission/plan/requests.rs)取得用户侧的配额和并发许可。规划器把路由信息交给计费模块保存请求时的价格，网关用最终转换后的请求体估价。每次候选尝试只持有自己的[请求报价](../apps/aether-gateway/src/admission/capacity.rs)，供余额检查和[费用预留](../apps/aether-gateway/src/admission/plan/reservations.rs)复用。实际金额在用量到达后结算。

[准入、计费与结算](charging.md)记录了如何增加价格因子、如何处理额度和钱包补扣、结算重放的事务边界及复测方法。

## 从请求到日报

请求处理过程中，鉴权、账号选择、格式转换和上游执行沿用各自的模块。处理完成后，用量、结算快照和尝试轨迹构成报表的数据来源。报表读取、月度预算与成本标签都留在服务请求的关键路径之外。

```mermaid
flowchart LR
    Usage[用量与结算快照] --> Worker[后台小时汇总]
    Worker --> Hourly[全站总计与个人分组]
    Hourly --> Adapter[统计数据适配器]
    Usage -->|最近两日或汇总缺失| Adapter
    Attempts[上游尝试轨迹] --> Adapter
    Settings[预算与归属历史] --> Adapter
    Adapter --> Domain[aether-analytics]
    Domain --> API[日报与渠道接口]
    API --> UI[个人账单和管理员视图]
```

变更预测算法、差额拆分和完整性规则时，优先修改 [aether-analytics](../crates/aether-analytics/src)。统计领域库只接收已经按范围过滤的聚合数据，依赖边界由[架构测试](../apps/aether-gateway/tests/architecture/workspace_tiers.rs)检查。新增促销如果已落入现有结算金额，历史日报会沿用交易发生时的计价结果。若要按活动独立归因，需要结算时记录可追溯的活动标识和抵扣金额，再为查询和页面增加对应维度。详见[每日洞察](daily-insights.md)。

## 系统导入与回滚

原来的系统导入将配置和用户预检、写入、回滚及测试集中在同一文件。拆分后，[入口](../apps/aether-gateway/src/api/handlers/admin/request/system/import.rs)保留模式、变更记录和聚合流程。各阶段在 [import 子目录](../apps/aether-gateway/src/api/handlers/admin/request/system/import) 中有独立的职责。

| 代码 | 需要保持的行为 |
| --- | --- |
| `config_document.rs` | 解析配置、保留字段是否提供的信息、按依赖排序。选择器先处理，依赖目标地址的设置在目标字段后处理 |
| `config_preflight.rs`、`config_apply.rs` | 预检返回已解析的配置供写入复用。聚合导入开始前先核对两个阶段，真正写入时再次检查当前状态 |
| `provider_config.rs`、`provider_keys.rs`、`provider_models.rs` | 兼容历史字段、导入格式、模型映射和账号标识 |
| `user_fields.rs`、`user_preflight.rs`、`user_apply.rs` | 统一解析用户字段，模拟合并冲突，按导入模式执行用户、分组和 API Key 写入 |
| `usage.rs`、`wallet.rs` | 用量聚合与钱包目标独立验证和同步 |
| `rollback.rs` | 使用本次变更记录补偿。对已存在对象核对写入后的状态，避免覆盖导入期间由其他请求修改的内容 |
| `tests.rs` | 保留原有导入格式、版本校验、回滚及兼容性测试 |

## 回归验证

在项目根目录运行以下命令。网关测试采用仓库 CI 的线程栈配置。PostgreSQL 专项测试只应指向一次性测试库。插件演练需要本地 Go 工具链和示例插件源码，依赖说明见[本地验收](operations/provider-plugin-center.md#本地验收)。

```sh
cargo fmt --all --check
cargo clippy --locked --workspace --exclude aether-testing-integration --lib --bins --examples -- -D warnings
cargo test --locked -p aether-gateway --test architecture_guard
cargo test --locked -p aether-provider-catalog -p aether-gateway-control
RUST_MIN_STACK=16777216 cargo nextest run --locked --workspace --exclude aether-testing-integration
cargo test --locked -p aether-testing-integration --bins --tests
cargo test --locked -p aether-data-adapters-postgres --lib -- --ignored --test-threads=1 live_provider_plugin live_pending_batch_and_terminal_upserts_count_each_provider_request_once
python3.11 -I tools/verify_provider_plugins.py
(cd plugins/runtime && go test -race ./... && go vet ./...)
(cd frontend && npm run type-check && npm run test:run && npm run build)
```

[PostgreSQL 回归作业](../.github/workflows/rust-ci.yml)在临时数据库上验证端点事务回滚、启用密钥路由摘要和并发用量计数。[计数用例](../crates/aether-data/adapters/postgres/src/usage/tests/pending.rs)让同一批 32 个请求的初始状态和最终状态并发持久化。连接池保留一个位置给批量操作，其余位置用于逐条写入，逐请求断言计数增量之和为 1。写入前的任务容量限制由[独立用例](../crates/aether-data/adapters/postgres/src/usage/preparation.rs)验证。

## 后续审查优先级

1. **跨进程的一致性。** [管理回归测试](../apps/aether-gateway/src/api/handlers/admin/provider_plugins/tests.rs)使用共享仓储模拟外部写入，安装了 `redis-server` 时还会用两个独立客户端验证互斥和释放。多个真实网关进程、宿主与数据库独立失败、恢复后缺少插件版本仍需单独演练。
2. **流式响应与用量。** [流式执行](../apps/aether-gateway/src/execution/runtime/stream/execution)已按预读、帧处理、观测和结算拆分。[PostgreSQL 用量仓储](../crates/aether-data/adapters/postgres/src/usage)已分离查询、写入、映射和计数。调整帧处理时，优先回归首字节、客户端中断、重试和结算幂等性。
3. **前端包体。** 插件管理页已按路由加载。生产构建中超过 500 kB 的资源包括主入口和文档处理 Worker。进一步拆分应依据真实页面加载和 Worker 使用情况。
