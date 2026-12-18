import type { ReactNode } from 'react'
import { ArrowRight } from 'lucide-react'
import { GatewayLayers, type Layers } from '../brand/GatewayLayers'
import { Change } from '../ui/Motion'
import { useConsole } from '../console/store'
import { Card } from '../shared/Structure'
import { Button } from '../ui/Controls'
import '../styles/first-connection.css'

export function ConnectionCard({
  name,
  title,
  description,
  action,
  onPress,
  checking,
  layers,
  selected,
  onChange,
  footer,
}: {
  name?: string
  title: string
  description: string
  action?: string
  onPress: () => void
  checking?: boolean
  layers?: Layers
  selected: number
  onChange: (index: number) => void
  footer?: ReactNode
}) {
  const { tr } = useConsole()
  const done = layers?.filter(layer => layer.done).length
  return (
    <Card flush>
      <div
        className="first-connection"
        data-illustrated={layers || checking ? true : undefined}
        aria-busy={checking}
      >
        <div className="connection-lead">
          <div className="connection-label">
            {name && <strong>{name}</strong>}
            {layers ? (
              <span className="setup-score">
                <span aria-hidden className="connection-segments">
                  {layers.map((layer, i) => (
                    <i key={i} data-done={layer.done} />
                  ))}
                </span>
                {done} / 3 {tr('已配置', 'configured')}
              </span>
            ) : (
              <strong>{tr('尚无请求记录', 'No request history')}</strong>
            )}
          </div>
          <Change index={selected} className="connection-details">
            <div role="status">
              <h2>{title}</h2>
              <p>{description}</p>
            </div>
          </Change>
          {checking && <span className="action connection-pending" aria-hidden />}
          {action && (
            <Button kind="primary" onPress={onPress}>
              {action}
              <ArrowRight size={15} />
            </Button>
          )}
        </div>
        {checking && (
          <div className="gateway-layers pending-layers" aria-hidden>
            <span />
          </div>
        )}
        {layers && <GatewayLayers selected={selected} layers={layers} onChange={onChange} />}
      </div>
      {footer && <div className="connection-agents">{footer}</div>}
    </Card>
  )
}
