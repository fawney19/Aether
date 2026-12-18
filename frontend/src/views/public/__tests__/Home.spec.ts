import { describe, expect, it } from 'vitest'
import { ref } from 'vue'
import { cliNames, useCliSetup } from '../homeConfig'
import { agents, skies, type CliName } from '../home/gateway'
import { getShutter, labelBounds, landscapePixelRatio, openingLabels, stops, storyAt, type Weights } from '../home/geometry'

describe('home navigation', () => {
  it('associates each Agent with one of the three configuration guides', () => {
    const guides = new Map(skies.map(sky => [sky.id, sky.method]))
    expect([...guides.values()]).toEqual(['Responses', 'Messages', 'generateContent'])
    expect(agents.map(agent => guides.get(agent.family))).toEqual([
      'Responses', 'Messages', 'Messages', 'generateContent',
      'Responses', 'Responses', 'generateContent', 'Responses',
    ])
  })

  it('shows a single readable chapter at each navigation stop', () => {
    expect(storyAt(stops[0])).toMatchObject({ chapter: 0, exit: 0, arrive: 0, reveal: 0, sunset: 0, night: 0 })
    expect(storyAt(stops[1])).toMatchObject({ chapter: 1, exit: 1, arrive: 1, leave: 0, reveal: 0, sunset: 1, night: 0 })
    expect(storyAt(stops[2])).toMatchObject({ chapter: 2, exit: 1, leave: 1, reveal: 1, sunset: 1, night: 1 })
  })

  it('lets the camera keep moving while the copy is at rest', () => {
    const approaching = storyAt(0.32)
    expect(approaching.arrive).toBe(1)
    expect(approaching.sunset).toBeGreaterThan(0)
    expect(approaching.sunset).toBeLessThan(1)
    const departing = storyAt(0.88)
    expect(departing.reveal).toBe(1)
    expect(departing.night).toBeGreaterThan(0)
    expect(departing.night).toBeLessThan(1)
  })
})

describe('home setup examples', () => {
  const origin = 'https://gateway.example:8443'

  it('uses the selected account model with one endpoint and placeholder credentials', () => {
    const model = 'team/agent-"B"\nnot-a-setting'
    const cli = ref<CliName>('codex')
    const { files } = useCliSetup(cli, origin + '/proxy/', model)
    expect(files.value[0].content).toContain('base_url = "' + origin + '/proxy/v1"')
    expect(files.value[0].content.split('\n')[1]).toBe('model = ' + JSON.stringify(model))
    expect(JSON.parse(files.value[1].content)).toEqual({ OPENAI_API_KEY: 'your-api-key' })
    cli.value = 'claude'
    expect(JSON.parse(files.value[0].content).env).toEqual({
      ANTHROPIC_MODEL: model, ANTHROPIC_BASE_URL: origin + '/proxy', ANTHROPIC_AUTH_TOKEN: 'your-api-key',
    })
    cli.value = 'gemini'
    expect(files.value[0].content.split('\n')).toEqual([
      'GOOGLE_GEMINI_BASE_URL=' + origin + '/proxy',
      'GEMINI_API_KEY=your-api-key',
      'GEMINI_MODEL=' + JSON.stringify(model),
    ])
  })

  it('uses the selected sky for the install command and every file', () => {
    const cli = ref<CliName>(skies[0].cli)
    const { files, command, platform } = useCliSetup(cli, origin)
    expect(cliNames[cli.value]).toBe('Codex CLI')
    expect(command.value).toContain('@openai/codex')
    expect(files.value.map(file => file.path)).toEqual(['~/.codex/config.toml', '~/.codex/auth.json'])
    expect(files.value[0].content).toContain(`base_url = "${origin}/v1"`)
    expect(files.value[0].content).toContain('wire_api = "responses"')
    expect(JSON.parse(files.value[1].content)).toEqual({ OPENAI_API_KEY: 'your-api-key' })

    cli.value = skies[1].cli
    expect(cliNames[cli.value]).toBe('Claude Code')
    expect(files.value.map(file => file.path)).toEqual(['~/.claude/settings.json'])
    expect(JSON.parse(files.value[0].content).env).toEqual({
      ANTHROPIC_BASE_URL: origin,
      ANTHROPIC_AUTH_TOKEN: 'your-api-key',
    })
    platform.claude = 'windows'
    expect(command.value).toContain('install.ps1')

    cli.value = skies[2].cli
    expect(cliNames[cli.value]).toBe('Gemini CLI')
    expect(command.value).toContain('@google/gemini-cli')
    expect(files.value.map(file => file.path)).toEqual(['~/.gemini/.env', '~/.gemini/settings.json'])
    expect(files.value[0].content.split('\n')).toEqual([
      `GOOGLE_GEMINI_BASE_URL=${origin}`,
      'GEMINI_API_KEY=your-api-key',
      'GEMINI_MODEL=latest-model-name',
    ])
    expect(JSON.parse(files.value[1].content).security.auth.selectedType).toBe('gemini-api-key')

    cli.value = skies[1].cli
    expect(command.value).toContain('install.ps1')
  })
})

describe('home landscape geometry', () => {
  const idle: Weights = [0, 0, 0]
  it.each([
    [1440, 900, 2, 2],
    [1920, 1080, 2, 2],
    [390, 844, 3, 2],
    [2560, 1440, 1, 1],
    [3840, 2160, 2, 1],
  ])('sizes the landscape for %d × %d at %dx', (width, height, density, expected) => {
    expect(landscapePixelRatio(width, height, density)).toBeCloseTo(expected)
  })

  it.each([[320, 568], [568, 320], [768, 1024], [1024, 768], [1440, 900], [2548, 1292]])(
    'keeps each label inside its own hit area at %d × %d', (width, height) => {
      const { spread, y } = openingLabels(width, height)
      for (const hovered of [-1, 0, 1, 2]) {
        const hover: Weights = [0, 0, 0]
        if (hovered >= 0) hover[hovered] = 1
        for (const mouseX of [-1, 1]) {
          const cuts = getShutter(0, width < 560, 5, mouseX, hover, idle)
          for (const i of [0, 1, 2]) {
            const bounds = labelBounds(cuts, i, y)
            const centre = 0.5 + (i - 1) * spread
            const margin = bounds.width / 2 - Math.abs(centre - bounds.center)
            expect(margin * width).toBeGreaterThan(Math.min(0.1 * width, 60))
          }
        }
      }
    }
  )

  it.each([false, true])('keeps all three labels visible at rest, narrow=%s', narrow => {
    const cuts = getShutter(0, narrow, 3, 0, idle, idle)
    const { y } = openingLabels(narrow ? 390 : 1440, 850)
    const widths = skies.map((_, i) => labelBounds(cuts, i, y).width)
    expect(Math.min(...widths)).toBeGreaterThan(0.26)
    expect(widths.reduce((a, b) => a + b)).toBeCloseTo(1)
  })

  it.each([false, true])('balances the cuts around the title during hover, narrow=%s', narrow => {
    for (const time of [0, 4, 12]) {
      const centre = getShutter(0, narrow, time, 0, idle, idle)
      const left = getShutter(0, narrow, time, 1, [1, 0, 0], idle)
      const right = getShutter(0, narrow, time, -1, [0, 0, 1], idle)
      expect(centre[0] + centre[1]).toBeCloseTo(1)
      expect(left[0]).toBeCloseTo(1 - right[1])
      expect(left[1]).toBeCloseTo(1 - right[0])
    }
  })

  it.each([0, 1, 2])('opens sky %i edge to edge and restores the triptych on scroll', index => {
    const selected: Weights = [0, 0, 0]
    selected[index] = 1
    const cutsAt = (scroll: number) => getShutter(storyAt(scroll).exit, false, 1, 1, idle, selected)
    for (const y of [0, 0.5, 1]) {
      expect(labelBounds(cutsAt(0), index, y).width).toBe(1)
      for (const i of [0, 1, 2]) expect(labelBounds(cutsAt(0.41), i, y).width).toBeGreaterThan(0.24)
      expect(cutsAt(1)).toEqual(cutsAt(0.41))
    }
  })
})
