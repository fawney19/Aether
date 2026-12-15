import { AETHER_FULL_PATH, AETHER_SVG_CENTER } from '@/constants/logoPaths'
import { skies } from './gateway'
import { markFrame } from './geometry'
import vertexSource from './mark.vert.glsl?raw'
import fragmentSource from './mark.frag.glsl?raw'

const side = 448
const pixelsPerUnit = side / 320

// Starting at the antialiased edges, propagate distances in both directions.
// The sign distinguishes the ink from the openings inside each mark.
function storeContour(alpha: Uint8ClampedArray, field: Float32Array, channel: number) {
  const count = side * side
  const d = new Float32Array(count)
  for (let i = 0; i < count; i++) {
    const a = alpha[4 * i + 3]
    if (a > 0 && a < 255) {
      d[i] = Math.abs(a / 255 - 0.5)
    } else {
      const j = 4 * i + 3
      const other = 255 - a
      d[i] = alpha[j - 4] === other || alpha[j + 4] === other ||
        alpha[j - side * 4] === other || alpha[j + side * 4] === other ? 0.5 : side
    }
  }
  for (const step of [1, -1]) {
    for (let j = side + 1; j < count - side - 1; j++) {
      const i = step === 1 ? j : count - 1 - j
      const up = i - step * side
      d[i] = Math.min(d[i], Math.min(d[i - step], d[up]) + 1,
        Math.min(d[up - 1], d[up + 1]) + Math.SQRT2)
    }
  }
  for (let i = 0; i < count; i++) {
    field[i * 4 + channel] = (alpha[i * 4 + 3] > 127 ? -d[i] : d[i]) / pixelsPerUnit
  }
}

// One texture holds the four original silhouettes, including the counters
// of the OpenAI knot. No pixel data crosses the CPU/GPU boundary per frame.
async function contours() {
  const icons = await Promise.all(skies.map(async ({ icon }) => {
    const image = new Image()
    image.src = import.meta.env.BASE_URL + icon
    await image.decode()
    return image
  }))
  const raster = document.createElement('canvas')
  raster.width = raster.height = side
  const ctx = raster.getContext('2d', { willReadFrequently: true })
  if (!ctx) throw new Error('Could not prepare logo contours')
  const data = new Float32Array(side * side * 4)
  ctx.setTransform(pixelsPerUnit, 0, 0, pixelsPerUnit, side / 2, side / 2)
  ctx.save()
  ctx.translate(-AETHER_SVG_CENTER.x, -AETHER_SVG_CENTER.y)
  ctx.fill(new Path2D(AETHER_FULL_PATH), 'evenodd')
  ctx.restore()
  storeContour(ctx.getImageData(0, 0, side, side).data, data, 0)
  icons.forEach((image, i) => {
    // Gemini has padding in its 24 × 24 view box.
    const width = [200, 203, 225][i]
    ctx.clearRect(-160, -160, 320, 320)
    ctx.drawImage(image, -width / 2, -width / 2, width, width)
    storeContour(ctx.getImageData(0, 0, side, side).data, data, i + 1)
  })
  return data
}

export async function createMark(canvas: HTMLCanvasElement) {
  const gl = canvas.getContext('webgl2', {
    alpha: true, antialias: false, depth: false, stencil: false, powerPreference: 'low-power',
  })
  if (!gl) return
  const data = await contours()
  if (gl.isContextLost()) return
  const program = gl.createProgram()
  const texture = gl.createTexture()
  const dispose = () => {
    gl.useProgram(null)
    gl.deleteTexture(texture)
    gl.deleteProgram(program)
  }
  try {
    if (!program || !texture) throw new Error('Could not create logo assets')
    for (const [i, source] of [vertexSource, fragmentSource].entries()) {
      const shader = gl.createShader(i ? gl.FRAGMENT_SHADER : gl.VERTEX_SHADER)
      if (!shader) throw new Error('Could not initialise logo shader')
      gl.shaderSource(shader, source)
      gl.compileShader(shader)
      gl.attachShader(program, shader)
      gl.deleteShader(shader)
    }
    gl.linkProgram(program)
    if (!gl.getProgramParameter(program, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(program) || 'Logo shader failed')
    gl.useProgram(program)
    gl.bindTexture(gl.TEXTURE_2D, texture)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR)
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA16F, side, side, 0, gl.RGBA, gl.FLOAT, data)
    if (gl.getError() !== gl.NO_ERROR) throw new Error('Could not upload logo contours')
    const size = gl.getUniformLocation(program, 'size')
    const state = gl.getUniformLocation(program, 'state')
    const pointer = gl.getUniformLocation(program, 'pointer')
    let lastShape = -1
    let lastX = 0
    let lastY = 0
    return {
      dispose,
      resize(width: number, height: number) {
        const ratio = Math.min(Math.max(2, window.devicePixelRatio), 3, 800 / width)
        canvas.width = Math.round(width * ratio)
        canvas.height = Math.round(height * ratio)
        lastShape = -1
        gl.viewport(0, 0, canvas.width, canvas.height)
        gl.uniform2f(size, canvas.width, canvas.height)
      },
      draw(t: number, x: number, y: number) {
        const { family, progress, direction } = markFrame(t)
        // Both halves of each hold share exactly the same silhouette.
        const restingShape = progress === 0 ? 0 : progress === 1 ? family + 1 : -1
        if (restingShape >= 0 && restingShape === lastShape && lastX === x && lastY === y) return
        lastShape = restingShape
        lastX = x
        lastY = y
        gl.uniform3f(state, family, progress, direction)
        gl.uniform2f(pointer, x, y)
        gl.drawArrays(gl.TRIANGLES, 0, 3)
      },
    }
  } catch (error) {
    dispose()
    throw error
  }
}
