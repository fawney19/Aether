import { computed, reactive, type Ref } from 'vue'
import { getInstallCommand, platformPresets } from '@/config/platform-presets'
import type { CliName } from './home/gateway'

export const cliNames = { codex: 'Codex CLI', claude: 'Claude Code', gemini: 'Gemini CLI' }

// Use the current gateway as the endpoint for each configuration example.
export function useCliSetup(cli: Readonly<Ref<CliName>>, baseUrl = window.location.origin) {
  const platform = reactive<Record<CliName, string>>({
    codex: platformPresets.codex.defaultValue,
    claude: platformPresets.claude.defaultValue,
    gemini: platformPresets.gemini.defaultValue,
  })
  const command = computed(() => getInstallCommand(cli.value, platform[cli.value]))
  const claudeConfig = `{
  "env": {
    "ANTHROPIC_AUTH_TOKEN": "your-api-key",
    "ANTHROPIC_BASE_URL": "${baseUrl}"
  }
}`

  const codexConfig = `model_provider = "aether"
model = "latest-model-name"
model_reasoning_effort = "high"
network_access = "enabled"
disable_response_storage = true

[model_providers.aether]
name = "OpenAI"
base_url = "${baseUrl}/v1"
wire_api = "responses"
requires_openai_auth = true`

  const codexAuthConfig = `{
  "OPENAI_API_KEY": "your-api-key"
}`

  const geminiEnvConfig = `GOOGLE_GEMINI_BASE_URL=${baseUrl}
GEMINI_API_KEY=your-api-key
GEMINI_MODEL=latest-model-name`

  const geminiSettingsConfig = `{
  "ide": {
    "enabled": true
  },
  "security": {
    "auth": {
      "selectedType": "gemini-api-key"
    }
  }
}`

  const files = {
    codex: [
      { path: '~/.codex/config.toml', content: codexConfig, language: 'toml' },
      { path: '~/.codex/auth.json', content: codexAuthConfig, language: 'json' },
    ],
    claude: [
      { path: '~/.claude/settings.json', content: claudeConfig, language: 'json' },
    ],
    gemini: [
      { path: '~/.gemini/.env', content: geminiEnvConfig, language: 'dotenv' },
      { path: '~/.gemini/settings.json', content: geminiSettingsConfig, language: 'json' },
    ],
  }
  return { platform, command, files: computed(() => files[cli.value]) }
}
