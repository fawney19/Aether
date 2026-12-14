# Aether 提供商插件宿主

本目录是 Aether 主仓库中的独立 Go 模块。宿主负责安装、验签、启停与切换插件，网关和管理员页面由 Aether 提供。参见[网关接入与验收](../../docs/operations/provider-plugin-center.md)和[官方目录投稿指南](../catalog/README.md)。

在 Aether 根目录执行 `cd plugins/runtime`，再运行本文的宿主构建与部署命令。执行 `go test -race ./...` 可单独验证宿主、打包工具和内置测试用例。

作者在自己的公开 GitHub 仓库发布原生插件。要进入 Aether 公共目录，向 AE 主仓库的 `plugins/catalog/<插件 ID>.toml` 提交插件信息、仓库地址和签名公钥。维护者审核合并到 `main` 后，各实例的「03 系统 → 插件中心 → 发现」即可搜索并安装适配的平台版本。管理员也能在「添加 → 添加自定义仓库」填写自己的仓库；再次添加相同地址可刷新作者介绍，原有插件 ID 和签名公钥必须一致。宿主独立运行，已激活的插件作为常驻进程处理请求。

## 从 GitHub Release 发布

1. 作者可在自己仓库的默认分支根目录提供 `aether-plugin.toml`，供用户自定义安装；向官方目录投稿时，把同一份文件以 `<id>.toml` 的名称提交到 AE。宿主也兼容先前的自定义仓库描述文件 `aether-plugin.json`。下方 TOML 示例中的仓库地址和公钥应替换为真实值。
2. 为目标宿主编译并按下方 v1 规范签名打包。插件可以用 Go、Rust 等能生成目标平台可执行文件的语言编写。
3. 创建标签为 `v1.0.0` 的 GitHub Release，把文件作为 Release 资产上传。例如 `codex-linux-amd64.zip` 和 `codex-darwin-arm64.zip`，每份包内清单的版本都是 `1.0.0`。发布新版时创建新的标签和发行包。
4. 官方投稿按 AE 主仓库中的 [投稿指南](https://github.com/fawney19/Aether/tree/main/plugins/catalog) 发起 PR。收录后，用户可以直接从「发现」安装。自用插件在「添加 → 添加自定义仓库」填写作者仓库地址即可。安装后在「我的」激活所需版本，保留的旧版本也可以再次激活。

官方目录按来源审核，宿主按版本安装。同一仓库后续发布正式版本时，只要继续使用已登记的签名密钥并提供匹配宿主平台的发行包，用户刷新后就能看到新版。安装新版后，调用仍交给当前激活的版本，直至管理员切换。

```toml
id = "codex"
kind = "provider"
provider_type = "codex"
name = "Codex"
repository = "https://github.com/your-account/codex"
description = "转发 Codex Responses 请求"
introduction = """
支持普通响应和 SSE 事件。
激活后在「提供商管理 → 新增提供商 → 提供商类型 → 已安装插件」中选择 Codex。
"""
formats = ["openai:responses"]
public_key = "<用作者的 Ed25519 原始 32 字节公钥的标准 Base64 替换>"
```

## 插件接入协议 v1

提供商插件在仓库描述和发行包的签名清单中声明相同的 `kind = "provider"` 和 `provider_type`。`formats` 在目录中可省略，每个平台的签名清单均需声明真实支持的格式。新版本可以添加或删除原生协议，AE 在激活时检查已有绑定。`provider_type = "custom"` 使用通用配置，`"codex"` 使用 Codex 账号配置且要求原生支持 `openai:responses`。此字段与插件 ID 独立。AE 在「提供商类型 → 已安装插件」显示插件名称、作者及当前激活版本。已安装版本的接入方式取自验签后的清单。

旧版本省略 `provider_type` 时，宿主对 ID 为 `codex` 且支持 `openai:responses` 的插件推断为 `codex`，其余推断为 `custom`。宿主的版本和目录接口在推断结果旁返回 `provider_type_inferred: true`，便于 AE 保留已有供应商绑定。

**账号和能力。** 新版签名清单建议附上 `"auth":{"profile":"api_key"}`（Codex 使用 `codex_oauth`）及 `"capabilities":{"stream":true,"websocket":false,"model_discovery":false,"quota_query":false}`。声明时账号类型须匹配，v1 仅支持普通 HTTP 和 SSE。旧版可省略这两个字段。

**版本详情。** 发布 ZIP 时一并上传 `<id>-<os>-<arch>.manifest.json`，例如 `codex-linux-amd64.manifest.json`。内容为 `{"manifest":"清单原始字节的标准 Base64","signature":"Ed25519 签名的标准 Base64"}`。管理员在详情中选择一个版本时，宿主按登记公钥验证并显示这个版本的能力和介绍。安装时宿主还会校验外部清单与 ZIP 内部清单完全一致。原有仅发布 ZIP 的版本可继续安装，在安装时验证能力。仓库简介用于发现页，官方收录代表来源经过审核，验签结果按版本单独显示。

**运行接口。** 每个平台提供一个能在目标宿主上直接执行的程序。宿主启动它时传入一个已监听的 TCP 套接字，文件描述符为 3，环境变量 `AETHER_PLUGIN_LISTEN_FD=3`。插件在这个套接字上提供 HTTP 服务。

| 接口 | 约定 |
| --- | --- |
| `GET /healthz` | 就绪时返回 HTTP 200，宿主检查成功才切入流量。 |
| `POST /v1/proxy/{format}` | 按声明的原生协议接收请求，返回相应的 HTTP 状态、响应头、JSON 或 SSE 流。可声明 `openai:chat`、`openai:responses`、`claude:messages`、`gemini:generate_content` 中的一种或多种。 |

**发行包。** 每个目标平台提供一个 ZIP，根目录恰好包含三个普通文件。

| 文件 | 内容 |
| --- | --- |
| `plugin` | 编译好的插件可执行文件，最大 256 MiB。 |
| `manifest.json` | JSON 字段包括 `api_version`（数字 1）、`id`、`version`、`os`、`arch`、`formats`（非空且无重复）和 `sha256`（可执行文件 SHA-256 的 64 位十六进制字符串）。可选字段为 `name`、`description`、`introduction`、`author`。`description` 用于列表摘要，`introduction` 用于详情弹窗，接受最多 16 KiB UTF-8 多行纯文本。系统和架构取宿主报告的值，例如 `linux/amd64`、`darwin/arm64`。 |
| `manifest.sig` | 对 `manifest.json` 的原始文件字节做 Ed25519 签名，将签名按标准 Base64 编码为文本。仓库与宿主都用配置的公钥校验。 |

**可选的自建仓库。** 使用自建仓库时，持有发布令牌的人用 `PUT /v1/packages/{id}/{version}/{os}/{arch}` 把 ZIP 作为请求体上传。路径中的四个值须与签名清单一致。插件 ID 需匹配 `^[a-z][a-z0-9-]{0,63}$`，版本匹配 `^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$`。首次发布成功返回 201，同一发行包重传返回 204，同一版本和平台下的内容冲突返回 409。宿主按自身平台从目录发现发行包。以 Codex 的 Linux x86-64 发行包为例，普通 HTTP 客户端即可发布：

```sh
curl --fail --upload-file codex.zip \
  -H "Authorization: Bearer $AETHER_PLUGIN_REGISTRY_PUBLISH_TOKEN" \
  -H "Content-Type: application/zip" \
  "$REGISTRY_URL/v1/packages/codex/1.0.0/linux/amd64"
```

使用自建仓库接入第三方作者时，运营者在仓库和宿主的 `AETHER_PLUGIN_TRUST_FILE` 中登记插件 ID 及作者的公钥，例如 `{"my-relay":"作者原始 32 字节公钥的 Base64"}`。使用 Compose 时须将该文件挂载到两项服务并设置变量。进程启动时读取配置，未单独登记的 ID 使用运营者的默认公钥。作者可以交付已签名的包，由运营者代为上传。

## 启动服务

使用 GitHub Release 时，只需要部署宿主。首次生成宿主令牌并保存到部署的密钥存储，Aether 与宿主共用此令牌。将以下仓库 URL 配置持久化为空字符串，可只从已收录的 GitHub 仓库发现插件。

```sh
export AETHER_PROVIDER_PLUGIN_TOKEN="$(openssl rand -hex 32)"
export AETHER_PLUGIN_REGISTRY_URL=''
docker compose up -d --build provider-plugin-host
```

同时使用自建仓库时，执行下面的命令启用两个服务。把运营者的默认 Ed25519 公钥以原始 32 字节的 Base64 形式保存到 `release-public-key.b64`，私钥留在签名机器上。以下令牌在首次部署时生成。

```sh
unset AETHER_PLUGIN_REGISTRY_URL
export AETHER_PLUGIN_PUBLIC_KEY="$(cat release-public-key.b64)"
export AETHER_PLUGIN_REGISTRY_PUBLISH_TOKEN="$(openssl rand -hex 32)"
export AETHER_PROVIDER_PLUGIN_TOKEN="$(openssl rand -hex 32)"
docker compose up -d --build
```

保存以上配置到部署的密钥存储，以供重启或升级复用。之后再次运行时使用原公钥及私钥。Compose 默认将宿主 API 发布在 `http://127.0.0.1:8788`，插件仓库发布在 `http://127.0.0.1:8789`。Aether 使用相同的 `AETHER_PROVIDER_PLUGIN_TOKEN` 访问宿主。

也可以独立构建两个服务：

```sh
go build -o bin/provider-plugin-host ./host
go build -o bin/plugin-registry ./cmd/plugin-registry
```

运行 `plugin-registry` 需指定可写的 `AETHER_PLUGIN_REGISTRY_DIR`、公钥、发布令牌及监听地址 `AETHER_PLUGIN_REGISTRY_LISTEN`。宿主读取 `AETHER_PLUGIN_REGISTRY_URL`、`AETHER_PLUGIN_STATE`、公钥、内部令牌及 `AETHER_PLUGIN_LISTEN`。独立运行时可分别绑定 `127.0.0.1:8789` 和 `127.0.0.1:8788`。各服务可以分机部署，通过公网分发时启用 HTTPS。

## 可选的作者工具

`plugin-bundle` 提供模板、签名和上传的便捷命令。选择此工具的作者可以在本工程用 `go build -o bin/plugin-bundle ./cmd/plugin-bundle` 构建并加入 PATH，再在自己的项目路径执行：

```sh
plugin-bundle init -dir my-relay -id my-relay -name "My Relay" \
  -description "通过自己的上游服务接入 OpenAI Chat" -author "My Team" -formats openai:chat -provider-type custom
plugin-bundle keygen "$HOME/my-relay.seed"
```

生成物包含 `go.mod`、`main.go` 和 `plugin.json`。编辑 `plugin.json` 中的 `description` 写列表摘要、用 `introduction` 写详情介绍，构建时两者都会写入签名清单。模板仅依赖 Go 标准库，编辑上游地址和协议逻辑即可独立构建。

```sh
plugin-bundle build -dir my-relay -os linux -arch amd64 \
  -key "$HOME/my-relay.seed" -out my-relay.zip
plugin-bundle publish -registry http://127.0.0.1:8789 -bundle my-relay.zip
```

`publish` 从环境读取 `AETHER_PLUGIN_REGISTRY_PUBLISH_TOKEN`。目标架构按宿主选择。同一插件 ID、版本和平台的已发布内容不可替换。发布更新时先修改 `plugin.json` 中的版本号。对于其他语言实现，用 `build -bin PATH` 打包已为目标平台编译的可执行文件。

Codex 和 Gemini 分别在 `aether-plugin-codex` 和 `aether-plugin-gemini` 仓库独立构建与发布。它们共享运行协议和发行包格式。

## 管理和请求边界

建议一个逻辑 AE 集群对应一个宿主。由 AE 负责绑定检查、展示影响范围以及协调激活和卸载。直接使用宿主 API 时，调用方自行安排这些检查。宿主的默认转发路径跟随请求取消和超时，不额外设置首个响应头的两分钟上限。处理流式请求时应允许 HTTP/1.1 全双工，及时刷新事件并原样传递结束事件。宿主响应头 `X-Aether-Plugin-Version` 记录实际处理请求的版本。

目录和已安装列表支持 `?summary=true&limit=100&offset=0`，每页最多 100 个版本，按版本计数后再聚合为插件。摘要省略长介绍，响应中的 `total` 用于决定是否继续翻页。不传分页参数时保留旧接口。

## 安装和调用

在 Aether 的「03 系统 → 插件中心」打开默认的「发现」页，搜索插件并安装，再到「我的」选择已安装的版本并激活。也可以激活保留的旧版本进行回退。新版启动失败时旧版继续服务，切换后的旧进程等待在途请求结束，最长十分钟。

独立部署时，可以直接通过宿主 API 管理插件。以下请求都使用 `X-Aether-Plugin-Token` 请求头，POST 请求体使用 JSON。

| 操作 | 宿主接口 | 请求体示例 |
| --- | --- | --- |
| 查看适用本机平台的发行包 | `GET /v1/catalog` | |
| 查看本机已安装版本 | `GET /v1/plugins` | |
| 获取激活版本的运行能力 | `GET /v1/plugins/codex/capabilities` | 可传 `?version=1.0.0` 查询指定的已安装版本 |
| 读取已安装版本详情 | `GET /v1/plugins/codex/versions/1.0.0` | |
| 读取待安装版本详情 | `GET /v1/plugins/codex/versions/1.0.0?source=official` | 也支持 `github` 和 `registry` |
| 查看已收录的 GitHub 仓库 | `GET /v1/repositories` | |
| 在当前宿主添加自定义 GitHub 仓库 | `POST /v1/repositories` | `{"url":"https://github.com/OWNER/REPO"}` |
| 从 AE 官方目录安装指定版本 | `POST /v1/plugins/install` | `{"id":"codex","version":"1.0.0","source":"official"}` |
| 从自定义 GitHub 仓库安装指定版本 | `POST /v1/plugins/install` | `{"id":"codex","version":"1.0.0","source":"github"}` |
| 从自建仓库安装指定版本 | `POST /v1/plugins/install` | `{"id":"codex","version":"1.0.0","source":"registry"}` |
| 激活已安装版本 | `POST /v1/plugins/codex/activate` | `{"version":"1.0.0"}` |
| 卸载本机上的单个版本 | `DELETE /v1/plugins/codex/versions/1.0.0` | |
| 卸载本机上的全部版本 | `DELETE /v1/plugins/codex` | |

调用已激活的 Codex 插件时，宿主令牌和调用方持有的上游凭据分别放在对应的请求头中。

```sh
curl -N http://127.0.0.1:8788/v1/plugins/codex/proxy/openai:responses \
  -H "X-Aether-Plugin-Token: $AETHER_PROVIDER_PLUGIN_TOKEN" \
  -H "Authorization: Bearer $CODEX_ACCESS_TOKEN" \
  -H "Content-Type: application/json" \
  --data-binary @responses-request.json
```

宿主监听的插件可执行程序接受文件描述符 3 上的 HTTP 连接，提供 `GET /healthz`（状态 200）与 `POST /v1/proxy/{format}`。四种已支持格式为 `openai:chat`、`openai:responses`、`claude:messages` 和 `gemini:generate_content`。Gemini 另外传入映射后的 `model`、`action` 和流式请求的 `alt=sse`。插件按原生协议返回状态码、响应头和 JSON 或 SSE；调用方可自行转换协议。OAuth 和账号选择由调用方负责。签名插件以宿主的系统身份运行，当前信任模型适用于受信任作者。

## 验证

```sh
go test -race ./...
go vet ./...
```
