import { useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type ReactNode } from 'react'
import { useTiming, timing } from './Timing'
import { numberParts } from './numberParts'

// Both shared selection indicators and moving layers retain their velocity
// when the user changes direction before the last transition has finished.
export function useGlide() {
  const { rate, reduce } = useTiming()
  return reduce
    ? { duration: 0 }
    : { type: 'spring' as const, stiffness: 465 / (rate * rate), damping: 41 / rate, mass: 1 }
}

export function useConfirmation(value: string, ms = 1450) {
  const [done, setDone] = useState(false)
  const timer = useRef<number | undefined>(undefined)
  useEffect(() => {
    setDone(false)
    return () => window.clearTimeout(timer.current)
  }, [value])
  return [
    done,
    () => {
      window.clearTimeout(timer.current)
      setDone(true)
      timer.current = window.setTimeout(() => setDone(false), ms)
    },
  ] as const
}

/** A change of content must not reset focus, remount inputs, or delay a click. */
export function Change({
  index,
  children,
  className,
}: {
  index: number
  children: ReactNode
  className?: string
}) {
  const node = useRef<HTMLDivElement>(null)
  const last = useRef(index)
  const { reduce, rate, ease } = useTiming()
  useLayoutEffect(() => {
    const delta = index - last.current
    last.current = index
    if (!delta || reduce || !node.current?.animate) return
    const run = node.current.animate(
      [
        { opacity: 0.3, transform: 'translateY(' + Math.sign(delta) * 7 + 'px)' },
        { opacity: 1, transform: 'none' },
      ],
      { duration: timing.panel * rate, easing: 'cubic-bezier(' + ease.join(',') + ')' },
    )
    return () => run.cancel()
  }, [index, reduce, rate, ease])
  return (
    <div ref={node} className={className}>
      {children}
    </div>
  )
}

function Wheel({ text, place }: { text: string; place: number }) {
  const cell = useRef<HTMLSpanElement>(null)
  const last = useRef(text)
  const { reduce, rate, ease } = useTiming()
  useLayoutEffect(() => {
    const node = cell.current
    const before = last.current
    last.current = text
    if (reduce || !node?.animate || before === text) return
    const from = Number(text) > Number(before) ? 1 : -1
    node.dataset.previous = before
    node.style.setProperty('--from', String(from))
    const run = node.animate(
      [{ transform: 'translateY(' + from * 100 + '%)' }, { transform: 'translateY(0%)' }],
      {
        duration: (timing.panel + Math.min(4, Math.abs(place)) * 24) * rate,
        easing: 'cubic-bezier(' + ease.join(',') + ')',
      },
    )
    const clear = () => {
      delete node.dataset.previous
    }
    run.onfinish = clear
    return () => {
      run.cancel()
      clear()
    }
  }, [text, reduce, rate, ease, place])
  return (
    <span className="digit-window">
      <span ref={cell}>{text}</span>
    </span>
  )
}

export function Reading({ value }: { value: number | string }) {
  const text = String(value)
  if (!/\d/.test(text)) return <>{text}</>
  return (
    <span className="reading" style={{ '--reading-chars': text.length } as CSSProperties}>
      <span className="reading-value">{text}</span>
      <span aria-hidden>
        {numberParts(text).map(part =>
          part.place === null ? (
            <span key={part.id}>{part.text}</span>
          ) : (
            <Wheel key={part.id} text={part.text} place={part.place} />
          ),
        )}
      </span>
    </span>
  )
}
