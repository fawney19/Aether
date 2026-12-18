import { useId, type ReactNode } from 'react'
import { clsx } from 'clsx'
import {
  Button as HeroButton,
  type ButtonProps as HeroButtonProps,
  Input,
  TextArea,
  Chip,
  Card as HeroCard,
  Select as HeroSelect,
  ListBox,
  Spinner,
  Switch as HeroSwitch,
  ToggleButton,
  ToggleButtonGroup,
  Tooltip,
  Popover,
} from '@heroui/react'
import { Check, ChevronDown } from 'lucide-react'
import { motion, LayoutGroup } from 'motion/react'
import { useGlide } from './Motion'
import { useTiming } from './Timing'

export { Input, TextArea, HeroCard, Chip, ToggleButton, ToggleButtonGroup }
export { Link as NavLink } from 'react-aria-components'

type PlainProps = Omit<HeroButtonProps, 'className' | 'children' | 'onClick' | 'onPress'> & {
  className?: string
  disabled?: boolean
  onPress?: (e: { target: HTMLButtonElement }) => void
  children: ReactNode
}

function press(handler: PlainProps['onPress']): HeroButtonProps['onPress'] {
  return handler
    ? event => {
        if (event.target instanceof HTMLButtonElement) handler({ target: event.target })
      }
    : undefined
}
// An unframed button keeps the same press handling for custom controls such as table headers.
export function PlainButton({ disabled, className, onPress, type = 'button', ...props }: PlainProps) {
  return (
    <HeroButton
      type={type}
      onPress={press(onPress)}
      isDisabled={disabled}
      variant="ghost"
      className={clsx('unframed', className)}
      {...props}
    />
  )
}

type ButtonProps = PlainProps & { kind?: 'primary' | 'secondary' | 'text' | 'icon'; busy?: boolean }
export function Button({
  kind = 'secondary',
  type = 'button',
  busy = false,
  children,
  className,
  disabled,
  onPress,
  ...props
}: ButtonProps) {
  return (
    <HeroButton
      type={type}
      variant={kind === 'text' || kind === 'icon' ? 'ghost' : kind === 'primary' ? 'primary' : 'outline'}
      isIconOnly={kind === 'icon'}
      className={clsx('action', kind, className)}
      isPending={busy}
      onPress={press(onPress)}
      aria-busy={busy || undefined}
      isDisabled={disabled}
      {...props}
    >
      {busy && (
        <span className="action-busy" aria-hidden>
          <Spinner size="sm" color="current" />
        </span>
      )}
      <span className="action-content">{children}</span>
    </HeroButton>
  )
}

export function Hint({
  text,
  children,
  placement,
}: {
  text: string
  children: ReactNode
  placement?: 'right' | 'top' | 'bottom'
}) {
  return (
    <Tooltip delay={400} closeDelay={60}>
      {children}
      <Tooltip.Content className="hint" placement={placement} offset={7} containerPadding={10}>
        {text}
      </Tooltip.Content>
    </Tooltip>
  )
}

type FlyoutProps = {
  label: string
  children: ReactNode
  trigger: ReactNode
  className?: string
  triggerClass?: string
  open?: boolean
  onChange?: (value: boolean) => void
  placement?: 'bottom start' | 'bottom end' | 'top start' | 'top' | 'right' | 'bottom'
  current?: boolean
  nonModal?: boolean
}
export function Flyout({
  label,
  children,
  trigger,
  className,
  triggerClass = 'tools-icon',
  open,
  onChange,
  placement = 'bottom end',
  current,
  nonModal,
}: FlyoutProps) {
  return (
    <Popover isOpen={open} onOpenChange={onChange}>
      <PlainButton className={triggerClass} aria-label={label} data-current={current || undefined}>
        {trigger}
      </PlainButton>
      <Popover.Content
        isNonModal={nonModal}
        className={clsx('tool-pop', className)}
        offset={9}
        placement={placement}
        containerPadding={10}
      >
        <Popover.Dialog className="flyout-inner" aria-label={label}>
          {children}
        </Popover.Dialog>
      </Popover.Content>
    </Popover>
  )
}

type Choice<T extends string> = { id: T; label: ReactNode; name?: string; disabled?: boolean }
interface Options<T extends string> {
  label: string
  options: readonly Choice<T>[]
  value: T
  onChange: (value: T) => void
  className?: string
  disabled?: boolean
  vertical?: boolean
}
export function Segments<T extends string>({
  label,
  options,
  value,
  onChange,
  className,
  disabled,
  vertical,
}: Options<T>) {
  const id = useId()
  const { reduce } = useTiming()
  const glide = useGlide()
  return (
    <LayoutGroup id={id}>
      <ToggleButtonGroup
        isDetached
        orientation={vertical ? 'vertical' : 'horizontal'}
        selectionMode="single"
        disallowEmptySelection
        selectedKeys={[value]}
        onSelectionChange={keys => {
          const next = options.find(option => keys.has(option.id))
          if (next && next.id !== value) onChange(next.id)
        }}
        aria-label={label}
        className={clsx('segments', className)}
        isDisabled={disabled}
      >
        {options.map(item => (
          <ToggleButton
            key={item.id}
            id={item.id}
            className="segment"
            aria-label={item.name}
            isDisabled={disabled || item.disabled}
          >
            {value === item.id && (
              <motion.span
                aria-hidden
                className="segment-indicator"
                layoutId={reduce ? undefined : 'active'}
                transition={glide}
                initial={false}
              />
            )}
            <span className="segment-text">{item.label}</span>
          </ToggleButton>
        ))}
      </ToggleButtonGroup>
    </LayoutGroup>
  )
}

export function Switch({
  label,
  checked,
  onChange,
  disabled = false,
  children,
  className,
  after = false,
}: {
  label: string
  checked: boolean
  onChange: (value: boolean) => void
  disabled?: boolean
  children?: ReactNode
  className?: string
  after?: boolean
}) {
  return (
    <HeroSwitch
      isSelected={checked}
      isDisabled={disabled}
      onChange={onChange}
      aria-label={label}
      className={className}
    >
      <HeroSwitch.Content className={clsx('switch-target', children && (after ? 'between' : 'check-label'))}>
        {after && children}
        <HeroSwitch.Control>
          <HeroSwitch.Thumb className="switch-thumb" />
        </HeroSwitch.Control>
        {!after && children}
      </HeroSwitch.Content>
    </HeroSwitch>
  )
}

export function Select<T extends string>({
  label,
  options,
  value,
  onChange,
  className,
  disabled,
}: Options<T>) {
  return (
    <HeroSelect
      className={clsx('select-field', className)}
      value={value || null}
      isDisabled={disabled}
      onChange={next => {
        const choice = options.find(o => o.id === next)
        if (choice) onChange(choice.id)
      }}
      aria-label={label}
      placeholder={label}
    >
      <HeroSelect.Trigger className="select-chosen">
        <HeroSelect.Value>
          {({ defaultChildren }) => options.find(o => o.id === value)?.label ?? defaultChildren}
        </HeroSelect.Value>
        <HeroSelect.Indicator>
          <ChevronDown size={16} aria-hidden />
        </HeroSelect.Indicator>
      </HeroSelect.Trigger>
      <HeroSelect.Popover placement="bottom start" offset={6} containerPadding={12} className="popup">
        <ListBox className="options-list">
          {options.map(o => (
            <ListBox.Item
              key={o.id}
              id={o.id}
              textValue={o.name ?? (typeof o.label === 'string' ? o.label : o.id)}
              isDisabled={o.disabled}
              className="option"
            >
              {({ isSelected }) => (
                <>
                  <span>{o.label}</span>
                  {isSelected && <Check size={16} aria-hidden />}
                </>
              )}
            </ListBox.Item>
          ))}
        </ListBox>
      </HeroSelect.Popover>
    </HeroSelect>
  )
}
