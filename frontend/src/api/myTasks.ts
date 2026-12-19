import type { PaginatedResponse } from './pagination'
import apiClient from './client'

export const taskStatuses = [
  'pending', 'submitted', 'queued', 'processing', 'completed', 'failed', 'cancelled', 'expired', 'deleted',
] as const
export type TaskStatus = typeof taskStatuses[number]

export interface PersonalTask {
  id: string
  model: string | null
  status: TaskStatus
  progress_percent: number
  duration_seconds: number | null
  resolution: string | null
  aspect_ratio: string | null
  created_at: string | null
  updated_at: string | null
  completed_at: string | null
}

export interface PersonalTaskPage extends PaginatedResponse<null> {
  items: PersonalTask[]
  page: number
  page_size: number
  has_more: boolean
}

export async function listMyTasks(
  params: { page: number, page_size: number, status?: TaskStatus, model?: string },
  signal: AbortSignal,
): Promise<PersonalTaskPage> {
  const response = await apiClient.get<PersonalTaskPage>('/api/users/me/tasks', { params, signal })
  return response.data
}

export interface PersonalTaskDetail extends PersonalTask {
  request_id: string
  prompt: string | null
  has_video: boolean
}

function taskPath(id: string) {
  return `/api/users/me/tasks/${encodeURIComponent(id)}`
}

export async function readMyTask(id: string, signal: AbortSignal) {
  const response = await apiClient.get<PersonalTaskDetail>(taskPath(id), { signal })
  return response.data
}

export async function readMyVideo(id: string, signal: AbortSignal) {
  const response = await apiClient.get<Blob>(`${taskPath(id)}/video`, {
    signal, responseType: 'blob', timeout: 300_000,
  })
  return response.data
}
