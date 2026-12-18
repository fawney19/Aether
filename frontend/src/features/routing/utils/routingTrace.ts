import type { RoutingCandidateTrace, RoutingDecisionTrace } from '@/types/routing'

export function candidateTraceLabel(candidate: RoutingCandidateTrace): string {
  const kind = candidate.candidate_kind === 'pool_group' ? '号池' : 'Provider'
  const key = candidate.key_id ? ` / ${candidate.key_id}` : ''
  return `${kind} ${candidate.provider_id}${key}`
}

export function summarizeRoutingTrace(trace: RoutingDecisionTrace): string[] {
  const lines = [
    `分组: ${trace.group_id ?? 'legacy'}`,
    `来源: ${trace.selection_source}`,
    `模型: ${trace.original_model} -> ${trace.resolved_model}`,
  ]

  if (trace.selected_rules.length > 0) {
    lines.push(`规则: ${trace.selected_rules.join(', ')}`)
  }

  lines.push(`候选: ${trace.global_candidates.length}`)
  return lines
}

export function sortCandidateTraces(candidates: readonly RoutingCandidateTrace[]): RoutingCandidateTrace[] {
  return [...candidates].sort((left, right) => {
    const leftOrder = left.selected_order ?? Number.MAX_SAFE_INTEGER
    const rightOrder = right.selected_order ?? Number.MAX_SAFE_INTEGER
    return leftOrder - rightOrder
  })
}
