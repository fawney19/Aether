import type { PaginatedResponse } from './pagination'
import apiClient from '@/api/client'

export type AsyncTaskStatus =
  | 'queued'
  | 'running'
  | 'retrying'
  | 'succeeded'
  | 'failed'
  | 'cancelled'
  | 'skipped'
  | 'pending'
  | 'submitted'
  | 'processing'
  | 'completed'

export type AsyncTaskKind = 'scheduled' | 'daemon' | 'on_demand' | 'fire_and_forget'
export type AsyncTaskType = AsyncTaskKind | 'video'

export interface AsyncTaskDefinition {
  task_key: string
  kind: AsyncTaskKind
  trigger: string
  max_attempts: number
  singleton: boolean
  persist_history: boolean
}

export interface AsyncTaskItem {
  id: string
  task_key?: string
  kind?: AsyncTaskKind
  trigger?: string
  task_type?: AsyncTaskType
  external_task_id?: string
  user_id?: string
  username?: string
  model?: string
  prompt?: string
  status: AsyncTaskStatus
  attempt?: number
  max_attempts?: number
  owner_instance?: string | null
  progress_percent: number
  progress_message: string | null
  payload?: unknown
  result?: unknown
  error_message?: string | null
  cancel_requested?: boolean
  has_payload?: boolean
  has_result?: boolean
  has_error?: boolean
  created_by?: string | null
  provider_id?: string
  provider_name?: string
  duration_seconds?: number
  resolution?: string
  aspect_ratio?: string
  video_url?: string | null
  error_code?: string | null
  poll_count?: number
  max_poll_count?: number
  created_at: string
  started_at?: string | null
  updated_at?: string | null
  finished_at?: string | null
  completed_at?: string | null
  submitted_at?: string | null
}

export interface AsyncTaskEventPage extends PaginatedResponse<null> {
  items: AsyncTaskEvent[]
  page: number
  page_size: number
}

export interface AsyncTaskEvent {
  id: string
  run_id: string
  event_type: string
  message: string
  payload?: unknown
  created_at: string
}

export interface CandidateKeyInfo {
  index: number
  provider_id: string
  provider_name: string
  endpoint_id: string
  key_id: string
  key_name: string | null
  auth_type: string
  has_billing_rule: boolean
  priority: number
  selected?: boolean
}

export interface AsyncTaskRequestMetadata {
  candidate_keys: CandidateKeyInfo[]
  selected_key_id: string
  selected_endpoint_id: string
  client_ip: string
  user_agent: string
  request_id: string
  request_headers?: Record<string, string>
  poll_raw_response?: unknown
  billing_snapshot?: unknown
}

export interface AsyncTaskDetail extends AsyncTaskItem {
  api_key_id?: string
  endpoint_id?: string
  key_id?: string
  client_api_format?: string
  provider_api_format?: string
  format_converted?: boolean
  original_request_body?: unknown
  converted_request_body?: unknown
  size?: string | null
  video_urls?: string[] | null
  thumbnail_url?: string | null
  video_size_bytes?: number | null
  video_duration_seconds?: number | null
  video_expires_at?: string | null
  stored_video_path?: string | null
  storage_provider?: string | null
  retry_count?: number
  max_retries?: number
  poll_interval_seconds?: number
  next_poll_at?: string | null
  endpoint?: {
    id: string
    base_url: string
    api_format: string
  } | null
  request_metadata?: AsyncTaskRequestMetadata | null
}

export interface AsyncTaskListResponse extends PaginatedResponse {
  items: AsyncTaskItem[]
  total: number
  page: number
  page_size: number
  pages: number
  definitions?: AsyncTaskDefinition[]
  stats?: AsyncTaskStatsResponse
}

export interface AsyncTaskStatsResponse {
  total: number
  running_count?: number
  registered_tasks?: number
  by_status: Partial<Record<AsyncTaskStatus, number>>
  by_kind?: Partial<Record<AsyncTaskKind, number>>
  by_model?: Record<string, number>
  today_count?: number
  active_users?: number
  processing_count?: number
}

export interface AsyncTaskQueryParams {
  status?: AsyncTaskStatus
  kind?: AsyncTaskKind
  task_type?: AsyncTaskType
  task_key?: string
  trigger?: string
  user_id?: string
  model?: string
  page?: number
  page_size?: number
  include_stats?: boolean
  include_definitions?: boolean
  signal?: AbortSignal
}

function normalizeStatus(status: AsyncTaskStatus): AsyncTaskStatus {
  if (status === 'processing') return 'running'
  if (status === 'submitted' || status === 'pending') return 'queued'
  if (status === 'completed') return 'succeeded'
  return status
}

// Older gateways compare boot:<name> directly against the raw URL path.
function taskSegment(id: string) {
  return encodeURIComponent(id).replace(/%3A/g, ':')
}

export const asyncTasksApi = {
  async list(params: AsyncTaskQueryParams = {}): Promise<AsyncTaskListResponse> {
    const searchParams = new URLSearchParams()
    if (params.status) searchParams.append('status', normalizeStatus(params.status))
    if (params.kind) searchParams.append('kind', params.kind)
    if (params.task_type && params.task_type !== 'video') searchParams.append('kind', params.task_type)
    if (params.task_key) searchParams.append('task_key', params.task_key)
    if (params.trigger) searchParams.append('trigger', params.trigger)
    if (params.page) searchParams.append('page', params.page.toString())
    if (params.page_size) searchParams.append('page_size', params.page_size.toString())

    if (params.include_stats) searchParams.set('include_stats', 'true')
    if (params.include_definitions === false) searchParams.set('include_definitions', 'false')

    const query = searchParams.toString()
    const url = query ? `/api/admin/tasks?${query}` : '/api/admin/tasks'
    const response = await apiClient.get<AsyncTaskListResponse>(url, { signal: params.signal })
    return response.data
  },

  async getStats(signal?: AbortSignal): Promise<AsyncTaskStatsResponse> {
    const response = await apiClient.get<AsyncTaskStatsResponse>('/api/admin/tasks/stats', { signal })
    return response.data
  },

  async getDetail(taskId: string, signal?: AbortSignal): Promise<AsyncTaskDetail> {
    const response = await apiClient.get<AsyncTaskDetail>(`/api/admin/tasks/${taskSegment(taskId)}`, { signal })
    return response.data
  },

  async getEvents(taskId: string, page = 1, signal?: AbortSignal): Promise<AsyncTaskEventPage> {
    const response = await apiClient.get<AsyncTaskEventPage>(`/api/admin/tasks/${taskSegment(taskId)}/events`, {
      params: { page, page_size: 20, include_payload: false },
      signal,
    })
    return response.data
  },

  async cancel(taskId: string): Promise<{ id: string; status: string; message: string }> {
    const response = await apiClient.post<{ id: string; status: string; message: string }>(`/api/admin/tasks/${taskSegment(taskId)}/cancel`)
    return response.data
  },

  async getVideoBlob(taskId: string, signal?: AbortSignal): Promise<Blob> {
    const response = await apiClient.get<Blob>(
      `/api/admin/video-tasks/${encodeURIComponent(taskId)}/video`,
      { responseType: 'blob', timeout: 0, signal },
    )
    return response.data
  },

  async trigger(taskKey: string, payload: Record<string, unknown> = {}): Promise<{ run_id: string; status: string }> {
    const response = await apiClient.post<{ run_id: string; status: string }>(`/api/admin/tasks/${taskSegment(taskKey)}/trigger`, payload)
    return response.data
  },
}

export default asyncTasksApi
