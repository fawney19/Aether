import { useId, useRef, type PointerEvent } from 'react'
import { motion, useMotionValue, useSpring, useTransform } from 'motion/react'
import { Check } from 'lucide-react'
import { AETHER_FULL_PATH } from '@/constants/logoPaths'
import { useTiming } from '../ui/Timing'
import { useGlide } from '../ui/Motion'
import { PlainButton } from '../ui/Controls'
import { useConsole } from '../console/store'
import '../styles/gateway-layers.css'

export type Layer = { label: string; done: boolean }
export type Layers = [Layer, Layer, Layer]
const plate =
  'M -84 -5 L -10 -40 Q 0 -45 10 -40 L 84 -5 Q 94 0 84 5 L 10 40 Q 0 45 -10 40 L -84 5 Q -94 0 -84 -5 Z'
const edge =
  'M -89 0 Q -89 3 -84 5 L -10 40 Q 0 45 10 40 L84 5 Q89 3 89 0 V7 Q89 10 84 12 L10 47 Q0 52 -10 47 L-84 12 Q-89 10 -89 7 Z'
const pins = [-68, -59, -50, -41, -32, -23]
const paths = [
  'M-205 -16 H-140 Q-129 -16 -122 -12 L-99 -2 Q-94 0 -88 0',
  'M-193 21 H-136 Q-130 21 -120 16 L-89 1',
  'M-185 0 H-89',
]

/** The SVG and the named controls share the same selection. Only the exposed
 * faces accept a pointer. Springs are measured in viewBox coordinates. */
export function GatewayLayers({
  layers,
  selected,
  onChange,
}: {
  layers: Layers
  selected: number
  onChange: (index: number) => void
}) {
  const { tr } = useConsole()
  const uid = 'gateway' + useId().replace(/[^a-zA-Z0-9]/g, '')
  const { reduce, rate } = useTiming()
  const buttons = useRef<HTMLDivElement>(null)
  const glide = useGlide()
  const cursor = useMotionValue(0)
  const spring = useSpring(cursor, { stiffness: 190, damping: 26 })
  const drift = useTransform(spring, [-1, 1], [-7, 7])
  const turn = useTransform(spring, [-1, 1], [-2, 2])
  function parallax(e: PointerEvent<SVGSVGElement>) {
    if (reduce || e.pointerType !== 'mouse') return
    const bounds = e.currentTarget.getBoundingClientRect()
    cursor.set(((e.clientX - bounds.left) * 2) / bounds.width - 1)
  }
  const url = (id: string) => 'url(#' + uid + id + ')'
  return (
    <div className="gateway-layers">
      <svg
        className="layer-object"
        viewBox="-172 -119 323 238"
        aria-hidden
        focusable="false"
        onPointerMove={parallax}
        onPointerLeave={() => cursor.set(0)}
      >
        <defs>
          <linearGradient id={uid + 'face'} x1="0" x2="1" y1="0" y2=".7">
            <stop stopColor="var(--glass-far)" />
            <stop offset=".36" stopColor="var(--glass-high)" />
            <stop offset=".68" stopColor="var(--glass-mid)" />
            <stop offset="1" stopColor="var(--glass-near)" />
          </linearGradient>
          <linearGradient id={uid + 'edge'}>
            <stop stopColor="var(--glass-rim)" />
            <stop offset=".4" stopColor="var(--glass-near)" />
            <stop offset=".48" stopColor="var(--glass-rim)" />
            <stop offset=".5" stopColor="var(--glass-high)" />
            <stop offset=".56" stopColor="var(--glass-mid)" />
            <stop offset="1" stopColor="var(--glass-rim)" />
          </linearGradient>
          <linearGradient id={uid + 'trace'}>
            <stop stopColor="var(--quiet)" stopOpacity="0" />
            <stop offset="1" stopColor="var(--quiet)" stopOpacity=".65" />
          </linearGradient>
          <linearGradient id={uid + 'enamel'} x1=".15" y1="0" x2=".85" y2="1">
            <stop stopColor="var(--metal-far)" />
            <stop offset=".48" stopColor="var(--metal-mid)" />
            <stop offset=".79" stopColor="var(--metal-near)" />
            <stop offset="1" stopColor="var(--metal-mid)" />
          </linearGradient>
          <linearGradient id={uid + 'rim'}>
            <stop stopColor="var(--metal-near)" />
            <stop offset=".28" stopColor="var(--metal-mid)" />
            <stop offset=".48" stopColor="var(--metal-far)" />
            <stop offset=".504" stopColor="var(--glass-high)" />
            <stop offset=".55" stopColor="var(--metal-mid)" />
            <stop offset="1" stopColor="var(--metal-near)" />
          </linearGradient>
          <pattern
            id={uid + 'etch'}
            width="5"
            height="5"
            patternUnits="userSpaceOnUse"
            patternTransform="rotate(-25)"
          >
            <path d="M0 0 H5" stroke="currentColor" strokeWidth=".55" opacity=".38" />
          </pattern>
        </defs>
        <g className="connection-traces" fill="none" strokeWidth=".8">
          {paths.map((d, i) => (
            <g key={i} transform={'translate(0 ' + (i - 1) * 52 + ')'}>
              <path d={d} stroke={url('trace')} />
              {i === selected && !reduce && (
                <path
                  className="layer-packet"
                  pathLength="1"
                  d={d}
                  stroke="var(--active)"
                  strokeWidth="1.6"
                />
              )}
            </g>
          ))}
        </g>
        <path
          d={plate}
          transform="translate(0 68) scale(1 .94)"
          fill="var(--ink)"
          opacity=".13"
          style={{ filter: 'blur(9px)' }}
        />
        <motion.g style={reduce ? undefined : { x: drift, rotate: turn }}>
          {[2, 1, 0].map(i => {
            const current = selected === i
            const y = (i - 1) * 49 + (i < selected ? -10 : i > selected ? 10 : -3)
            return (
              <motion.g
                key={i}
                className="layer-face"
                data-current={current || undefined}
                initial={reduce ? false : { y: (i - 1) * 19, opacity: 0 }}
                animate={{ y, opacity: 1, x: current ? -16 : 0 }}
                transition={{ ...glide, opacity: { duration: 0.25 * rate, delay: (2 - i) * 0.045 * rate } }}
                onClick={() => onChange(i)}
              >
                <title>{layers[i].label}</title>
                <path d={edge} fill={url('edge')} stroke="var(--glass-rim)" strokeWidth=".6" />
                <path d={edge} className="enamel" fill={url('rim')} />
                <path d={plate} strokeWidth="1" stroke="var(--glass-rim)" fill={url('face')} />
                <path
                  d={plate}
                  className="enamel"
                  stroke="var(--metal-near)"
                  strokeWidth=".6"
                  fill={url('enamel')}
                />
                <g stroke="currentColor" fill="none" strokeWidth=".65">
                  <path d={plate} transform="scale(.91 .9)" opacity=".44" />
                  <path d={plate} transform="scale(.845 .835)" opacity=".3" strokeDasharray="1 3" />
                  <path d="M-88 2.5 L-9 40 Q0 44 9 40 L88 2.5" stroke="#fff" opacity=".5" />
                  <path d="M-70 23 L-43 36 M47 34 L66 25" opacity=".6" />
                </g>
                {i === 0 ? (
                  <g transform="matrix(.76 .36 -.76 .36 0 -1)">
                    <path
                      d={AETHER_FULL_PATH}
                      fillRule="evenodd"
                      fill="currentColor"
                      transform="scale(.232) translate(-110 -100)"
                    />
                  </g>
                ) : (
                  <path d={plate} transform="scale(.79 .78)" fill={url('etch')} />
                )}
                {pins.map(p => (
                  <path
                    key={p}
                    d={'M' + p + ' ' + (46 + p * 0.47) + 'v2.3'}
                    stroke="currentColor"
                    opacity=".74"
                    strokeWidth="1.2"
                  />
                ))}
                <path
                  d="M27 37 L35 33"
                  stroke={layers[i].done ? 'var(--ok)' : 'currentColor'}
                  strokeWidth="2.2"
                  strokeLinecap="round"
                />
              </motion.g>
            )
          })}
        </motion.g>
        <g fill="none">
          {layers.map((_, i) => (
            <g
              key={i}
              transform={'translate(0 ' + (i - 1) * 50 + ')'}
              className="layer-wire"
              data-current={selected === i || undefined}
            >
              <circle cx="106" r="2.2" fill="currentColor" />
              <path
                d="M110 0 H151"
                stroke="currentColor"
                strokeWidth=".9"
                strokeDasharray={selected === i ? 'none' : '2 3'}
              />
            </g>
          ))}
        </g>
      </svg>
      <div
        role="group"
        className="layer-actions"
        ref={buttons}
        aria-label={tr('接入进度', 'Setup progress')}
        onKeyDown={e => {
          const delta = ['ArrowRight', 'ArrowDown'].includes(e.key)
            ? 1
            : ['ArrowLeft', 'ArrowUp'].includes(e.key)
              ? -1
              : 0
          if (!delta || !(e.target instanceof HTMLButtonElement)) return
          const keys = Array.from(buttons.current!.querySelectorAll('button'))
          const next = (keys.indexOf(e.target) + delta + keys.length) % keys.length
          e.preventDefault()
          keys[next].focus({ preventScroll: true })
          onChange(next)
        }}
      >
        {layers.map(({ label, done }, i) => (
          <PlainButton
            key={i}
            className="layer-label"
            aria-pressed={selected === i}
            aria-label={label + ' · ' + (done ? tr('已配置', 'Configured') : tr('待处理', 'Pending'))}
            onPress={() => onChange(i)}
          >
            {done ? (
              <span className="layer-checked">
                <Check size={13} />
              </span>
            ) : (
              <span className="layer-number">0{i + 1}</span>
            )}
            {label}
          </PlainButton>
        ))}
      </div>
    </div>
  )
}
