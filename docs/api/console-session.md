# 控制台会话、任务和监控接口

当前 React 外壳和 Vue 业务页共用路由、会话与 API 客户端。兼容基线为远端 `main` 的 `74b7668a4`。原有日报、插件中心和新版首页继续保留。

## 兼容与退役

按 HTTP 方法和路径模板对照旧版。`main` 的 449 项中，428 项在旧生产包中有调用映射。保留这些调用，并让新旧请求共用网关的鉴权和业务实现。新参数通过显式选项启用，默认响应继续提供旧字段。

[仅保留在服务端的清单](../../frontend/scripts/console-routes.mjs)逐项记录另外 21 个未进入旧生产包的封装，包括监控、提供商运维、部分路由管理和公开模型查询。已移除控制台未使用的封装和相应的前端模拟响应。清单核对旧封装的源文件、方法和路径，并独立保留服务端的请求体要求。即使将来的基线已经删除了这些封装，分派和 HTTP 验收仍会检查全部兼容入口。运维 `connect` 已废弃，管理员调用得到 400 和改用 `verify` 的提示，`disconnect` 仅作兼容确认。接口可路由不代表旧行为仍受支持。

运维工具仍会读取 `/_gateway/metrics`。其余 20 个入口通过 [网关计数器](../../apps/aether-gateway/src/observability/console.rs) 记录调用次数。网关输出的指标名为 `aether_gateway_console_compatibility_requests_total`。`action` 只使用固定操作名，不记录路径参数、账号和密钥。计数排除 401、403 和指标抓取本身，也会统计已废弃操作的 400。计数从进程启动时开始，第一次调用后才显示该操作。

网关的 Prometheus 文本指标前缀从 `aether-gateway_` 改为 `aether_gateway_`，服务标签仍为 `service="aether-gateway"`。前端和仓库内的压测工具都能识别这两种前缀，并分别匹配前台和后台数据库连接池。外部脚本若按旧前缀精确匹配，需要同步调整。

下线服务端地址前，在各实例观察一个完整业务周期的增量，结合部署中的旧客户端、自动化脚本和访问记录，说明替代方案并验证迁移。单次抓取或本机没有流量都不足以证明线上无人使用。更新清单后运行 `make verify-console-full`。

## 会话与访问范围

| 场景 | 身份与权限 | 请求规则 |
| --- | --- | --- |
| 公开页面 | 指南、隐私政策、服务状态 | 页面不主动恢复会话。首页按登录状态显示入口，OAuth 回调自行完成交换 |
| 登录与刷新 | 设备请求头，刷新还需要 HttpOnly Cookie | 不带旧访问令牌。登录、刷新和退出不会触发自动重试 |
| 个人控制台 | 已验证的用户会话 | 使用当前用户的 ID，受模块控制的页面需要 `active` |
| 管理控制台 | `admin` 或 `audit_admin` | 模块配置页检查 `available`。审计管理员保留只读权限，写入仍由网关判断 |
| 管理令牌与模型 API 密钥 | 各自的范围和授权规则 | 不作为浏览器会话使用 |

[网关会话校验](../../apps/aether-gateway/src/identity/session.rs)统一检查账号状态、身份、设备、会话有效期、撤销状态和安全版本。PostgreSQL 用一次带用户归属条件的查询读取账号与会话，保留用户不存在和会话已失效的错误差异。刷新令牌验证和轮换仍由刷新处理器负责。OAuth 绑定复用同一组会话约束，最终写入时还会核对会话。

[请求客户端](../../frontend/src/api/client.ts)仅给受支持的网关路径加上对应的身份信息。在同一登录会话内，共享刷新请求，原请求最多重试一次。切换账号或退出会使旧请求失效，延迟到达的 401 不能触发新账号重试。网络错误与刷新冲突不会直接清除登录。用户资料未确认时，受保护页面暂不进入。

退出请求发送时绑定当前设备和访问令牌，立即清空本地身份。重复退出共用同一请求。同一标签页发起的新登录等待退出完成，避免两个响应按相反顺序更新会话 Cookie。已发出的用户请求、登录和刷新在账号切换后不能写回旧身份。

## 错误显示与响应兼容

Vue 业务页和 React 控制台通过 [readApiErrorMessage](../../frontend/src/types/apiError.ts) 提取面向用户的错误文字。优先读取 `error.message` 或字符串 `error`，其次读取 `detail` 的字符串、对象消息或校验数组，最后读取 `message`。导出接口返回的 JSON 错误也使用同一解析器。无法识别的对象使用界面提示，避免把整个响应展示给用户。

网关的[控制台错误构造器](../../apps/aether-gateway/src/api/handlers/shared/console.rs)统一补齐 `error.type`、`error.message` 和 `detail`，保留原有状态码、冲突字段和结构化校验信息。授权、重试和兼容回退按接口约定执行。字段名和本地化校验使用 [parseApiError](../../frontend/src/utils/errorParser.ts)。

旧处理器返回本地控制台 JSON 错误时，只适配长度确定且不超过 32 KiB 的普通 4xx 和 5xx 对象。已格式化的错误、成功响应、流、压缩内容及文件直接透传。支付回调和模型推理保持各自协议。

### 分页与批量结果

[公共响应类型](../../crates/aether-admin/src/console.rs)与前端的[分页类型](../../frontend/src/api/pagination.ts)、[批量结果处理](../../frontend/src/api/batches.ts)对应。

- `pagination` 包含 `total`、`limit`、`offset`、`has_more`，偏移量从 0 开始。估算结果可附带 `total_is_estimated`。只多查一条来判断是否有下一页时，`total` 为 `null`。原有页码、偏移和嵌套字段保留。原来直接返回数组的接口保持数组形态。
- 同步且有逐项结果的操作提供 `batch`，包含 `total`、`succeeded`、`failed`、`skipped`、`uncertain`。去重或跳过的项不计作成功。通信中断后，客户端区分未发送和结果未知的项目。先刷新确认写入结果，再选择需要重试的项目。排队中的异步任务暂不报告已完成数量。
- [验收清单](../../tools/verify_console.py)中的 `ApiCoverage.BATCH_ROUTES` 包括模型分配、导入、删除，密钥删除、池操作、配额刷新、文件上传和用户操作等 12 个接口。刷新配额时省略 `key_ids` 表示全部，明确传空数组表示本次不刷新任何密钥。

## 首屏请求

`GET /api/users/me` 保留原字段。新版控制台使用 `GET /api/users/me?include_modules=true`，并行读取钱包、功能设置和个人模块状态。可选字段 `user_modules` 只包含 `referral` 与 `management_tokens` 的名称、可用、启用和激活状态。旧服务或部分读取失败时，客户端可通过 `GET /api/modules/user-status` 补取，失败时隐藏对应入口。

`GET /api/admin/modules/status` 独立鉴权。模块检查分批读取配置，Gemini 文件能力通过数据库的 `EXISTS` 判断，仅认可启用密钥上的 JSON 布尔值 `true`。不再把提供商和密钥列表传到网关逐条判断。

同时请求模块信息时，顶层可选字段 `vscodex_enabled` 表示网关的 `AETHER_VSCODEX_ENABLED` 开关。值为 `false` 时设备页跳过首次设备查询，用户仍可手动重试。旧网关省略此字段时直接查询设备。设备服务能否连接以实际请求结果为准。

管理员与审计管理员的合并响应还会返回 `provider_plugins_configured`。它只表示本地配置了有效格式的宿主地址和非空访问令牌，不探测宿主网络，也不向客户端返回配置值。未配置时插件中心展示说明，点刷新时再读取已安装列表和目录。旧网关缺少此字段时继续原来流程。审计管理员可以查看，不能安装、激活、添加仓库或卸载。

模块管理、模型指令、聊天脱敏、重要通知、Bark 和 Server 酱配置页首次挂载时，可复用同一登录身份最近 5 秒内成功读取的管理模块状态。手动刷新和修改后的确认读取会访问网关。退出或切换账号会清空已有状态，并丢弃先前账号的迟到响应。

## 健康监控与公开状态页

`/admin/health-monitor` 和 `/dashboard/endpoint-status` 默认显示原有看板。使用 `?view=status` 打开服务状态，支持通过 URL 恢复对象类别、时间范围、页码和详情。切回看板会清除状态页专用参数。

| 使用范围 | 接口前缀 | 可见内容 |
| --- | --- | --- |
| 管理员和审计管理员 | `/api/admin/endpoints/health/v2` | 管理视图包含原始对象值和尝试次数。只有可操作的管理员能在界面修改发布设置 |
| 当前用户 | `/api/users/me/health/v2` | 当前用户可见的服务指标 |
| 公开页 `/status` | `/api/public/health/v2` | 只返回管理员发布的对象和展示名称。未发布时返回 404，页面清除已有列表和详情 |

三个前缀的 `GET /objects` 支持 `include_summary=true`。`data.summary` 汇总同一筛选范围内的全部对象，时间线仅为当前页生成。列表和汇总共用一次统计读取。可传 `true`、`false`、`1` 或 `0`，默认关闭。`GET /objects/{id}` 和 `GET /summary` 保持原有协议。

客户端收到旧网关明确拒绝未知参数的 400 才回退到两个请求。如果旧网关已返回列表但忽略新参数，客户端只补取汇总。公开、个人和管理视图独立处理。页面隐藏时暂停定时轮询，重新显示时按数据更新时间恢复。管理员通过 `GET` 和 `PUT /api/admin/endpoints/health/v2/publication` 查看和保存发布配置。

`GET /api/admin/endpoints/health/endpoint/{id}` 复用管理端健康监控权限，仅返回 `endpoint_id`、`endpoint_is_active` 和 `endpoint_health_score`。不存在的端点返回 404。创建端点时未传 `is_active` 默认启用，显式传入 `false` 保持停用。

## 钱包跨页到账查询

`GET /api/wallet/recharge` 的可选参数 `track_ids` 接受 1 至 32 个不重复的订单 ID，用逗号分隔。单个 ID 支持 1 至 64 个英文字母、数字、下划线或短横线。重复参数或无效值返回 400。不传该参数的响应保持原状。

传入该参数时，`items` 已包含当前页订单。`tracked_statuses` 只补充当前用户在本页以外的充值订单，按 ID 映射到状态。其他用户的订单和套餐购买订单均不返回。全部订单都在当前页时无需额外查询，跨页时批量读取 ID 和状态。页面隐藏时暂停轮询，超过 32 笔分轮跟踪。旧网关忽略该参数时，客户端按原详情接口补取，并发上限为 4。

创建充值订单可传 `idempotency_key`。同一请求重试收到 `reused_idempotent_order=true` 时展示原订单。金额或渠道变更时使用新的请求标识，页面仅为仍在有效期内且状态为 `pending` 的订单打开支付入口。套餐下单通过 `reused_pending_order` 表示复用待支付订单。支付渠道的 `POST /api/admin/payments/gateways/{provider}/test` 仅核对已保存的启用状态与密钥是否存在，商户连接和收款需要外部联调。

## 邮件服务

管理页 `/admin/email` 从现有配置列表读取邮件服务和注册验证开关。`PUT /api/admin/system/smtp` 使用与系统配置写入相同的权限。审计管理员只能查看。管理令牌需要 `admin:system:admin`。

| 字段 | 规则 |
| --- | --- |
| `smtp_host`、`smtp_port` | 服务器地址和 1 至 65535 的整数端口 |
| `smtp_use_tls`、`smtp_use_ssl` | 分别为 STARTTLS 和隐式 TLS，不能同时开启。账号认证要求开启其中一项 |
| `smtp_user`、`smtp_password` | 首次设置认证时一起提交。密码省略、为 null 或空串时保留已设置的密码。服务器、端口、用户名或加密方式变更时须重新输入 |
| `clear_password` | 显式传 true 且不填写用户名、密码时清除已保存的登录信息，使用无需认证的邮件中继 |
| `smtp_from_email`、`smtp_from_name` | 发件人邮箱和显示名称。修改这两项时可保留已保存的密码 |

客户端只提交一次。网关核对密码绑定，沿用发信时的配置校验。PostgreSQL 在同一事务中锁定已有配置并批量写入 8 项。若读取后遇到并发修改，返回 409，保留前端草稿。已提交的更改刷新两个配置缓存。成功响应仅含 `email_configured` 和 `password_is_set`，连接状态由 `POST /api/admin/system/smtp/test` 独立验证。连接测试和实际投递分别用一次查询读取同一版本的邮件配置。旧客户端可以继续使用单项配置接口，但分次保存没有整组事务保证。

`POST /api/admin/system/important-notification/test` 仅允许有写权限的管理员调用。省略请求体或提交空对象时使用默认通道。可用 `item_key` 选择通知模板，`channel` 支持 `email`、`server_chan`、`bark`、`all`，省略或传 `global` 时按通知项和默认配置选择通道。未知字段、通道名或不符合约定的请求体返回 400 和 `error.type = invalid_request`，不发送通知。投递结果需检查 `success` 和各个 `channels` 条目。

## 邀请返利

管理员向 `POST /api/admin/referral-rewards/{id}/retry` 或 `POST /api/admin/referral-rewards/{id}/void` 传递可选的 `note`。网关去除首尾空白，只保存非空备注。类型错误返回 400。重复补发已入账的返利或再次作废已作废的返利返回 400，不新增流水。审计管理员无写入权限。

返利增加邀请人的赠款和总余额，充值本金和可退款余额不变。注册奖励、支付奖励、管理员补发、退款冲回和后台对账发生余额变动后，当前网关实例会清除钱包快照及依赖余额的访问判断。支付回调重放时即使只发生冲回也会返回受影响的奖励供网关刷新缓存。见[邀请返利运行规则](../operations/referrals.md)。

## 提供商运维配置

`PUT /api/admin/provider-ops/providers/{id}/config` 支持新提供商首次保存和清除后重新保存。已有配置的读取和修改沿用原来的凭据检查。如果旧配置损坏，网关会返回错误，避免覆盖原值。

保存和验证都优先使用请求中的地址。省略地址时，沿用已保存的地址。首次配置也可从提供商端点、配置或主页取得地址。仍无地址时返回提示。切换架构、认证类型或目标地址时须重新填写凭据。读取配置返回脱敏字段，已有有效地址时无需再查端点。保存成功只代表配置写入成功，实际连通性需要另行验证。

### 提供商余额

`POST /api/admin/provider-ops/batch/balance` 接受 ID 数组或带 `provider_ids` 的对象。传空数组返回空对象，省略请求体时查询已配置运维的活跃提供商。结果按去重后的 ID 返回。客户端应检查每项 `status`，HTTP 200 也可能包含 `pending`、`not_configured` 或认证失败。

批量读取每组最多 128 个缓存键。单个缓存损坏只影响该项。批量缓存服务不可用时按原并发上限逐项回退。首次查询沿用后台刷新行为，后续查询等待中的项目时客户端传 `refresh_cached=false`，命中缓存便直接返回，未命中时仍可补发刷新。单项 `GET /api/admin/provider-ops/providers/{id}/balance?refresh=false` 命中缓存直接返回，未命中时同步查询。单项 `POST` 为主动刷新。

部分上游在查询余额时会联动签到。审计管理员保留状态读取权限，控制台不为其发起余额和签到请求。切换账号、失去权限及卸载页面时旧轮询失效。单个提供商的修改不会中断其他行的轮询。达到三次重试上限后界面结束等待并提示余额暂不可用。

`POST /api/admin/provider-ops/providers/{id}/verify` 用于验证运维配置。云端基线未实现持久连接，旧 `connect` 路由保留拒绝行为，`disconnect` 只确认断开请求。配置状态中的 `disconnected` 不能用来判定余额接口是否可用。配置缺失时 `connect` 返回 400。

## 配置与用户数据迁移

| 用途 | 下载 | 上传 |
| --- | --- | --- |
| 配置 | `GET /api/admin/system/config/export` | `POST /api/admin/system/config/import` |
| 普通用户 | `GET /api/admin/system/users/export` | `POST /api/admin/system/users/import` |
| 配置和普通用户 | `GET /api/admin/system/data/export` | `POST /api/admin/system/data/import` |

配置导出按提供商 ID 批量读取模型关联。PostgreSQL 单次查询返回启用与停用的关联，保留各提供商原有的模型顺序。交互式下载排除管理员和审计管理员账号，保留全站汇总。用户和密钥的分项统计只保留本次可导入的对象。专用恢复备份仍可包含审计管理员。

导入时 `merge_mode=skip` 跳过已有记录。检查响应时还要读取 `stats.errors` 和各对象的新增、更新及跳过计数。合并导入分别检查 `config.stats` 和 `users.stats`。交互式导出会省略凭据，恢复外部服务前需要重新配置。

## 模型批量管理

选择器按页请求 `GET /api/admin/providers/summary?view=options` 和 `GET /api/admin/models/global?view=options`，只取 `id`、`name`、`is_active`，全局模型另有 `display_name`。需要可路由的提供商时，同时传 `status=active` 和 `has_active_endpoint=true`。提供商使用 `page/page_size`，全局模型和关联列表使用 `skip/limit`。[分页读取器](../../frontend/src/api/catalogPages.ts)在身份变化或页面数据重复时终止，避免展示混合账号结果或无限翻页。

| 接口 | 请求参数 | 成功项 |
| --- | --- | --- |
| `POST /api/admin/models/global/{id}/assign-to-providers` | `provider_ids` 和 `create_models` | `provider_id`、`global_model_id`、`provider_model_id` |
| `POST /api/admin/providers/{id}/assign-global-models` | `global_model_ids` | `global_model_id`、`global_model_name`、`provider_model_id` |
| `POST /api/admin/models/global/batch-delete` | `ids` | `success_count` 表示实际删除数量，`failed` 中保留失败的 ID 及原因 |
| `POST /api/admin/provider-models/batch-delete` | `items` 中每项传 `provider_id` 和关联记录的 `model_id` | 只删除归属匹配的提供商关联，保留全局模型。单项删除仍可用 |
| `POST /api/admin/providers/{id}/import-from-upstream` | `model_ids` 和可选的价格设置 | 逐项报告校验和导入结果。已有关联及别名复用原记录 |
| `POST /api/admin/providers/{id}/models/batch` | 逐项提供全局模型和关联配置 | 在一个事务中完成校验和创建，返回创建记录数组。无效目标使整个批次回滚 |

两个分配接口按请求顺序去重，分别返回 `success` 与 `errors`。已有别名、停用关联、同名冲突和不存在的目标会逐项返回结果。PostgreSQL 批量查找已有映射、写入新关联并返回每项结果，不再逐个读取每个提供商的前一万条模型。删除操作在同一事务中锁定目标并清理关联与模型。每批有实际变更时刷新一次路由与计费缓存。

单次分配提供商、批量删除和批量创建的上限为 100 项。跨批操作先去重，再按顺序提交。不同批次独立提交。分配对话框按目标 ID 核对结果，保留失败的选择。删除列表只移除已确认成功的项目。账号切换或请求失败后停止剩余批次。

## 请求回放预览

`POST /api/admin/usage/{id}/replay` 在当前 Rust 网关返回 `dry_run: true` 的请求方案，与远端 `main` 的行为一致。管理员打开详情后可选择目标，点击预览才生成方案。界面显示目标提供商、API 格式、URL、模型和请求体是否可用。没有产生上游请求或费用时，不显示模拟状态码或耗时。旧网关实际返回执行记录时仍可查看响应。审计管理员不能发起回放。

- 明确选择的端点和密钥必须属于目标提供商。改用其他提供商时，原有密钥标识不会自动带入。目标不存在或没有端点时返回客户端错误。
- 切换提供商、关闭弹窗或切换账号后丢弃失效的结果。服务端在预览过程中不向上游发送请求。

## 文件映射与上传

`GET /api/admin/gemini-files/mappings` 按 `page` 和 `page_size` 分页，默认每页 20 条，最大 100 条。无效页码、偏移量溢出或无效的 `include_expired` 返回 400。搜索输入停顿 250 毫秒后从第一页读取。旧请求不覆盖更新的筛选结果。

`POST /api/admin/gemini-files/upload?key_ids=...` 接收 `multipart/form-data` 的 `file`。按输入顺序去重，`batch.skipped` 包含重复项，原有 `success_count`、`fail_count` 和 `results` 保留。部分上传成功时只选中失败项，重试需要重新选择文件。上传完成后刷新统计与映射，不额外获取密钥列表。审计管理员只能读取映射和统计。

## 用户组与成员变更

`PUT /api/admin/user-groups/default` 接收 `group_id`，传 `null` 恢复系统默认组。新注册账号使用生效的默认组。设置时也会补入当前未分组、未删除且角色不是 `admin` 的账号。已有成员关系保持不变。响应中的 `default_group_id` 是最终生效的组 ID。

PostgreSQL 只读取候选用户 ID，按 ID 顺序加锁，再次排除已有成员关系后批量写入。按组替换成员和按用户替换分组也使用批量写入。默认组成员发生变化时清理一次相关缓存。

## 个人异步任务

个人页 `/dashboard/async-tasks` 读取所属账号的视频生成任务。管理页 `/admin/async-tasks` 管理系统调度任务。个人 API 均为只读，并返回 `Cache-Control: no-store`。

| GET 路径 | 行为 |
| --- | --- |
| `/api/users/me/tasks` | 按创建时间倒序，支持 `page`、`page_size`、`model`、`status`。页码从 1 开始，单页默认 20 条，上限 100 条。只投影列表需要的 10 列。多查一条判断 `has_more`，不单独统计总数 |
| `/api/users/me/tasks/{id}` | 只读取本人的任务详情。额外返回请求 ID、提示词和 `has_video`，不返回原始请求、上游配置、密钥或视频地址 |
| `/api/users/me/tasks/{id}/video` | 仅在完成且有视频时由网关按需转发视频流。个人预览不会重定向到上游地址。任务不属于当前用户、任务不存在或没有可用结果均返回 404 |

任务列表不接受调用者指定的用户范围。状态值沿用数据库的 `pending`、`submitted`、`queued`、`processing`、`completed`、`failed`、`cancelled`、`expired`、`deleted`。浏览器只在页面可见且当前页有进行中任务时定时刷新，预览按需加载。

[任务分页索引](../../crates/aether-data/adapters/postgres/migrations/20261219000000_index_personal_video_task_page.sql)按用户定位，依次按创建时间、更新时间和任务 ID 倒序排列。查询可以在取到本页和下一条记录后停止。PostgreSQL 在事务外并发建索引。升级现有库时，先用 `make db-status` 核对待执行项，再按部署流程迁移。

管理端 `GET /api/admin/video-tasks/{id}/video` 复用本次已读取的任务记录解析视频来源。任务不存在和任务存在但没有视频均返回 404，`detail` 分别是 `Video task not found` 和 `Video not available`。

## 公告状态

`GET /api/announcements/users/me/required-unread?include_count=true` 在同一次数据库查询中读取最多 20 条待确认公告和全部有效未读数。原有 `total` 表示本次返回的待确认条目数，新增的 `unread_count` 还包括无需确认的未读公告。未传参数时保持原响应。客户端在合并读取失败或旧网关缺少该字段时再请求 `/api/announcements/users/me/unread-count`。

`POST /api/announcements/read-all` 对当前账号执行批量写入。仅标记已启用且处于展示时段的公告，保留已有阅读时间。

## 管理页的可选字段

以下接口沿用管理端的访问控制。合并读取不放宽操作权限。管理端旧地址 `/admin/video-tasks` 仍跳转到 `/admin/async-tasks`。

| GET 接口 | 客户端参数 | 响应与范围 |
| --- | --- | --- |
| `/api/admin/tasks` | `include_stats=true`、`include_definitions=false` | `total` 为筛选结果数，`stats` 为全局统计。默认保留任务定义。列表只显示诊断数据是否存在，详情仍单独读取 |
| `/api/admin/tasks/{id}/events` | `include_payload=false`、`page`、`page_size` | 展开详情后按页读取。数据库不读取事件正文，返回时间、类型和消息，使用 `pagination.has_more` 翻页 |
| `/api/admin/monitoring/cache/affinities` | `active_only=true`、`include_summary=true`、`limit`、`offset`、`keyword` | 先排除已过期记录，再匹配关键词和分页。`data.meta.total` 是匹配总数，`data.stats` 和 `data.config` 描述全局状态 |
| `/api/admin/monitoring/cache/redis-keys` | `include_model_mapping=true` | 同一次扫描统计缓存分类和 `data.model_mapping`，映射命中计数键不计作模型映射 |

任务统计按状态和类型分组，列表与统计独立读取。任务正在变化时，两组数据可能有短暂差异。任务依次按创建时间、更新时间、ID 降序排列。缓存关联依次按到期时间降序、缓存键升序排列。两种分页均使用偏移量，翻页期间新增或删除记录时可刷新列表更新位置。

缓存监控读取两类关联键并分批取值，每批最多 256 条。全局总数和跨页查找仍需扫描匹配范围。普通浏览只补充当前页的用户、提供商、端点和密钥信息，模糊搜索需要先解析所有候选记录的用户与密钥名称。

按用户查询与清理使用同一套标识解析。先查 API 密钥 ID，再查用户 UUID、用户名或邮箱。已删除的密钥可能仍有关联记录，仍可按原始 ID 定位。用户 UUID 只适用于缓存管理查询，登录规则保持不变。

模型名称、用户名等路径参数按单段 URL 编码，网关仅解码一次。按模型名称删除时只删除该名称的解析键和名称键，按提供商与全局模型删除时只删除对应映射和命中计数键。名称中的斜杠、问号等字符按字面匹配。清理全部模型映射仍需扫描。

### 触发与取消任务

`POST /api/admin/tasks/{task_key}/trigger` 将 JSON 参数交给任务处理器。例如 `admin.provider.delete` 需要非空字符串 `provider_id`。参数缺失或类型错误返回 400，提供商不存在返回 404。成功排队后用响应中的 `run_id` 查询执行结果。

`POST /api/admin/tasks/{run_id}/cancel` 仅请求取消。任务仍在执行时重复提交只记一条 `cancel_requested` 事件，任务不存在返回 404，已结束返回 409。客户端应继续查询任务状态，直到任务结束。

### 清理权限

管理员可以按单条记录、提供商、模型映射或 Redis 分类清理缓存。审计管理员保留查看、搜索、翻页与刷新权限。清理确认框返回时，页面会再次核对账号和操作权限。网关独立校验每次删除请求。按提供商清理和清理全部亲和性时，客户端把网关返回的 `deleted_affinities` 映射为 `count`。

系统维护中的 `POST /api/admin/system/purge/users` 仅清理普通用户。管理员与审计管理员账号及其会话、偏好和密钥保留。清理操作会删除业务数据，验收脚本为此场景另建一个临时数据库。

## 路由分组并发修改

`PATCH /api/admin/routing/groups/{id}` 可传 `expected_version`。修改名字、说明、启用状态、默认分组、排序或提交配置都会推进版本，切换默认分组也会推进原默认组的版本。提交过期版本时返回 HTTP 409，调用方应保留用户的草稿，先核对服务器版本再决定如何合并。未传版本的旧客户端仍可保存。

## 验证入口

### 发布入口和浏览器验收

[Console CI](../../.github/workflows/console-ci.yml) 在相关推送、拉取请求和发布构建中执行。它从锁文件安装三套前端依赖，运行 ESLint、Vue 和 React 测试与类型检查，构建 `frontend/dist/`，再运行接口验收和浏览器测试。Release 与 Nightly 直接打包通过验收的目录。GitHub Pages 单独构建 `/Aether/` 子路径下的演示站点。

在本机安装 Chrome 或将 `CHROME_BIN` 指向 Chromium 的可执行文件。按下文准备网关工具链、Go、Docker 和数据库镜像，然后运行 `make verify-console-ui`。已有当前版本的网关与发布目录时，可直接运行 `python3 -I tools/verify_console_ui.py`。测试在随机本地端口启动隔离服务，用临时账号检查公共页、管理端、个人端、实验室、旧书签、刷新恢复、角色限制和退出。它不会使用开发库或日常浏览器的用户资料。

### 全部接口联合检查

执行 `make verify-console-full`。它运行静态检查、网关分派测试、网关构建、`origin/main` 与当前两套生产包的对照，以及下述核心场景、可选服务联调和外部服务模拟。本地默认用 `origin/main`，要验收云端最新提交请先同步该引用。CI 固定使用旧版 `74b7668a4`，可在本机用 `make verify-console-full CONSOLE_BASELINE=74b7668a4` 复现。此步骤会执行基线内的构建代码，仅指定受信任的提交。运行条件包含两个前端的依赖、Go、npm、Rust 和下述容器环境。

- 已有最新构建产物且只需联合 HTTP 报告时，执行 `python3 -I tools/verify_console_services.py --with-console`。同一个统计器合并三组隔离场景。缺少路径、遗漏批量结果或任意仍支持的接口没有成功响应，都会使联合检查失败。已废弃的 `connect` 必须分别验证管理员 400 和审计管理员 403。
- `gateway_tested` 统计具有 HTTP 状态断言的模板，`untested` 是没有记录的模板。`without_2xx` 只列出已请求但没有 2xx 的模板，`unobserved` 还包括未请求的模板。`baseline_2xx`、`current_2xx` 和 `gateway_2xx` 对应不同范围，不能相加。
- `gateway_binary_2xx` 统计正常构建的网关通过的模板，包括使用本地模拟上游的场景。`libtest_only_2xx` 列出只在 Rust 测试进程取得成功的模板。两者去重后的并集为 `gateway_2xx`。
- 2xx 表示本次预期响应通过断言。生成授权地址、等待确认和任务排队各自只证明该步骤。上线前仍需在目标环境核对真实授权、视频、费用、备份和升级。

### 一次运行接口验收

在仓库根目录运行 `make verify-console-api`。该目标需要下述隔离环境、Node、`frontend` 的依赖和本地 `origin/main` 引用。它会运行路径提取器测试、静态兼容检查、Rust 路由分派检查，再构建网关并执行隔离场景。

- 路由分派检查可单独运行 `cargo test --locked -p aether-gateway --lib console_api_routes_are_recognized -- --ignored --nocapture`。它与 HTTP 统计共用 [动态路径规则](../../frontend/scripts/api-paths.mjs)，展开概览、清理任务、OAuth 批量导入等子路径。标识符只匹配单段路径。对客户端显式传入请求体的模板，还会检查网关分派时是否读取并转交请求体。参数类型、字段值及业务结果另由隔离场景验证。`/_gateway/metrics` 通过隔离环境验证实际响应。
- 已有最新网关时，使用 `python3 -I tools/verify_console.py --api-coverage` 输出 JSON。只有整组通过才输出报告。`statuses` 按模板列出场景断言通过的 HTTP 状态码，`observed` 只包含有成功响应且可以唯一匹配的模板。`unobserved` 表示本次场景缺少这类结果，其中也有预期返回拒绝的接口和依赖外部服务的操作。
- `standard_errors` 核对错误类型、消息和兼容字段。`error_shapes` 记录原有的错误形态。`pagination` 检查标准分页结构，并与根对象、`data` 或元数据中的旧分页字段比对。`batches` 核对各项数量和原有成功、失败明细。统计按模板去重，未出现在清单中的接口需要结合场景判断。
- 静态调用、路由识别、HTTP 成功、页面交互和性能是不同的检查。成功请求只证明该输入和身份下的结果。统计不含查询参数、真实账号 ID、凭据和响应内容。

### 隔离环境验收

在仓库根目录运行 `make verify-console`。需要 Rust 工具链、Python 3.9+、Docker 和项目锁定的 PostgreSQL、Redis 镜像。首次运行若缺少镜像，可用 `python3 -I tools/verify_console.py --pull-images` 拉取 Compose 固定的镜像。

目标会先构建当前网关，再调用[控制台验证脚本](../../tools/verify_console.py)。脚本从临时目录启动网关，为两个数据库容器分配随机本地端口并使用内存卷。测试创建独立账号、设备和会话。退出时关闭网关并移除测试容器。无需开发账号、现有数据库连接或外部服务凭据。

- 读取检查覆盖公开页面、个人控制台，以及管理员和审计管理员的管理接口，核对状态码、响应字段和列表结构。
- 写入检查覆盖会话轮换、修改密码、模块开关、密钥、公告、用户组、钱包调整、模型与提供商配置、路由版本冲突和缓存删除。金额和上游配置只存在于测试环境。
- 业务检查覆盖服务状态发布与撤回、管理令牌、默认用户组、独立余额密钥、邀请注册奖励、返利补发与作废、任务触发与重复取消、普通用户清理、邮件模板、日报预算与密钥归属、用量追踪、端点启停、密钥池、模型批量分配、费用和路由绑定试算。
- 迁移场景在临时库验证导入导出、角色过滤、停用模型和跳过已有记录。配置场景检查未启用的 LDAP、OAuth、手动代理节点及提供商运维配置，不连接真实上游。
- 邮件配置覆盖两位管理员并发保存、验证失败后保留原值、密码脱敏和权限限制。连接检查、通知测试与邮箱验证通过本机内存 SMTP 服务完成，随后验证注册和登录。模型目录、模拟上游失败接替、运维验证、余额和签到只访问临时回环服务。安装指令只验证响应，不执行命令。文件上传使用临时文本与本机模拟服务，验证重复密钥、部分失败和映射存取。版本检查由只会返回失败的本机代理隔离。设备授权验证地址生成和等待确认状态。静态测试数据覆盖单条及批量导入、导出、任务启动和进度查询，脚本不访问真实授权页面。
- 订单场景包括测试商户的本地下单、重试复用、套餐发放与撤销、兑换码、跨页查询、到账幂等、过期、失败、线下退款结算和失败返还。验证脚本不打开支付链接。
- 分页检查覆盖 110 条缓存记录、两位用户的视频任务以及 1003 个模型和关联的跨页、空页与数量。批量写入检查重复提交、并发、部分失败和回滚。节点检查只使用临时离线记录，不执行实际升级。外部支付、真实邮箱投递和真实模型调用需要单独验收。

已有本次构建产物时，可按名称重跑单项，例如 `python3 -I tools/verify_console.py ConsoleChecks.test_routing_edits_and_concurrent_conflict`。

执行 `make verify-console-services` 单独验收[可选服务](../../tools/verify_console_services.py)。它会在临时目录运行 Go 插件测试进程、Node 设备服务和隔离网关，输出同格式的覆盖报告。插件仓库描述文件由 Go 测试进程在内存中提供，实际检查注册、重复提交和列表。需要 Go、Node、npm 及相应依赖。插件宿主的独立检查见[插件中心本地验收](../operations/provider-plugin-center.md#本地验收)。

执行 `make verify-console-external` 单独验收[依赖外部服务的流程](../../tools/verify_console_external.py)。它使用独立的 Rust 测试进程、临时 PostgreSQL 和回环执行服务。测试用替代实现只参与测试构建。

- 通过普通用户和管理员下载视频，检查归属、权限、缓存控制和响应头过滤。媒体内容由内存提供。
- 使用模拟授权响应检查授权回调、刷新、批量任务及脱敏。额度重置重复提交同一个幂等键，确认模拟服务只消费一次。
- 备份经过压缩和加密，写入内存对象存储。升级在临时目录验证校验和、解包、版本切换、回滚和历史记录。脚本只重启自己的测试进程，不运行归档中的文件。

### 复测本机接口耗时

执行 `make benchmark-console`。已构建最新网关时，可直接运行 `python3 -I tools/benchmark_console.py` 获取 JSON。脚本只使用自己启动的临时数据库、缓存和网关，不能指定生产地址。每轮检查返回内容和对象数量。计时包括回环 HTTP、响应传输和 JSON 解析，排除测试数据准备和后续校验。

- 公开健康页按 60 个对象、每页 25 个生成数据。并行请求与合并请求交替先后顺序，预热 7 次后比较 60 轮的中位数、95 分位和平均响应字节数。
- 模型分配与删除各 100 项，默认组测试有 1000 人、其中 500 人未分组，预热 1 次后测 5 轮。配置导出和合并导出检查 100 个提供商与 150 个模型关联，预热 2 次后测 11 轮。批量余额检查 100 个未配置运维的提供商，预热 3 次后测 31 轮。
- 在临时 PostgreSQL 中开启 `pg_stat_statements`，统计相关表的语句。每轮 100 项上游模型导入、目录查询、自定义关联创建的上限分别为 3、3 和 4 条。另测 100 条关联解除、密钥删除、选择器响应字节和预热后目录查询。计数排除会话和其他无关表的请求。
- 数字用于同一台机器、同一构建模式下的对照。外部模型服务、真实业务量和并发用户需要另测。建议等其他构建任务结束后再做对比。

### 复测并发和任务分页

执行 `make benchmark-console-load`，编译 release 网关并运行[并发检查](../../tools/benchmark_console_load.py)。已有最新 release 构建时可直接执行 `python3 -I tools/benchmark_console_load.py --levels 32 128 --cycles 32`。脚本只连接自己创建的回环网关、PostgreSQL 和 Redis。

- 32 个独立账号、额外 1 万条用户记录和 10 万条已完成视频任务。默认并发连接数为 1、8、32、64 和 128。超过 32 个连接时，同一账号的多个连接模拟多个标签页。
- 每个连接先预热一轮，再执行至少 32 轮，每档全体连接合计至少 128 轮。每轮读取个人资料、任务首页、余额、公告、任务第 11 页和交易记录，再保存并回读偏好。不同连接错开起点。每次都检查 HTTP 状态、字段或对象归属。
- 延迟计时从请求发出到读完响应，吞吐量包括客户端解析和校验。报告含每档吞吐量、P50、P95、P99、各操作耗时和任务 SQL 的平均执行时间。预热后清零本次临时库的 SQL 统计，核对每轮正好两次任务列表查询。在上述固定数据规模下，每次平均命中和读取的共享缓冲块数合计须低于 500，防止退回按用户读取全部任务再排序。
- 对比时保持数据规模、编译模式、机器与其他负载一致。这里测量本机短时并发，实际吞吐量还会受到网络、数据分布、实例数和外部服务限制。

### 检查打包后的调用

在仓库根目录运行 `python3 -I tools/verify_console_bundles.py`。默认基线为 `74b7668a4`，可传入本地已有的可信版本。脚本在临时目录展开旧版前端，使用已安装的 `frontend` 与 `frontend/react` 依赖运行三次 Vite 构建。构建会执行对应版本的配置。包含源码的映射文件仅写入临时目录，完成后自动清理。

检查脚本先核对 source map 内的 API 源码与指定版本，再查找映射落在调用表达式范围内的代码。基线生产包中的调用或当前客户端源码声明的模板，只要在任一当前包中缺少映射，检查就会失败。使用 `--json` 可查看 `bundles` 的三组模板及差异。`current` 是客户端源码清单，`gateway` 另包含保留的服务端入口。打包映射不能证明用户能通过页面触发全部分支。

### 接口和页面回归

在仓库根目录执行 `npm --prefix frontend run check:api-compatibility`，从本地的 `origin/main` 读取基线，与当前工作区的 `frontend/src/api` 比较。可用 `npm --prefix frontend run check:api-compatibility -- 74b7668a4` 固定版本。脚本解析 TypeScript 语法树，按 HTTP 方法和路径比对直接调用、可静态解析的同文件常量、简单返回函数和转发参数，统一模板字符串中的参数名。使用 `node frontend/scripts/check-api-compatibility.mjs --json` 查看文件来源、新增和缺失项。`retired` 是相对于所选基线移除的旧封装，`serverOnly` 是仍需验证的全部服务端兼容入口。检查范围限于 `frontend/src/api`。运行时拼接的 URL、查询参数、请求体、响应语义、页面入口和授权仍需独立测试。

- [模型批量操作测试](../../frontend/src/api/__tests__/model-batches.spec.ts)验证分批、账号切换和失败结果。[充值同步测试](../../frontend/src/features/wallet/pages/__tests__/WalletCenter.recharge.spec.ts)验证重试、跨页到账和已完成订单的处理。
- [控制台路由兼容测试](../../frontend/src/router/routes/__tests__/mainCompatibility.spec.ts)和[公开路由测试](../../frontend/src/router/routes/__tests__/public.spec.ts)覆盖原路由名、路径、角色及书签。
- [客户端会话测试](../../frontend/src/api/__tests__/sessionPolicy.spec.ts)覆盖并发刷新、重试上限和账号切换。
- [网关个人任务测试](../../apps/aether-gateway/src/tests/frontdoor/public_support/tasks.rs)使用两位用户验证数据归属、翻页和返回字段。
- [缓存页面权限测试](../../frontend/src/features/cache/pages/__tests__/CacheMonitoring.permissions.spec.ts)验证只读操作、确认期间切换账号和清理成功。
- [缓存分页与统计测试](../../apps/aether-gateway/src/api/handlers/admin/observability/monitoring/tests/cache_pages.rs)覆盖超过 100 条记录、过期、并列排序、跨页和越界。
- [管理任务页测试](../../frontend/src/features/tasks/pages/__tests__/AsyncTasks.spec.ts)与[详情测试](../../frontend/src/features/tasks/composables/__tests__/useTaskDetail.spec.ts)覆盖合并请求、回退、切换任务和清理视频预览。
- PostgreSQL 集成测试使用一次性数据库，设置 `AETHER_TEST_DATABASE_URL` 后运行 `cargo test --locked -p aether-data-adapters-postgres --lib -- --ignored --test-threads=1 live_auth_session live_group_membership live_active_key_capability live_video_task_capture live_background_task live_personal_announcement`。测试会执行迁移，请使用独立测试库。
