# Aether 新版控制台

新版沿用项目的登录、权限、菜单配置和网关接口。React 19 与 HeroUI 负责控制台布局和已迁移的组件。原有 Vue 业务页面可以在同一个路由和会话中继续使用。公开首页保留原有的动态山景和登录入口。

## 本地启动

使用 Node.js 22.13+ 和 npm。准备好项目根目录的 `.env` 后，在仓库根目录运行 `make dev`。已有网关时用 `make dev-frontend` 或 `npm --prefix frontend run dev`。两者默认打开 5187 端口，`dev:react` 仍可用。

前端会先核对共享页面、React 和 VS Codex Web 的直接依赖，缺失或版本不匹配时按各自的锁文件执行 `npm ci`，随后同步内嵌 VS Codex。React 使用 Tailwind 4，共享 Vue 页面使用 Tailwind 3。三个目录的依赖需要分别安装。要手动准备干净的构建环境，可在仓库根目录执行以下命令。

```sh
npm --prefix frontend ci
npm --prefix frontend/react ci
npm --prefix aether-vscodex/web ci
```

- [管理控制台](http://127.0.0.1:5187/admin/dashboard) 和 [个人控制台](http://127.0.0.1:5187/dashboard) 使用现有账号登录。旧样板的 `/#/admin/dashboard` 链接会自动转换。
- 开发代理优先读取进程的 `APP_PORT`，其次读取仓库根目录的环境配置，默认使用本机 8084。客户端沿用原项目的 `VITE_API_URL` 和 `VITE_DEMO_MODE`。本地联调请确认 API 地址和演示模式设置。**连接真实网关后，保存、删除等操作会直接修改该网关的数据。**
- 模块是否可见取决于账号权限和服务端配置。个人账号在 `/dashboard/async-tasks` 查看自己的视频任务，管理端的系统任务和操作仍由管理接口授权。插件中心与 VS Codex 远程功能还依赖网关配置的配套服务。

## 核对业务数据

请让前端与网关使用同一份源码构建。管理端与个人端共享登录会话，实际可用的操作由网关授权。以下检查可使用隔离环境的测试账号完成。

| 入口 | 核对内容 |
| --- | --- |
| `/admin/dashboard` 和 `/dashboard` | 用管理员账户菜单切换全站和个人。个人统计请求使用 `scope=personal`，检查时段用量、钱包、套餐和无限额度。旧网关未确认个人范围时应提示更新 |
| `/dashboard/models` → `/lab/gateway` | 选择可用对话模型，切换 Agent 和 OpenAI、Claude、Gemini 格式。Codex、Claude Code、Gemini CLI 有对应配置示例，其他 Agent 提供连接参数。示例使用密钥占位符 |
| `/dashboard/api-keys` → `/dashboard/usage` | 查看某把密钥最近 7 天记录，链接只传密钥 ID。检查客户端、重试、转移、跳过候选筛选后的总数与翻页 |
| `/dashboard` → `/dashboard/usage` | 从今日、时段、模型进入，核对 `record_scope=dashboard`。清除统计范围后恢复同一时间段的完整个人记录 |
| `/admin/user-stats` → 账目 → 消费明细 → 使用记录 | 查看同一用户在指定时区、时段的记录和单次请求。检查审计账号只能执行已授权操作 |
| `/admin/announcements` 和 `/dashboard/announcements` | 管理端使用 `GET /api/admin/announcements` 核对已停用、未生效和过期公告。个人端使用 `GET /api/announcements/users/me` 核对可见范围与未读状态 |

### 可选服务

- [插件中心](../../docs/operations/provider-plugin-center.md)需要在网关设置 `AETHER_PROVIDER_PLUGIN_HOST` 和 `AETHER_PROVIDER_PLUGIN_TOKEN`。未配置宿主时仍可使用内置提供商。
- [VS Codex](../../aether-vscodex/README.md)需要启用 `AETHER_VSCODEX_ENABLED` 并设置 `AETHER_VSCODEX_INTERNAL_URL` 和 `AETHER_VSCODEX_INTERNAL_TOKEN`。远程服务不可用时，页面提供重试入口。服务成功返回空列表后才能开始首次配对。
- 这些设置属于网关。不要把服务令牌放进前端环境变量、页面链接或配置示例。第三方模型调用、支付和设备连接需要分别验收。

## 页面与组件

- `src/main.ts` 复用已有的 Vue Router、Pinia 和国际化实例。通过 `MainLayout.vue` 的可选注入点挂载 `src/bridge/ConsoleFrame.vue`。原版入口未注入时仍使用原布局。
- `src/console` 管理 React 侧栏、移动抽屉、外观和账户操作。`src/bridge/widgets.ts` 把既有页面的响应式数据和操作交给 React 组件，保留原有的请求、表单和弹窗。
- `src/features` 包含仪表盘摘要、按时段分析、提供商目录与对比、管理端异步任务、个人 API 密钥和 Agent 接入。提供商详情与编辑表单、模型、钱包和使用记录等业务仍复用 Vue。页面职责和数据口径见[控制台功能与数据设计](DESIGN.md)。
- `src/domain/report.ts` 统一处理报表分组、金额状态、排序和记录链接。`src/features/dashboard` 负责管理端与个人端展示。`../src/features/dashboard/utils/summary/period.ts` 负责自然日范围和链接还原。`src/bridge/reportScroll.ts` 在同一控制台内返回报告时恢复滚动位置。
- `src/features/providers` 负责展示上游配置和调度状态。提供商目录使用 `../src/features/providers/utils/providerReadiness.ts` 判断配置进度。模型、号池和独立密钥通过 `useConsolePage` 接入共用的 `SetupPrompt`，原 Vue 入口保留默认布局。
- `src/ui` 统一封装控件、反馈和动画。`src/shared` 提供表格、分页、复制、更多操作菜单、Agent 选择与空状态等通用组件。`src/styles` 统一管理样式和旧组件的主题映射。
- 登录后可访问 [皮肤](http://127.0.0.1:5187/lab/skins)、[组件](http://127.0.0.1:5187/lab/components)、[动效](http://127.0.0.1:5187/lab/motion) 和 [Agent 接入](http://127.0.0.1:5187/lab/gateway)。接入示例沿用官网配置生成逻辑，示例中的密钥为占位符。

## 复用交互与动效

- 操作按钮、分段选择和开关从 `src/ui/Controls.tsx` 引入。传入 `busy` 时按钮会保留文字占用的宽度。复制地址用 `Copy`，写入成功后才显示勾选反馈。
- 用 `<Reading value={formatted} />` 展示已经格式化的读数。它只滚动发生变化的数字位，保留货币符号、分隔符和单位。`<Change index={index}>` 适合切换说明内容，保留内部控件的焦点。
- 选中标记共用 `useGlide()`。自定义动画从 `useTiming()` 读取速率、曲线和减少动态效果偏好。CSS 可复用 `--t-press`、`--t-select`、`--t-panel`、`--t-scene` 四档时间和 `--ease`。
- 在右上角「外观」的「皮肤」中选择「天际」，即可在山景中查看今日用量。管理员还可以对照同一提供商的请求占比和失败占比。按左右方向键查看每日费用，点选图例可突出某个模型的费用变化。
- 在 `/lab/motion` 试用模拟接入卡和趋势组件，演示数据仅在页面内变化。切换动效速度或皮肤会沿用控制台的外观偏好。仪表盘直接展示统计和明细，趋势图复用已有按日统计，缺失值保持断点。

## 新增皮肤

在 `frontend` 下运行 `npm --prefix react run skin:new -- mist 雾白`。编辑生成的 `react/src/skins/catalog/mist.ts`，设置亮色和暗色、字体与间距、选中状态和动效节奏。特殊样式可放在同目录下的同名 `.css` 文件中。皮肤自动注册，山景配色可独立选择。

## 检查与构建

下列命令均从 `frontend` 运行。

| 命令 | 用途 |
| --- | --- |
| `npm run check:react` | 同步 VS Codex，运行新版测试、类型检查与生产构建 |
| `npm run build` / `npm run preview` | 生成 `frontend/dist/`，在本机 4187 预览发布产物 |
| `npm run build:with-typecheck` | 先检查两套前端类型，再执行默认构建 |
| `npm run build:react` / `npm --prefix react run preview` | 保留原有的独立输出 `frontend/react/dist/` 和预览命令 |
| `npm run type-check` | 检查原前端类型 |
| `npm run check:api-compatibility` | 与本地 `origin/main` 比对 API 方法和路径。完整的[网关路由和隔离数据库验收](../../docs/api/console-session.md#验证入口)从仓库根目录运行 |
| `npm run test:run -- --maxWorkers=4 src/` | 回归原前端功能和共享组件 |
| `npm run dev:vue` / `npm run build:vue` / `npm run preview:vue` | 在 5173 开发旧版、单独生成或预览 `frontend/dist-vue/` |

从仓库根目录执行 `make verify-console-ui` 可用 Chrome 验收发布目录、登录和页面跳转。

部署时将站点根目录指向 `frontend/dist/`。保留静态资源访问和 `/api/`、`/_gateway/`、`/v1/`、`/v1beta/`、`/health` 的网关转发，包含所需的 WebSocket 升级。只有其余前端路由回退到根目录的 `index.html`，从而支持直接刷新控制台深层链接。
