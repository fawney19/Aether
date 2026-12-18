import { agents, type Agent } from '@/views/public/home/gateway'
import { agentPaths } from '@/views/public/home/agentPaths'
import { useConsole } from '../console/store'
import { motion } from 'motion/react'
import { useId } from 'react'
import { useGlide } from '../ui/Motion'
import { useTiming } from '../ui/Timing'
import { NavLink } from '../ui/Controls'

export function AgentChoices({ selected, model }: { selected?: Agent['id']; model?: string }) {
  const { tr } = useConsole()
  const id = useId()
  const glide = useGlide()
  const { reduce } = useTiming()
  return (
    <nav className="agent-strip" aria-label={tr('选择要接入的 Agent', 'Choose an agent')}>
      {agents.map(a => (
        <NavLink
          key={a.id}
          className="agent-choice"
          aria-current={selected === a.id ? 'true' : undefined}
          href={'/lab/gateway?' + new URLSearchParams({ agent: a.id, ...(model && { model }) })}
        >
          {selected === a.id && (
            <motion.span
              className="agent-selection"
              initial={false}
              layoutId={reduce ? undefined : id}
              transition={glide}
              aria-hidden
            />
          )}
          <svg width={24} height={24} viewBox="0 0 40 40" aria-hidden>
            <path fillRule="evenodd" fill="currentColor" d={agentPaths[a.id]} />
          </svg>
          {a.name}
        </NavLink>
      ))}
    </nav>
  )
}
