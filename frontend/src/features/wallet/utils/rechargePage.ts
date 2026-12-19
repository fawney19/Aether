import { walletApi, type PaymentOrder } from '@/api/wallet'
import { runTasksWithConcurrency } from '@/utils/concurrency'
import { log } from '@/utils/logger'

const MAX_TRACKED_ORDERS = 32
const TRACKABLE = /^[A-Za-z0-9_-]{1,64}$/

export function isAwaitingCredit(order: PaymentOrder): boolean {
  return order.status === 'paid'
    || (order.status === 'pending'
      && (!order.expires_at || new Date(order.expires_at).getTime() > Date.now()))
}

export async function readRechargePage(
  limit: number,
  offset: number,
  pendingOrders: ReadonlyMap<string, PaymentOrder>,
  isCurrent: () => boolean,
) {
  const pending = [...pendingOrders.values()].filter(isAwaitingCredit)
  const selected = pending.filter(order => TRACKABLE.test(order.id)).slice(0, MAX_TRACKED_ORDERS)
  const response = await walletApi.listRechargeOrders({
    limit, offset,
    ...(selected.length && { track_ids: selected.map(order => order.id).join(',') }),
  })
  if (!isCurrent()) return
  const { tracked_statuses: statuses, ...page } = response
  const visible = new Set(page.items.map(order => order.id))
  const updates = [...page.items]
  const missing: string[] = []
  if (statuses) {
    for (const order of selected) {
      if (visible.has(order.id)) continue
      const status = statuses[order.id]
      if (typeof status !== 'string') {
        missing.push(order.id)
        continue
      }
      updates.push({ ...order, status, gateway_response: status === 'pending' ? order.gateway_response : null })
    }
  }

  // Older gateways ignore track_ids. Keep their detail requests bounded and
  // stop queued work when the user leaves the page or starts a newer request.
  const fallback = pending.filter(order =>
    !visible.has(order.id) && (!statuses || !TRACKABLE.test(order.id))
  )
  if (fallback.length) {
    await runTasksWithConcurrency(fallback.map(order => async () => {
      if (!isCurrent()) return
      try {
        updates.push((await walletApi.getRechargeOrder(order.id)).order)
      } catch (error) {
        log.error('加载待到账订单失败:', error)
      }
    }), 4)
  }
  if (isCurrent()) return { page, updates, missing }
}
