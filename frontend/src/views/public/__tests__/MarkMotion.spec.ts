import { describe, expect, it } from 'vitest'
import { skies } from '../home/gateway'
import { markFrame, markLoopSeconds } from '../home/geometry'

const sample = (seconds: number) => markFrame(seconds / markLoopSeconds)

describe('home logo motion', () => {
  it('passes through Aether between every pair of providers, including the loop seam', () => {
    const order = [0, 6, 12, 18, 24, 30, 36].map(time => {
      const { progress, family } = sample(time)
      return progress === 0 ? 'Aether' : skies[family].id
    })
    expect(order).toEqual(['Aether', 'openai', 'Aether', 'claude', 'Aether', 'gemini', 'Aether'])
    expect(sample(markLoopSeconds)).toEqual(sample(0))
  })

  it.each([0, 12, 24])('eases into and out of each four-second morph at %is', offset => {
    const at = (s: number) => sample(offset + s)
    expect(at(1.19).progress).toBe(0)
    expect(at(1.21).progress).toBeGreaterThan(0)
    expect(at(1.21).progress).toBeLessThan(0.00001)
    expect(at(3.2).direction).toBe(1)
    expect(at(5.19).progress).toBeLessThan(1)
    expect(at(5.21).progress).toBe(1)
    expect(at(6.79).progress).toBe(1)
    expect(at(6.81).progress).toBeLessThan(1)
    expect(at(8.8).direction).toBe(-1)
    expect(at(8.8).progress).toBeCloseTo(at(3.2).progress, 8)
    expect(at(10.81).progress).toBe(0)

    let previous = 0
    for (let frame = 1; frame <= 6 * 60; frame++) {
      const { progress } = at(frame / 60)
      expect(progress).toBeGreaterThanOrEqual(previous)
      expect(progress).toBeLessThanOrEqual(1)
      expect(progress - previous).toBeLessThan(0.01)
      expect(at(12 - frame / 60).progress).toBeCloseTo(progress, 8)
      previous = progress
    }
  })
})
