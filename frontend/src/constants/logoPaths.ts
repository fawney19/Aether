// Two contours of the single-arc mark in public/aether.svg.
export const AETHER_SVG_VIEWBOX = '0 0 220 200'
export const AETHER_SVG_CENTER = { x: 110, y: 100 }
export const AETHER_LINE_PATHS = [
  'M0 200 C2.58517 113 59.22564 0 99 0 C99 8.78674 98.51278 16.36843 97.65272 22.92757 C96.79265 29.48671 95.56174 35.02062 94.07849 39.7531 C92.59524 44.48558 90.86454 48.418 88.9536 51.83376 C87.04266 55.24952 84.94907 58.15603 82.6586 60.82112 C80.36812 63.48622 77.87362 65.90879 75.16752 68.28415 C72.46141 70.6595 69.54311 72.98292 66.46957 75.43468 C63.39602 77.88644 60.16734 80.46681 56.90289 83.37687 C53.63845 86.28692 50.33945 89.53132 47.18436 93.29142 A82 82 0 0 0 30.43575 126.1624 C28 135.93167 28 143.59676 28 153.66509 V200 Z',
  'M50 200 V151.60861 C50 144.24153 50 138.63293 51.78226 131.48469 A60 60 0 0 1 64.03733 107.43274 C66.34594 104.68146 68.84437 102.20408 71.54229 99.79905 C74.24021 97.39401 77.13882 95.06597 80.1887 92.63309 C83.23859 90.2002 86.43984 87.66273 89.68061 84.81805 C92.92139 81.97337 96.20109 78.81674 99.34333 75.16057 C102.48558 71.50439 105.48323 67.34756 108.15324 62.57497 C110.82326 57.80239 113.16322 52.42148 115.07155 46.33271 C116.97989 40.24395 118.46146 33.44869 119.46599 25.78783 C120.47052 18.12698 121 9.59784 121 0 C160.42081 0 182.58517 111 220 200 H198 C190.1196 200 171.34591 200 156.93996 166.70438 C151.13773 153.29402 148.15665 139.3652 145.47606 132.38202 A38 38 0 0 0 73.12876 136.80697 C72 141.33419 72 144.8863 72 149.55212 V200 Z',
]
export const AETHER_FULL_PATH = AETHER_LINE_PATHS.join(' ')

export const AETHER_GOLDEN_RATIO = 1.618033988749895

export interface AetherOrderedLine {
  order: number
  sourceIndex: number
  path: string
  progress: number
  centerBias: number
  delayMultiplier: number
}

export const AETHER_DEFAULT_LINE_ORDER = Object.freeze(
  AETHER_LINE_PATHS.map((_, index) => index)
)

const clamp01 = (value: number): number => Math.min(1, Math.max(0, value))

const smoothstep = (value: number): number => {
  const t = clamp01(value)
  return t * t * (3 - 2 * t)
}

export const getAetherAestheticProgress = (
  order: number,
  total = AETHER_LINE_PATHS.length
): number => {
  if (total <= 1) return 1
  const base = order / (total - 1)
  const eased = smoothstep(base)
  return (eased + base / AETHER_GOLDEN_RATIO) / (1 + 1 / AETHER_GOLDEN_RATIO)
}

export const getAetherLineDelayMultiplier = (
  order: number,
  total = AETHER_LINE_PATHS.length
): number => {
  const progress = getAetherAestheticProgress(order, total)
  const centerBias = 1 - Math.abs(progress * 2 - 1)
  return 0.86 + centerBias * 0.22
}

export const buildAetherOrderedLines = (
  order = AETHER_DEFAULT_LINE_ORDER,
  paths = AETHER_LINE_PATHS
): ReadonlyArray<AetherOrderedLine> =>
  Object.freeze(
    order.map((sourceIndex, orderIndex) => {
      const progress = getAetherAestheticProgress(orderIndex, order.length)
      const centerBias = 1 - Math.abs(progress * 2 - 1)

      return Object.freeze({
        order: orderIndex,
        sourceIndex,
        path: paths[sourceIndex],
        progress,
        centerBias,
        delayMultiplier: getAetherLineDelayMultiplier(orderIndex, order.length)
      })
    })
  )

export const AETHER_ORDERED_LINES = buildAetherOrderedLines()

export const getAetherOrderedPaths = (): string[] =>
  AETHER_ORDERED_LINES.map((line) => line.path)
