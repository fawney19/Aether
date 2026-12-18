import { Eclipse, MoonStar, Sunrise, Sunset } from 'lucide-react'
import { useId, useState } from 'react'
import { motion, LayoutGroup } from 'motion/react'
import { themes, type Theme } from '../domain/workspace'
import { useConsole } from '../console/store'
import { PlainButton } from '../ui/Controls'
import { useTiming } from '../ui/Timing'
import { useGlide } from '../ui/Motion'
import { Sky } from './Ambient'

export const skyIcons = { horizon: Eclipse, morning: Sunrise, dusk: Sunset, night: MoonStar }
const names = { horizon: 'Panorama', morning: 'Morning', dusk: 'Dusk', night: 'Night' }

export function ScenePicker() {
  const { options, tr, change } = useConsole()
  const id = useId()
  const [preview, setPreview] = useState<Theme>()
  const { reduce } = useTiming()
  const glide = useGlide()
  const theme = (reduce ? undefined : preview) ?? options.theme
  return (
    <>
      <Sky theme={theme} />
      <LayoutGroup id={id}>
        <div
          className="sky-picker"
          role="group"
          aria-label={tr('山景时分', 'Sky')}
          onPointerLeave={() => setPreview(undefined)}
          onPointerCancel={() => setPreview(undefined)}
        >
          {themes.map(t => {
            const Icon = skyIcons[t.id]
            const label = tr(t.name, names[t.id])
            return (
              <PlainButton
                key={t.id}
                aria-label={label}
                aria-pressed={t.id === options.theme}
                data-preview={theme === t.id || undefined}
                onFocus={e => {
                  if (e.currentTarget.matches(':focus-visible') && !reduce) setPreview(t.id)
                }}
                onBlur={() => setPreview(current => (current === t.id ? undefined : current))}
                onPointerEnter={e => {
                  if (e.pointerType === 'mouse' && !reduce) setPreview(t.id)
                }}
                onPress={() => {
                  setPreview(undefined)
                  if (t.id !== options.theme) change({ ...options, theme: t.id })
                }}
              >
                {theme === t.id && (
                  <motion.span
                    className="sky-current"
                    layoutId={reduce ? undefined : 'current'}
                    transition={glide}
                    initial={false}
                    aria-hidden
                  />
                )}
                <Icon size={16} aria-hidden />
                <span className="sky-name" aria-hidden>
                  {label}
                </span>
              </PlainButton>
            )
          })}
        </div>
      </LayoutGroup>
    </>
  )
}
