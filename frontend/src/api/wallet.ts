import type { PaginatedResponse } from './pagination'
import apiClient from './client'

export interface WalletSummary {
  id: string
  // balance = 钱包可用余额（充值余额 + 赠款余额），不包含套餐每日额度
  balance: number
  recharge_balance: number
  gift_balance: number
  refundable_balance: number
  currency: string
  status: string
  limit_mode?: 'finite' | 'unlimited'
  unlimited?: boolean
  total_recharged: number
  total_consumed: number
  total_refunded: number
  total_adjusted: number
  updated_at: string
}

export interface WalletDailyQuotaSummary {
  has_active: boolean
  total_usd: number
  used_usd: number
  remaining_usd: number
  allow_wallet_overage: boolean
}

export interface WalletBalanceResponse {
  wallet: WalletSummary | null
  unlimited: boolean
  limit_mode: 'finite' | 'unlimited'
  // balance = 钱包可用余额（充值余额 + 赠款余额），不包含套餐每日额度
  balance: number | null
  recharge_balance?: number | null
  gift_balance?: number | null
  refundable_balance?: number | null
  wallet_balance?: number | null
  package_balance?: number | null
  total_available_balance?: number | null
  daily_quota?: WalletDailyQuotaSummary | null
  deduction_order?: string[]
  currency: string
  pending_refund_count?: number
}

export interface WalletTransaction {
  id: string
  category: string
  reason_code: string
  amount: number
  // 总可用余额（充值+赠款）快照
  balance_before: number
  balance_after: number
  // 分账户快照
  recharge_balance_before: number
  recharge_balance_after: number
  gift_balance_before: number
  gift_balance_after: number
  link_type?: string | null
  link_id?: string | null
  operator_id?: string | null
  operator_name?: string | null
  operator_email?: string | null
  description?: string | null
  created_at: string
}

export interface WalletTransactionsResponse extends WalletBalanceResponse, PaginatedResponse {
  items: WalletTransaction[]
  total: number
  limit: number
  offset: number
}

export interface DailyUsageRecord {
  id?: string | null
  date: string | null
  timezone?: string | null
  total_cost: number
  total_requests: number
  input_tokens: number
  output_tokens: number
  cache_creation_tokens: number
  cache_read_tokens: number
  first_finalized_at?: string | null
  last_finalized_at?: string | null
  aggregated_at?: string | null
  is_today: boolean
}

export type FlowItem =
  | { type: 'transaction'; data: WalletTransaction }
  | { type: 'daily_usage'; data: DailyUsageRecord }

export interface WalletFlowResponse extends WalletBalanceResponse, PaginatedResponse {
  today_entry: DailyUsageRecord | null
  items: FlowItem[]
  total: number
  limit: number
  offset: number
}

export type TodayCostResponse = DailyUsageRecord

export interface PaymentOrder {
  id: string
  order_no: string
  wallet_id: string
  user_id: string | null
  amount_usd: number
  pay_amount: number | null
  pay_currency: string | null
  exchange_rate: number | null
  refunded_amount_usd: number
  refundable_amount_usd: number
  payment_method: string
  payment_provider?: string | null
  payment_channel?: string | null
  order_kind?: 'wallet_recharge' | 'plan_purchase' | string
  product_id?: string | null
  product_snapshot?: Record<string, unknown> | null
  fulfillment_status?: string | null
  fulfillment_error?: string | null
  gateway_order_id: string | null
  gateway_response: Record<string, unknown> | null
  has_gateway_response?: boolean
  status: string
  created_at: string
  paid_at: string | null
  credited_at: string | null
  expires_at: string | null
}

export interface WalletRechargeOrdersResponse extends WalletBalanceResponse, PaginatedResponse {
  tracked_statuses?: Record<string, string>
  items: PaymentOrder[]
  total: number
  limit: number
  offset: number
}

export interface RefundRequest {
  id: string
  refund_no: string
  payment_order_id: string | null
  source_type: string
  source_id: string | null
  refund_mode: string
  amount_usd: number
  status: string
  reason: string | null
  failure_reason: string | null
  gateway_refund_id: string | null
  payout_method: string | null
  payout_reference: string | null
  payout_proof?: Record<string, unknown> | null
  created_at: string
  updated_at: string
  processed_at: string | null
  completed_at: string | null
}

export interface WalletRechargeCreateResponse {
  order: PaymentOrder
  payment_instructions: Record<string, unknown>
  reused_idempotent_order?: boolean
}

export interface WalletRechargeCreateRequest {
  amount_usd: number
  payment_method: string
  payment_provider?: string
  payment_channel?: string
  pay_amount?: number
  pay_currency?: string
  exchange_rate?: number
  idempotency_key?: string
}

export interface WalletRechargeOption {
  payment_method: string
  display_name: string
  provider?: string
  payment_provider?: string
  payment_channel?: string
  pay_currency?: string
  usd_exchange_rate?: number
  min_recharge_usd?: number
  fee_rate?: number
}

export interface WalletRefundsResponse extends PaginatedResponse {
  items: RefundRequest[]
  total: number
  limit: number
  offset: number
}

export interface WalletRefundCreateRequest {
  amount_usd: number
  payment_order_id?: string
  reason?: string
  idempotency_key?: string
}

export interface WalletRefundEligibilityResponse {
  payment_methods: string[]
}

export interface WalletRedeemRequest {
  code: string
}

export interface WalletRedeemResponse {
  order: PaymentOrder
  wallet: WalletSummary
  amount_usd: number
  batch_name: string
}

export const walletApi = {
  async getBalance(): Promise<WalletBalanceResponse> {
    const response = await apiClient.get<WalletBalanceResponse>('/api/wallet/balance')
    return response.data
  },

  async getTransactions(params?: { limit?: number; offset?: number }): Promise<WalletTransactionsResponse> {
    const response = await apiClient.get<WalletTransactionsResponse>('/api/wallet/transactions', { params })
    return response.data
  },

  async getFlow(params?: { limit?: number; offset?: number }): Promise<WalletFlowResponse> {
    const response = await apiClient.get<WalletFlowResponse>('/api/wallet/flow', { params })
    return response.data
  },

  async getTodayCost(): Promise<TodayCostResponse> {
    const response = await apiClient.get<TodayCostResponse>('/api/wallet/today-cost')
    return response.data
  },

  async createRechargeOrder(payload: WalletRechargeCreateRequest): Promise<WalletRechargeCreateResponse> {
    const response = await apiClient.post<WalletRechargeCreateResponse>('/api/wallet/recharge', payload)
    return response.data
  },

  async listRechargeOptions(): Promise<{ items: WalletRechargeOption[] }> {
    const response = await apiClient.get<{ items: WalletRechargeOption[] }>('/api/wallet/recharge/options')
    return response.data
  },

  async listRechargeOrders(params?: { limit?: number; offset?: number; track_ids?: string }): Promise<WalletRechargeOrdersResponse> {
    const response = await apiClient.get<WalletRechargeOrdersResponse>('/api/wallet/recharge', { params })
    return response.data
  },

  async getRechargeOrder(orderId: string): Promise<{ order: PaymentOrder }> {
    const response = await apiClient.get<{ order: PaymentOrder }>(`/api/wallet/recharge/${orderId}`)
    return response.data
  },

  async listRefunds(params?: { limit?: number; offset?: number }): Promise<WalletRefundsResponse> {
    const response = await apiClient.get<WalletRefundsResponse>('/api/wallet/refunds', { params })
    return response.data
  },

  async getRefund(refundId: string): Promise<RefundRequest> {
    const response = await apiClient.get<RefundRequest>(`/api/wallet/refunds/${refundId}`)
    return response.data
  },

  async listRefundEligibleProviders(): Promise<WalletRefundEligibilityResponse> {
    const response = await apiClient.get<WalletRefundEligibilityResponse>('/api/wallet/refunds/eligible-providers')
    return response.data
  },

  async createRefund(payload: WalletRefundCreateRequest): Promise<RefundRequest> {
    const response = await apiClient.post<RefundRequest>('/api/wallet/refunds', payload)
    return response.data
  },

  async redeemCode(payload: WalletRedeemRequest): Promise<WalletRedeemResponse> {
    const response = await apiClient.post<WalletRedeemResponse>('/api/wallet/redeem', payload)
    return response.data
  },
}
