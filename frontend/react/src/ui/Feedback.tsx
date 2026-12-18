import { useId, useRef, type ReactNode, type RefObject } from 'react'
import { Modal, Drawer, Toast, toast } from '@heroui/react'
import { CircleCheck, Info, X } from 'lucide-react'
import { Button } from './Controls'
import { useMedia } from './Timing'

type Notice = { message: string; undo?: () => void; neutral?: boolean }
function notify({ message, undo, neutral }: Notice) {
  const key = toast(message, {
    timeout: undo ? 6000 : 3600,
    indicator: neutral ? <Info size={18} /> : <CircleCheck className="okay" size={18} />,
    actionProps: undo
      ? {
          children: '撤销',
          onPress: () => {
            toast.close(key)
            undo()
          },
        }
      : undefined,
  })
}
export const useNotify = () => notify
export function Feedback({ children }: { children: ReactNode }) {
  return (
    <>
      {children}
      <Toast.Provider placement="bottom" maxVisibleToasts={2} />
    </>
  )
}

interface PanelProps {
  open: boolean
  onChange: (open: boolean) => void
  title: ReactNode
  description: string
  children: ReactNode
  modal?: boolean
  focusBack?: RefObject<HTMLElement | null>
}
export function Panel({ open, onChange, title, description, children, modal, focusBack }: PanelProps) {
  const phone = useMedia('(max-width: 600px)')
  const note = useId()
  const { Backdrop, Dialog, Heading } = modal ? Modal : Drawer
  const dialogRef = useRef<HTMLDivElement | null>(null)
  const body = (
    <Dialog aria-describedby={note} className={modal ? 'panel panel-center' : 'panel panel-sheet'}>
      <div
        className="panel-header"
        ref={node => {
          const previous = dialogRef.current
          dialogRef.current = node
          if (!node && previous && focusBack?.current) {
            const target = focusBack.current
            requestAnimationFrame(() => {
              if (!dialogRef.current && target.isConnected && document.activeElement === document.body)
                target.focus({ preventScroll: true })
            })
          }
        }}
      >
        <Heading>{title}</Heading>
        <Button kind="icon" aria-label="关闭" onPress={() => onChange(false)}>
          <X size={19} />
        </Button>
      </div>
      <p className="panel-note" id={note}>
        {description}
      </p>
      {children}
    </Dialog>
  )
  return (
    <Backdrop isOpen={open} onOpenChange={onChange} className="overlay" isDismissable>
      {modal ? (
        <Modal.Container placement="center" className="sheet-container">
          {body}
        </Modal.Container>
      ) : (
        <Drawer.Content placement={phone ? 'bottom' : 'right'} className="sheet-container">
          {body}
        </Drawer.Content>
      )}
    </Backdrop>
  )
}
export { Drawer }
