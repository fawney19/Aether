import { useState, type CSSProperties } from 'react'
import { Check, Monitor, Moon, Palette, Sun } from 'lucide-react'
import { skyIcons } from '../brand/ScenePicker'
import { defaults, layouts, themes, type Preferences } from '../domain/workspace'
import { skins, resolveSkin } from '../skins/registry'
import { useConsole } from './store'
import {
  Button,
  Flyout,
  PlainButton,
  NavLink,
  Segments,
  Switch,
  ToggleButton,
  ToggleButtonGroup,
} from '../ui/Controls'
import { useTiming } from '../ui/Timing'
import type { Skin } from '../skins/types'
import mountain from '@/views/public/home/landscape/poster-horizon.webp'

function SkinSample({ skin, selected }: { skin: Skin; selected: boolean }) {
  const [base, surface, accent] = skin.sample
  const showScene = skin.preview ? skin.preview === 'scene' : skin.header === 'panorama'
  return (
    <span
      className="skin-sample"
      aria-hidden
      style={
        {
          '--sample-base': base,
          '--sample-surface': surface,
          '--sample-accent': accent,
          '--sample-round': skin.header === 'flat' ? '1px' : '4px',
          backgroundImage: showScene ? 'url(' + mountain + ')' : undefined,
        } as CSSProperties
      }
    >
      {!showScene && (
        <>
          <i />
          <i />
          <i />
        </>
      )}
      {selected && <Check size={15} />}
    </span>
  )
}

export function AppearanceBody() {
  const { options, change, lang, tr } = useConsole()
  const { system, reduce } = useTiming()
  const update = (next: Partial<Preferences>) => change({ ...options, ...next })
  const modes = [
    {
      id: 'light',
      label: (
        <>
          <Sun size={14} />
          {tr('浅色', 'Light')}
        </>
      ),
    },
    {
      id: 'dark',
      label: (
        <>
          <Moon size={14} />
          {tr('深色', 'Dark')}
        </>
      ),
    },
    {
      id: 'system',
      label: (
        <>
          <Monitor size={14} />
          {tr('自动', 'Auto')}
        </>
      ),
    },
  ] as const
  const spacing = [
    { id: 'comfortable', label: tr('舒适', 'Roomy') },
    { id: 'compact', label: tr('紧凑', 'Compact') },
  ] as const
  const scenes = themes.map(t => {
    const Glyph = skyIcons[t.id]
    return {
      id: t.id,
      name: tr(t.name, t.id),
      label: (
        <>
          <Glyph size={13} />
          {tr(
            t.name,
            t.id === 'horizon' ? 'All' : t.id === 'morning' ? 'AM' : t.id === 'night' ? 'Night' : 'PM',
          )}
        </>
      ),
    }
  })
  return (
    <div className="appearance-body">
      <div className="between">
        <h2>{tr('外观', 'Appearance')}</h2>
        <PlainButton
          className="minor-link"
          type="button"
          onPress={() => change({ ...defaults, skin: resolveSkin(defaults.skin).id })}
        >
          {tr('恢复默认', 'Reset')}
        </PlainButton>
      </div>
      <div className="field">
        <span>{tr('导航布局', 'Navigation layout')}</span>
        <ToggleButtonGroup
          className="layout-picker"
          aria-label={tr('导航布局', 'Navigation layout')}
          selectionMode="single"
          disallowEmptySelection
          isDetached
          selectedKeys={[options.layout]}
          onSelectionChange={keys => {
            const next = layouts.find(item => keys.has(item.id))
            if (next) update({ layout: next.id })
          }}
        >
          {layouts.map(({ id, zh, en }) => (
            <ToggleButton className="layout-style" id={id} key={id} aria-label={tr(zh, en)}>
              <span className="layout-thumbnail" data-layout-sample={id} aria-hidden>
                <i />
                <i />
                <i />
                <i />
              </span>
              <span>{tr(zh, en)}</span>
            </ToggleButton>
          ))}
        </ToggleButtonGroup>
      </div>
      <div className="field">
        <span>{tr('皮肤', 'Skin')}</span>
        <div className="skin-picker" role="group" aria-label={tr('皮肤', 'Skin')}>
          {skins.map(s => (
            <PlainButton
              key={s.id}
              aria-description={lang === 'zh' ? s.subtitle : s.id}
              aria-pressed={s.id === options.skin}
              type="button"
              onPress={() => update({ skin: s.id })}
            >
              <SkinSample skin={s} selected={options.skin === s.id} />
              {tr(s.title, s.id[0].toUpperCase() + s.id.slice(1))}
            </PlainButton>
          ))}
        </div>
      </div>
      <div className="field">
        <span>{tr('明暗模式', 'Mode')}</span>
        <Segments
          value={options.mode}
          onChange={mode => update({ mode })}
          label={tr('明暗模式', 'Mode')}
          options={modes}
        />
      </div>
      {resolveSkin(options.skin).header === 'panorama' && (
        <div className="field">
          <span>{tr('山景时分', 'Sky')}</span>
          <Segments
            value={options.theme}
            label={tr('山景时分', 'Sky')}
            options={scenes}
            onChange={theme => update({ theme })}
          />
        </div>
      )}
      <div className="field">
        <span>{tr('布局密度', 'Density')}</span>
        <Segments
          value={options.density}
          onChange={density => update({ density })}
          label={tr('布局密度', 'Density')}
          options={spacing}
        />
      </div>
      <Switch
        after
        className="reduce-motion-switch"
        label={tr('减少动态效果', 'Reduce motion')}
        disabled={system}
        checked={reduce}
        onChange={reduced => update({ reduced })}
      >
        {tr('减少动态效果', 'Reduce motion')}
      </Switch>
    </div>
  )
}
export function Appearance() {
  const [open, setOpen] = useState(false)
  const { tr } = useConsole()
  return (
    <Flyout
      label={tr('外观', 'Appearance')}
      open={open}
      onChange={setOpen}
      triggerClass="tools-icon appearance-control"
      className="appearance-pop"
      trigger={
        <>
          <Palette size={17} />
          <span>{tr('外观', 'Appearance')}</span>
        </>
      }
    >
      <AppearanceBody />
      <NavLink className="minor-link lab-entry" href="/lab/skins" onPress={() => setOpen(false)}>
        {tr('皮肤、组件与动效', 'Skins, components and motion')}
      </NavLink>
    </Flyout>
  )
}
export function LocaleToggle() {
  const { lang, setLang } = useConsole()
  return (
    <Button
      kind="icon"
      className="lang-icon"
      aria-label={lang === 'zh' ? '语言' : 'Language'}
      onPress={() => setLang(lang === 'zh' ? 'en' : 'zh')}
    >
      <span>{lang === 'zh' ? '文' : 'EN'}</span>
    </Button>
  )
}
