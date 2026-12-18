# 每日洞察

用户可以在「每日洞察」复核一天的用量、应计费用和实际扣款。管理员还可以核对整套部署的月度预算、成本归属和渠道质量。日报按需生成，访问同一天会读到最新的补结算和纠错结果。

[个人和管理工作台](../frontend/src/features/dashboard/pages)展示摘要。[报表中心](../frontend/src/features/analytics/pages/ReportCenter.vue)、[成本分析](../frontend/src/features/analytics/pages/CostAnalysis.vue)和[用户统计](../frontend/src/features/analytics/pages/UserStats.vue)归入统计分析模块。共用时间范围和筛选在 [reporting](../frontend/src/composables/reporting) 维护，路由和权限仍由路由表控制。

## 从页面查账

1. 个人从 `/dashboard/daily` 进入，管理员从 `/admin/daily` 进入。默认展示浏览器时区的昨天，可以更改时区和日期。日期、时区、视图和归因维度支持通过 URL 保存。
2. 个人账单并列显示应计、充值余额实扣、请求量和首字节 P95。两天费用和分摊都完整时，可对比套餐抵扣、赠金、充值余额和透支的变化。企业页同时突出每千次请求费用。趋势图可以切换请求、费用、Tokens 和单位成本。「查看每日数据」提供数字表格。
3. 在「费用变化归因」选择模型或 API Key。点击分组名称会带着这一天的精确时间范围进入用量明细，管理员也可按成员或最终渠道进入。用量页顶部的个人统计显示所选时段整体数据，明细列表和分页总数使用筛选条件。
4. 管理员在「企业预算」按 API Key 分组，可以为已显示的 Key 设置项目和部门。项目及部门统计采用请求创建时已生效的归属。若请求发生在第一次分配之前，费用进入「未分配」。修改或清空分配不会改写历史。API Key 行的归属按钮显示当前标签。
5. 月度预算跟随所选报表的自然月。个人和全站预算分开保存。达到 80%、预计超支或实际超支时，页面展示预警。预算只用于分析，超支后仍能请求。预算保存在月份和范围下，切换时区不会另建预算，月初和月末的统计边界会随时区变化。
6. 「渠道运营」按最近七个已结束自然日比较首试、最终结果、429、5xx、延迟和有记录的上游成本。下方表格在请求结果、实际执行尝试和成本样本之间切换。按挽回数量列出当天最多 100 条「首试失败渠道 → 首个重试成功渠道」路径，包含同渠道重试。占比的分母为当日全部挽回请求，未展开或超出上限的部分计入「其他路径」。
7. CSV 使用 UTF-8 BOM，保留接口原始金额、分组、日期、时区和完整性标记。空值表示未知。电子表格软件可能自动截断长数字，复核账目时可将金额列按文本导入。

这里的企业范围对应当前部署的全部用量，包括独立余额 Key。部门和项目是成本标签，不授予查看权限。个人范围来自登录用户的凭证所有者 ID。成员归因仅使用能识别为成员账号的请求，独立 Key 不归到成员名下。页面和接口都不返回密钥明文。

## 统计规则

- 按请求创建时间入账，采用报告时区当天的首个有效时刻到下一日的首个有效时刻，含起点、排除终点。用量明细沿用服务端返回的 UTC 起止时间。跨午夜重试归回请求创建日。排除 `record_kind=session` 的父记录，避免与子请求重复计数。
- 每日序列覆盖最近 14 日和月初至报表日的并集。跨夏令时的本地日可能有 23 或 25 小时。尚未结束的当天不能选为日报日期。
- 基础计价取自结算价格。客户应计金额使用既有 `usage_analytics_facts_v1.billable_amount`，沿用结算时的计费倍率快照和历史兼容逻辑。价格变化可能来自倍率、模型结构或单次用量。未记录的活动优惠无法单独归因。
- 应计仅汇总已结算且有价格的记录。作废请求金额为零。套餐抵扣、赠金扣款、充值余额扣款和透支仅汇总分摊完成的记录。它们用于解释结算构成，不能再加到应计上。历史分摊不完整时，页面显示分摊覆盖数。
- 个人账单按资金来源分别计算两天的差额。例如，应计增加 5 美元，赠金多扣 4 美元，其他抵扣不变，充值余额就只多扣 1 美元。任一天费用不完整或存在未完成分摊的结算，资金来源差额均留空。单项金额未知时该项差额留空。
- 日变化等于当日应计减前日应计。请求量影响等于请求量差乘以前日每次请求的均价，均价影响等于日变化扣除请求量影响。举例来说，前日 100 次共 10 美元，今日 120 次共 15 美元，新增的 5 美元中有 2 美元来自请求量，3 美元来自均价。前日无请求时只展示总变化。
- 仅保留绝对变化额最大的 100 组，其他组汇总为「其余分组」。展示时按增量降序，汇总行置后。计费以美元为单位，金额作为八位小数的字符串传输，页面金额按可读精度格式化。
- 月末预测等于当月截至报表日的累计应计，加上截至该日最近七个完整自然日的日均应计乘以本月剩余天数。月初允许引用上月样本，累计只计算本月。无请求的完整日计零，最近七日全无请求时暂停预测。月末展示实际累计。余下日均可用等于非负剩余预算除以余下天数，向下取至八位小数。
- 已标记为无法恢复的小时、待结算和缺价都会影响完整性。有缺口时显示已知金额，受影响的比较和预测留空。没有历史记录也没有缺失标记的日子按零请求处理。上线初期样本较少或负载突变时，建议结合趋势图判断预测。
- 首次成功率等于首试成功数除以有尝试轨迹的请求数。最终成功率等于最终成功数除以最终成功与失败之和，排除取消和未结束请求。重试挽回要求首试失败、后续尝试成功且请求最终成功。缺少轨迹的请求保留最终状态，计入未知首次渠道。
- 首试和挽回归到首次执行的渠道。429、5xx、尝试数和尝试 P95 归到实际执行渠道。首字节 P95 和已记录的上游成本归到最终处理渠道。P95 直接从非空测量样本计算。成本取已结算请求的上游成本快照，历史记录回退到 `actual_total_cost_usd`，每个请求至多计一次。缺少逐次重试结算时，无法核算额外的重试开销。报表不会将缺失样本推算成实际账单。

## 接口

| 方法 | 路径 | 身份与用途 |
| --- | --- | --- |
| GET | `/api/users/me/usage/daily` | 登录用户的个人日报 |
| PUT | `/api/users/me/usage/monthly-budget` | 登录用户设置或清除自己的预算 |
| GET | `/api/admin/overview/daily` | 管理员查看全站日报 |
| GET | `/api/admin/overview/channels` | 管理员查看渠道质量与成本 |
| PUT | `/api/admin/overview/monthly-budget` | 管理员设置或清除全站预算 |
| PUT | `/api/admin/overview/key-assignment` | 管理员设置 API Key 的项目和部门 |

GET 必须传 `date=YYYY-MM-DD` 和 IANA 时区 `timezone`。日报可选 `group_by`，个人支持 `model` 和 `api_key`，全站还支持 `member`、`provider`、`department`、`project`。默认为 `model`。未知或重复参数会返回 400，渠道接口不接受分组参数。

日报返回 `from`、`until` 表示选中自然日的 UTC 边界。`series` 给出按日趋势，`groups` 比较当日和前日，`change` 区分请求量和均价影响，`allocation_change` 列出各资金来源变化，`budget` 给出当月累计和预测。渠道报表返回 `series`、所选日和前日的 `providers`、当日挽回路径 `recoveries` 和缺失日期 `gaps`。个人报表只允许读取登录账号的费用。

预算写入使用 JSON 对象，金额为正数，整数最多 12 位，小数最多 8 位。清除时显式传入 `null`。

```json
{"month":"2026-12","amount":"1500.00"}
```

归属写入使用 API Key 的内部 ID。两个标签都需提供，分别允许最多 64 个字符，传入 `null` 即清除对应标签。相同的连续写入不会重复添加归属历史。

```json
{"api_key_id":"key-id","project":"搜索","department":"产品研发"}
```

## 实现及升级

- [统计领域库](../crates/aether-analytics/src/lib.rs)负责日期范围、金额精度、分组贡献和月度预测，不依赖 HTTP 或数据库。修改预测策略从 [cost.rs](../crates/aether-analytics/src/cost.rs) 开始。
- [网关处理器](../apps/aether-gateway/src/api/handlers/shared/insights.rs)解析参数、校验范围和控制并发。优先读取后台数据池，未配置时复用主数据池。每个网关进程同时允许 4 个报表读取，超出返回 503，读取超时为 20 秒。认证和请求转发无需等待统计分析。
- [PostgreSQL 读写](../crates/aether-data/adapters/postgres/src/usage/insights.rs)在一次只读、可重复读事务内计算同一份报表，单条查询超时 14 秒。最近两日归因同时生成日报总计，较早的日期复用已完成且没有待处理修订的小时汇总。旧版、未覆盖或边界不完整的小时从明细重算。渠道查询按七日请求范围读取尝试轨迹，不会枚举账号池。
- [Vue 功能目录](../frontend/src/features/analytics/pages/ReportCenter.vue)独立处理选择范围、图表、设置和导出。网络合同集中在 [dailyInsights.ts](../frontend/src/api/dailyInsights.ts)。生成文件不需要把请求体或响应体传给报表页。
- 使用项目已有的 PostgreSQL 迁移流程，在启用接口前应用 [20261214000000_daily_insights.sql](../crates/aether-data/adapters/postgres/migrations/20261214000000_daily_insights.sql)。再应用 [20261214000100_index_daily_insights_owner.sql](../crates/aether-data/adapters/postgres/migrations/20261214000100_index_daily_insights_owner.sql)，该迁移使用 `CREATE INDEX CONCURRENTLY` 为个人范围的小时汇总建立索引，需要在事务外执行。新增全站小时汇总表、月度预算表和归属历史表，无需回填历史费用。历史小时汇总随正常重建写入新字段，初次访问旧记录可能需要扫描更多原始数据。
- 当前版本按需查询，未启用定时投递。统计的预算预警不参与鉴权、扣款、限流或调度。

### 升级中断与恢复

在已启用概览统计的旧库上，如果升级中断，后台任务仍会按原有格式发布小时和日汇总。每次重建都会在事务里确认新表是否可用。迁移完成后，下次重建即可同时发布新汇总，无需清空队列或重启任务。迁移期间旧格式发布的小时会走明细查询，直到对应时段重建。预算、归属和日报接口应在两条迁移完成后开放。

[升级回归测试](../crates/aether-data/runtime/src/lifecycle/migrate/tests/overview_migration_safety.rs)从只安装概览表的数据库开始，先生成一次汇总，再模拟索引创建超时。测试在中断期间提交两条请求，重试升级，并核对原有汇总、队列和同一进程下一次生成的新汇总，确保三条请求都只计入一次。

### 小时汇总和补结算

[后台任务](../crates/aether-data/adapters/postgres/src/usage/overview_buckets.rs)在一次扫描中按原有维度聚合，再将各组相加，给 `analytics_hourly_totals` 写入一行不含用户标识的全站总计。分组、全站总计和当前修订号在同一事务内发布。个人查询从已建立所有者索引的 `stats_overview_hourly` 读取对应行。旧的或匿名化的记录仍以归属快照为准。

[趋势查询](../crates/aether-data/adapters/postgres/src/usage/queries/insights_trend.sql)按 UTC 整小时检查覆盖率、修订号、待处理事件和数据格式。全站汇总还要匹配本次构建时间。迟到的结算会产生待处理事件，查询在重建前直接读取受影响时段的明细。半小时或四十五分钟时区中，跨本地午夜的小时也按明细拆分。相邻的未覆盖时段合并读取。诊断时可以在测试进程里设置 `AETHER_OVERVIEW_PROJECTION_READS=false`，逐日核对汇总与明细计算的结果。

容量评估应分开测量较早日期的历史趋势、最近两日的分组和七日渠道统计。后两项仍计算精确分位数并读取请求明细，开销随时间窗口内的请求数和尝试数增加。检查有汇总、无汇总、迟到结算及多时区四种场景，并分别记录 SQL 执行时间、报表接口响应时间和正常模型请求的首字节时间。

## 本地验证

[从响应核对到日报](charging.md#从响应核对到日报)覆盖单账号和评分池，分别检查开启和关闭小时汇总读取时的个人、全站和渠道结果。同一笔用量在请求后调价时应保留原价，其他用户查询不能包含这笔用量。

```sh
cargo test --locked -p aether-analytics
cargo test --locked -p aether-testing-integration --test charging_daily_e2e
cargo test --locked -p aether-data-runtime --lib daily_insights
cargo test --locked -p aether-data-runtime --lib -- overview_migration_safety overview_dirty_events legacy_overview_upgrade
RUST_MIN_STACK=16777216 cargo test --locked -p aether-gateway --lib -- daily_reports daily_reporting_routes insights::tests
RUST_MIN_STACK=16777216 cargo test --locked -p aether-gateway --test architecture_guard
(cd frontend && npm run type-check && npm run test:run -- src/features/analytics)
```

真实数据库测试使用具备建库权限的隔离 PostgreSQL 实例。设置 `AETHER_TEST_DATABASE_URL` 之后，以下命令会新建一次性数据库，运行迁移、写入测试样本并在结束后清理。

```sh
cargo test --locked -p aether-data-adapters-postgres --lib usage::insights -- --include-ignored
```
