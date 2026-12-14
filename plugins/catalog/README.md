# 向 Aether 官方插件目录投稿

## 第一次发布

1. 在自己的公开 GitHub 仓库根目录填写 `aether-plugin.toml`，然后发布一个正式 Release，附上支持平台的签名 ZIP。例如，标签 `v1.0.0` 对应包内版本 `1.0.0`，Linux amd64 的资产名为 `my-relay-linux-amd64.zip`。[插件描述模板](../plugin.example.toml)
2. 想让大家在 AE「发现 → 官方目录」搜到插件，把同一份 TOML 作为 `plugins/catalog/<插件 ID>.toml` 提交到 AE 主仓库，PR 附上 Release 链接。CI 自动检查 TOML，维护者审核来源并合并后即可收录。如果只在自己的 AE 使用，直接在「插件中心 → 添加 → 添加自定义仓库」填入仓库地址即可。

## 以后发新版

在原仓库用同一密钥签名，发一个新 Release 即可。例如从 `v1.0.0` 更新到 `v1.0.1`，只在插件仓库操作。管理员在 AE 刷新目录、安装新版，需要切换流量时再激活。只有官方收录信息有变动时，才需要更新 AE 中的 TOML。

## 插件描述

| TOML 字段 | 含义 |
| --- | --- |
| `id` | 与文件名、Release 资产前缀和签名清单中的插件 ID 一致，使用小写英文字母开头，可含数字和连字符，最长 64 字符。 |
| `kind` | 填 `provider`，声明插件为 AE 的「提供商类型」下拉框贡献一个选项。 |
| `provider_type` | AE 使用的提供商配置。通用插件填 `custom`，复用 Codex 账号配置的插件填 `codex`，后者的版本清单要求 `formats` 包含 `openai:responses`。 |
| `repository` | 公开发行仓库的完整地址，形如 `https://github.com/owner/repo`。 |
| `public_key` | 用于验证 `manifest.sig` 的 Ed25519 公钥，取原始 32 字节的标准 Base64 编码。 |
| `formats` | 目录可省略。每个版本的签名清单须列出至少一种原生协议，可选 `openai:chat`、`openai:responses`、`claude:messages` 和 `gemini:generate_content`。 |
| `name`、`description`、`author` | 可选的展示名称、简介和作者。 |
| `introduction` | 可选的详细介绍。使用 TOML 多行字符串填写用途、支持的功能或配置步骤。弹窗按纯文本显示并保留换行，最多 16 KiB（UTF-8）。 |
| `auth.profile`、`capabilities` | 可选的 v1 接入声明。通用配置用 `api_key`，Codex 配置用 `codex_oauth`。详见下文。 |

## 每个版本如何描述能力

目录 TOML 提供稳定身份和展示信息。版本清单 `manifest.json` 写入对应的 `id`、`kind`、`provider_type`，以及该版本真实支持的 `formats`。旧版 TOML 中的 `formats` 可保留，新增原生格式无需重新投稿。变更仓库、公钥或提供商配置类型时重新提交 PR 供维护者审核。

建议将下列字段写入通用插件的版本清单。v1 只接收普通 HTTP 和 SSE，其他操作请保留为 false。旧包可以省略账号和能力声明。省略 `provider_type` 时，宿主对支持 `openai:responses` 的 `codex` 推断为 Codex，其余按通用配置读取。

```json
{
  "kind": "provider",
  "provider_type": "custom",
  "formats": ["openai:responses"],
  "auth": {"profile": "api_key"},
  "capabilities": {"stream": true, "websocket": false, "model_discovery": false, "quota_query": false}
}
```

每个平台的 ZIP 内含 `plugin`、`manifest.json` 和 `manifest.sig`。建议一起上传同名的 `my-relay-linux-amd64.manifest.json`，以便管理员安装前即可看到该版本已验签的介绍和能力。文件中 `manifest` 为原始清单字节的标准 Base64，`signature` 为签名的标准 Base64。安装时宿主校验 ZIP 中的清单、签名、程序摘要以及与外部清单的一致性。仅上传 ZIP 的旧版本仍能安装，具体能力在安装验签后确定。

## 官方认证的范围

「官方收录来源」表示 Aether 维护者审核过插件身份、发行仓库和签名公钥。作者使用原密钥发布新版本时，管理员刷新目录即可发现对应平台的资产。详情中的验签状态针对所选版本，已收录的来源也可能有尚未验签的版本。安装和激活各需管理员操作。请只安装可信作者的原生程序。

自定义仓库的作者更新展示信息后，管理员可在自己的 AE 再次添加同一地址刷新介绍。
