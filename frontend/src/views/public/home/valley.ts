import { skyLoopSeconds, type Shutter, type Weights } from './geometry'
import fragmentSource from './valley.frag.glsl?raw'
import land0 from './landscape/land0.webp'
import land1 from './landscape/land1.webp'
import land2 from './landscape/land2.webp'
import land3 from './landscape/land3.webp'
import land4 from './landscape/land4.webp'
import land5 from './landscape/land5.webp'
import land6 from './landscape/land6.webp'
import dawn from './landscape/morning.webp'
import twilight from './landscape/dusk.webp'
import fog from './landscape/fog.webp'

const sources = { L0: land0, L1: land1, L2: land2, L3: land3, L4: land4, L5: land5, L6: land6, dawn, twilight, fog }
const vertexSource = `#version 300 es
void main() {
  vec2 position = vec2((gl_VertexID << 1) & 2, gl_VertexID & 2);
  gl_Position = vec4(position * 2.0 - 1.0, 0.0, 1.0);
}`

interface Frame {
  shutter: Shutter
  hover: Weights
  sunset: number
  night: number
  x: number
  y: number
  time: number
  reduced: boolean
}

function loadLayer(url: string) {
  const image = new Image()
  image.src = url
  return image.decode().then(() => image)
}

export interface Valley {
  draw: (frame: Frame) => void
  dispose: () => void
}

// Only initialise the GPU pass after every layer is ready. The static
// landscape remains interactive while loading and without WebGL 2.
export async function createValley(canvas: HTMLCanvasElement): Promise<Valley | undefined> {
  const gl = canvas.getContext('webgl2', {
    alpha: false, depth: false, stencil: false, antialias: false, failIfMajorPerformanceCaveat: true,
  })
  if (!gl) return

  const layers = await Promise.all(Object.values(sources).map(loadLayer))
  if (!canvas.isConnected || gl.isContextLost()) return

  const program = gl.createProgram()
  if (!program) return
  const textures: WebGLTexture[] = []
  const dispose = () => {
    gl.useProgram(null)
    textures.forEach(texture => gl.deleteTexture(texture))
    gl.deleteProgram(program)
  }

  try {
    for (const [index, source] of [vertexSource, fragmentSource].entries()) {
      const shader = gl.createShader(index ? gl.FRAGMENT_SHADER : gl.VERTEX_SHADER)
      if (!shader) throw new Error('Could not create valley shader')
      gl.shaderSource(shader, source)
      gl.compileShader(shader)
      gl.attachShader(program, shader)
      gl.deleteShader(shader)
    }
    gl.linkProgram(program)
    if (!gl.getProgramParameter(program, gl.LINK_STATUS)) {
      throw new Error(gl.getProgramInfoLog(program) || 'Could not link valley shaders')
    }
    gl.useProgram(program)
    const uniform = (name: string) => gl.getUniformLocation(program, name)
    const size = uniform('size')
    const camera = uniform('camera')
    const state = uniform('state')
    const shutter = uniform('shutter')
    const hover = uniform('hover')
    Object.keys(sources).forEach((name, index) => {
      const texture = gl.createTexture()
      const image = layers[index]
      if (!texture || !image) throw new Error(`Could not load layer ${name}`)
      textures.push(texture)
      gl.activeTexture(gl.TEXTURE0 + index)
      gl.bindTexture(gl.TEXTURE_2D, texture)
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE)
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE)
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR)
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR)
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, image)
      gl.uniform1i(uniform(name), index)
    })
    if (gl.getError() !== gl.NO_ERROR) throw new Error('Could not upload landscape textures')

    return {
      dispose,
      draw(frame) {
        const { sunset, night, time, x, y, reduced } = frame
        const depth = 0.41 * sunset + 0.23 * night + frame.shutter[3] * 0.165
        gl.viewport(0, 0, canvas.width, canvas.height)
        gl.uniform3f(size, canvas.width, canvas.height, canvas.width / canvas.height)
        gl.uniform4f(camera, x, y, time / skyLoopSeconds, reduced ? 0 : depth)
        gl.uniform2f(state, sunset, night)
        gl.uniform4f(shutter, ...frame.shutter)
        gl.uniform3f(hover, ...frame.hover)
        gl.drawArrays(gl.TRIANGLES, 0, 3)
      },
    }
  } catch (error) {
    dispose()
    throw error
  }
}
