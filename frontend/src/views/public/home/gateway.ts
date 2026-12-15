export const skies = [
  { id: 'openai', method: 'Responses', name: 'OpenAI', icon: 'openai.svg', color: '#b4e9ff', cli: 'codex' },
  { id: 'claude', method: 'Messages', name: 'Claude', icon: 'claude-color.svg', color: '#ffcd9e', cli: 'claude' },
  { id: 'gemini', method: 'generateContent', name: 'Gemini', icon: 'gemini-color.svg', color: '#b5d1ff', cli: 'gemini' },
] as const

export type Family = typeof skies[number]['id']
export type CliName = typeof skies[number]['cli']

// The example API family highlighted when a visitor explores an Agent.
export const agents = [
  { id: 'codex', name: 'Codex', family: 'openai' },
  { id: 'claudecode', name: 'Claude Code', family: 'claude' },
  { id: 'pi', name: 'Pi', family: 'claude' },
  { id: 'geminicli', name: 'Gemini CLI', family: 'gemini' },
  { id: 'opencode', name: 'OpenCode', family: 'openai' },
  { id: 'cursor', name: 'Cursor', family: 'openai' },
  { id: 'antigravity', name: 'Antigravity', family: 'gemini' },
  { id: 'copilot', name: 'GitHub Copilot', family: 'openai' },
] as const satisfies readonly { id: string, name: string, family: Family }[]

export type Agent = typeof agents[number]
