export type Weights = [number, number, number]
export type Shutter = [left: number, right: number, tilt: number, expanded: number]
export const skyLoopSeconds = 20
export const markLoopSeconds = 36

export const clamp = (value: number) => Math.max(0, Math.min(1, value))
export const mix = (start: number, end: number, t: number) => start + (end - start) * t

// Preserve a full 2× image on high-density laptops. Keep the fragment pass
// within a 4K frame on larger screens, independently of CSS layout and zoom.
export function landscapePixelRatio(width: number, height: number, deviceRatio: number) {
  return Math.min(deviceRatio, 2, Math.sqrt((3840 * 2160) / (width * height)))
}

export function ease(value: number, from: number, to: number) {
  const t = clamp((value - from) / (to - from))
  return t * t * (3 - 2 * t)
}

// The mark travels for four seconds each way. Ease the ends of travel
// without concentrating the entire motion in the middle of the transition.
export function markFrame(cycle: number) {
  const slot = (cycle % 1) * 3
  const family = Math.floor(slot)
  const phase = slot - family
  const direction = phase < 0.5 ? 1 : -1
  const seconds = Math.min(phase, 1 - phase) * markLoopSeconds / 3
  const t = clamp((seconds - 1.2) / 4)
  const ramp = 0.24
  const edge = Math.min(t, 1 - t)
  const u = Math.min(edge / ramp, 1)
  // Integral of smoothstep. Velocity and acceleration match at each hold.
  const distance = edge < ramp ? ramp * u ** 3 * (1 - u / 2) : edge - ramp / 2
  const half = distance / (1 - ramp)
  const travel = t <= 0.5 ? half : 1 - half

  // Equal distances in the shader do not move the same amount of ink.
  // Spend more time where each silhouette changes fastest.
  const weight = travel * (1 - travel)
  const correction = [
    0.78 * (travel - 0.5),
    1.32 * (travel - 0.44) + 0.2 * Math.sin(2 * Math.PI * (travel - 0.38)),
    -0.53 + 0.15 * Math.sin(2 * Math.PI * (travel - 0.45)),
  ][family]
  return { family, progress: travel + weight * correction, direction }
}

// Give the outer labels more space on small screens, where their hit
// areas are narrower and the brand wordmarks take up most of each third.
export function openingLabels(width: number, height: number) {
  return {
    y: height < 550 ? 0.796 : width < 560 ? 0.812 : 0.83,
    spread: mix(1 / 3, 0.3, ease(width, 760, 1250)),
  }
}

export const stops = [0, 0.41, 1] as const
export type Chapter = 0 | 1 | 2

// Keep native scroll continuous, but always finish revealing the nearest
// chapter even if a short wheel or trackpad gesture stops inside a dissolve.
export function chapterAt(progress: number): Chapter {
  return progress < 0.083 ? 0 : progress < 0.61 ? 1 : 2
}

export function storyAt(progress: number, reading: number = chapterAt(progress)) {
  const chapter: Chapter = reading < 0.4 ? 0 : reading < 1.5 ? 1 : 2
  return {
    chapter,
    exit: ease(reading, 0, 0.48),
    arrive: ease(reading, 0.31, 1),
    leave: ease(reading, 1, 1.52),
    reveal: ease(reading, 1.41, 2),
    // The camera follows the gesture. Finish the pan as the text comes
    // into focus to keep the light sources clear of the current heading.
    sunset: mix(ease(progress, 0, stops[1]), ease(reading, 0, 1), 0.4),
    night: mix(ease(progress, 0.45, 1), ease(reading, 1, 2), 0.4),
  }
}

/**
 * Two oblique cuts in normalised screen space. The same coordinates drive
 * the fragment shader, the fallback images and the native hit areas.
 * A full panorama pushes both unused edges outside the viewport.
 */
export function getShutter(
  exit: number, narrow: boolean, time: number, mouseX: number,
  hover: Weights, selection: Weights
): Shutter {
  const tilt = narrow ? 0.045 : 0.058
  const drift = mouseX * (narrow ? 0.006 : 0.01)
  const widen = narrow ? 0.025 : 0.038
  const [left, middle, right] = hover
  const halfWidth = (narrow ? 1 / 6 : 0.18) + 0.0025 * Math.sin(2 * Math.PI * time / skyLoopSeconds)
  const l = 0.5 - halfWidth - drift + widen * (left - middle * 0.5 - right * 0.18)
  const r = 0.5 + halfWidth - drift + widen * (left * 0.18 + middle * 0.5 - right)

  const opening = 1 - exit
  const full = opening * (selection[0] + selection[1] + selection[2])
  const pad = 0.105
  const edge = (cut: number, weight: number) =>
    (1 - full) * cut + (1 + 2 * pad) * weight * opening - pad * full
  return [edge(l, selection[0]), edge(r, selection[0] + selection[1]), tilt, full]
}

export function sliceClip([left, right, tilt]: Shutter, index: number) {
  const edges = [-0.2, left, right, 1.2]
  const a = edges[index] ?? 0
  const b = edges[index + 1] ?? 1
  const half = tilt * 0.5
  return `polygon(${(a + half) * 100}% 0, ${(b + half) * 100}% 0, ${(b - half) * 100}% 100%, ${(a - half) * 100}% 100%)`
}

export function labelBounds([left, right, tilt]: Shutter, index: number, y: number) {
  const shift = (y - 0.5) * tilt
  const edges = [0, clamp(left - shift), clamp(right - shift), 1]
  const a = edges[index] ?? 0
  const b = edges[index + 1] ?? 1
  return { center: (a + b) / 2, width: b - a }
}
