import { useI18n } from '@/i18n'
import { useOverviewI18n } from '@/composables/reporting/useOverviewI18n'

/** The dropdown and active filter summary must use the same status labels. */
export function useRecordStatusOptions() {
  const { t } = useI18n()
  const { t: text } = useOverviewI18n()
  return [
    { value: '__all__', get label() { return t('ui.allTypes') } },
    { value: 'stream', get label() { return t('ui.httpStreaming') } },
    { value: 'standard', get label() { return t('ui.httpStandard') } },
    { value: 'websocket', label: 'WebSocket (WS)' },
    { value: 'active', get label() { return t('ui.activee85e590') } },
    { value: 'failed', get label() { return t('ui.failed28384d7') } },
    { value: 'cancelled', get label() { return t('ui.canceled') } },
    { value: 'has_retry', get label() { return t('ui.retried') } },
    { value: 'has_fallback', get label() { return t('ui.failedOver') } },
    // 与"发生转移"区分：候选在调度阶段就被排除，请求从未发出（无上游报错）
    { value: 'has_skipped_candidate', get label() { return text('有候选被调度跳过', 'Candidate skipped') } },
  ]
}
