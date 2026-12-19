import type { PaginatedResponse } from '../../pagination'
import type { BatchResponse, DeletionResult } from '../../batches'
import type { ProviderModelMapping } from './provider'

export interface AssignModelsToProviderResult extends BatchResponse {
  success: Array<{ global_model_id: string; global_model_name: string; provider_model_id: string }>
  errors: Array<{ global_model_id: string; error: string }>
}

export interface AssignModelToProvidersResult extends BatchResponse {
  success: Array<{ provider_id: string; global_model_id: string; provider_model_id: string }>
  errors: Array<{ provider_id: string; error: string }>
  total_success: number
  total_errors: number
}

export type DeleteGlobalModelsResult = DeletionResult

export interface ModelProviderReference {
  id: string
  model_id?: string | null
  name: string
  is_active: boolean
}

// ========== 阶梯计费类型 ==========

/** 缓存时长定价配置 */
export interface CacheTTLPricing {
  ttl_minutes: number
  cache_creation_price_per_1m: number
  [key: string]: unknown
}

/** 单个价格阶梯配置 */
export interface PricingTier {
  up_to: number | null  // null 表示无上限（最后一个阶梯）
  input_price_per_1m: number
  output_price_per_1m: number
  cache_creation_price_per_1m?: number
  cache_read_price_per_1m?: number
  cache_ttl_pricing?: CacheTTLPricing[]
  [key: string]: unknown
}

export type ImageOutputQuality = 'low' | 'medium' | 'high'

export interface ImageOutputQualityPricing extends Partial<Record<ImageOutputQuality, number>> {
  [quality: string]: unknown
}

export interface ImageOutputPriceRange {
  up_to_pixels: number | null
  prices: ImageOutputQualityPricing
  label?: string | null
  [key: string]: unknown
}

/** 按处理层级覆盖的费率配置。允许图像或未来计费字段独立扩展。 */
export interface ProcessingTierPricingConfig {
  /** 相对 Standard 的统一倍率；Fast/priority 以首档作为固定基准，其他层级缩放完整目录。 */
  price_multiplier?: number
  tiers?: PricingTier[]
  image_output_prices?: Record<string, ImageOutputQualityPricing> | null
  image_output_price_default?: number | null
  image_output_price_ranges?: ImageOutputPriceRange[] | null
  [key: string]: unknown
}

/** 阶梯计费配置 */
export interface TieredPricingConfig {
  tiers: PricingTier[]
  image_output_prices?: Record<string, ImageOutputQualityPricing> | null
  image_output_price_default?: number | null
  image_output_price_ranges?: ImageOutputPriceRange[] | null
  processing_tiers?: Record<string, ProcessingTierPricingConfig> | null
  [key: string]: unknown
}

/**
 * Provider 价格覆盖可以只声明 processing_tiers，并继续从 GlobalModel
 * 继承 Standard 目录，因此 tiers 在原始 Provider 配置中是可选的。
 */
export interface ProviderTieredPricingConfig {
  tiers?: PricingTier[]
  image_output_prices?: Record<string, ImageOutputQualityPricing> | null
  image_output_price_default?: number | null
  image_output_price_ranges?: ImageOutputPriceRange[] | null
  processing_tiers?: Record<string, ProcessingTierPricingConfig> | null
  [key: string]: unknown
}

export interface ModelConfig extends Record<string, unknown> {
  description?: string
  model_mappings?: string[]
  api_formats?: string[]
  billing?: {
    video?: {
      price_per_second_by_resolution?: Record<string, number>
      [key: string]: unknown
    }
    [key: string]: unknown
  }
}

export interface Model {
  id: string
  provider_id: string
  global_model_id: string  // 关联的 GlobalModel ID
  provider_model_name: string  // Provider 侧的主模型名称
  provider_model_mappings?: ProviderModelMapping[] | null  // 模型名称映射列表（带优先级）
  config?: ModelConfig | null  // 额外配置（如 billing/video 等）
  // 原始配置值（可能为空，为空时使用 GlobalModel 默认值）
  price_per_request?: number | null  // 按次计费价格
  tiered_pricing?: ProviderTieredPricingConfig | null  // Provider 原始覆盖，可仅包含 processing_tiers
  supports_vision?: boolean | null
  supports_function_calling?: boolean | null
  supports_streaming?: boolean | null
  supports_extended_thinking?: boolean | null
  supports_image_generation?: boolean | null
  supports_embedding?: boolean | null
  // 有效值（合并 Model 和 GlobalModel 默认值后的结果）
  effective_tiered_pricing?: ProviderTieredPricingConfig | null  // 当前响应可能是 Provider partial 覆盖
  effective_input_price?: number | null
  effective_output_price?: number | null
  effective_price_per_request?: number | null  // 有效按次计费价格
  effective_supports_vision?: boolean | null
  effective_supports_function_calling?: boolean | null
  effective_supports_streaming?: boolean | null
  effective_supports_extended_thinking?: boolean | null
  effective_supports_image_generation?: boolean | null
  effective_supports_embedding?: boolean | null
  is_active: boolean
  is_available: boolean
  created_at: string
  updated_at: string
  // GlobalModel 信息（从后端 join 获取）
  global_model_name?: string
  global_model_display_name?: string
  // 有效配置（合并 Model 和 GlobalModel 的 config）
  effective_config?: ModelConfig | null
  model_test_capabilities?: ModelTestCapabilities | null
}

export interface ModelCreate {
  provider_model_name: string  // Provider 侧的主模型名称
  provider_model_mappings?: ProviderModelMapping[]  // 模型名称映射列表（带优先级）
  global_model_id: string  // 关联的 GlobalModel ID（必填）
  // 计费配置（可选，为空时使用 GlobalModel 默认值）
  price_per_request?: number  // 按次计费价格
  tiered_pricing?: ProviderTieredPricingConfig  // Provider 阶梯计费覆盖
  // 能力配置（可选，为空时使用 GlobalModel 默认值）
  supports_vision?: boolean
  supports_function_calling?: boolean
  supports_streaming?: boolean
  supports_extended_thinking?: boolean
  supports_image_generation?: boolean
  is_active?: boolean
  config?: ModelConfig
}

export interface ModelUpdate {
  provider_model_name?: string
  provider_model_mappings?: ProviderModelMapping[] | null  // 模型名称映射列表（带优先级）
  global_model_id?: string
  price_per_request?: number | null  // 按次计费价格（null 表示清空/使用默认值）
  tiered_pricing?: ProviderTieredPricingConfig | null  // Provider 阶梯计费覆盖
  supports_vision?: boolean
  supports_function_calling?: boolean
  supports_streaming?: boolean
  supports_extended_thinking?: boolean
  supports_image_generation?: boolean
  is_active?: boolean
  is_available?: boolean
  config?: ModelConfig | null
}

export interface ModelCapabilities {
  supports_vision: boolean
  supports_function_calling: boolean
  supports_streaming: boolean
  supports_embedding: boolean
  [key: string]: boolean
}

export interface OpenAiImageModelTestCapability {
  max_generation_count?: number | null
  supports_generation?: boolean | null
  supports_edit?: boolean | null
}

export interface ModelTestCapabilities {
  'openai:image'?: OpenAiImageModelTestCapability | null
  [apiFormat: string]: OpenAiImageModelTestCapability | Record<string, unknown> | null | undefined
}

export interface ProviderModelPriceInfo {
  input_price_per_1m?: number | null
  output_price_per_1m?: number | null
  cache_creation_price_per_1m?: number | null
  cache_read_price_per_1m?: number | null
  price_per_request?: number | null  // 按次计费价格
}

export interface ModelPriceRange {
  min_input: number | null
  max_input: number | null
  min_output: number | null
  max_output: number | null
}

export interface ModelCatalogProviderDetail {
  provider_id: string
  provider_name: string
  model_id?: string | null
  target_model: string
  input_price_per_1m?: number | null
  output_price_per_1m?: number | null
  cache_creation_price_per_1m?: number | null
  cache_read_price_per_1m?: number | null
  cache_1h_creation_price_per_1m?: number | null  // 1h 缓存创建价格
  price_per_request?: number | null  // 按次计费价格
  effective_tiered_pricing?: TieredPricingConfig | null  // 有效阶梯计费配置（含继承）
  tier_count?: number  // 阶梯数量
  supports_vision?: boolean | null
  supports_function_calling?: boolean | null
  supports_streaming?: boolean | null
  supports_embedding?: boolean | null
  is_active: boolean
  mapping_id?: string | null
}

export interface ModelCatalogItem {
  global_model_name: string  // GlobalModel.name（原 source_model）
  display_name: string  // GlobalModel.display_name
  description?: string | null  // GlobalModel.description
  providers: ModelCatalogProviderDetail[]  // 支持该模型的 Provider 列表
  price_range: ModelPriceRange  // 价格区间
  total_providers: number
  capabilities: ModelCapabilities  // 能力聚合
}

export interface ModelCatalogResponse {
  models: ModelCatalogItem[]
  total: number
}

export interface ProviderAvailableSourceModel {
  global_model_name: string  // GlobalModel.name（原 source_model）
  display_name: string  // GlobalModel.display_name
  provider_model_name: string  // Model.provider_model_name（Provider 侧的模型名）
  model_id?: string | null  // Model.id
  price: ProviderModelPriceInfo
  capabilities: ModelCapabilities
  is_active: boolean
}

export interface ProviderAvailableSourceModelsResponse {
  models: ProviderAvailableSourceModel[]
  total: number
}

export interface BatchAssignProviderConfig {
  provider_id: string
  create_model?: boolean
  model_config?: ModelCreate
  model_id?: string
}

// ========== GlobalModel 类型 ==========

export interface GlobalModelCreate {
  name: string
  display_name: string
  // 按次计费配置（可选，与阶梯计费叠加）
  default_price_per_request?: number
  // 阶梯计费配置（必填，固定价格用单阶梯表示）
  default_tiered_pricing: TieredPricingConfig
  // Key 能力配置 - 模型支持的能力列表
  supported_capabilities?: string[]
  // 模型配置（JSON格式）- 包含能力、规格、元信息等
  config?: ModelConfig
  is_active?: boolean
}

export interface GlobalModelUpdate {
  display_name?: string
  is_active?: boolean
  // 按次计费配置
  default_price_per_request?: number | null  // null 表示清空
  // 阶梯计费配置
  default_tiered_pricing?: TieredPricingConfig
  // Key 能力配置 - 模型支持的能力列表
  supported_capabilities?: string[] | null
  // 模型配置（JSON格式）- 包含能力、规格、元信息等
  config?: ModelConfig | null
}

export interface GlobalModelResponse {
  id: string
  name: string
  display_name: string
  is_active: boolean
  // 按次计费配置
  default_price_per_request?: number
  // 阶梯计费配置（必填）
  default_tiered_pricing: TieredPricingConfig
  // Key 能力配置 - 模型支持的能力列表
  supported_capabilities?: string[] | null
  supports_embedding?: boolean | null
  // 模型配置（JSON格式）
  config?: ModelConfig | null
  // 统计数据
  provider_count?: number
  active_provider_count?: number
  usage_count?: number
  created_at: string
  updated_at?: string
}

export interface GlobalModelWithStats extends GlobalModelResponse {
  total_models: number
  total_providers: number
  price_range: ModelPriceRange
}

export interface GlobalModelListResponse extends PaginatedResponse {
  models: GlobalModelResponse[]
  total: number
}

// ==================== 上游模型导入相关 ====================

/**
 * 上游模型（从提供商 API 获取的原始模型）
 * 后端已按 model id 聚合，api_formats 包含该模型支持的所有 API 格式
 */
export interface UpstreamModel {
  id: string
  owned_by?: string
  display_name?: string
  visibility?: string
  supported_in_api?: boolean
  api_formats: string[]  // 该模型支持的所有 API 格式（后端保证返回数组）
  model_test_capabilities?: ModelTestCapabilities | null
}

/**
 * 导入成功的模型信息
 */
export interface ImportFromUpstreamSuccessItem {
  model_id: string
  provider_model_id: string
  global_model_id: string
  global_model_name: string
  created_global_model: boolean  // 始终为 false（不再自动创建 GlobalModel）
}

/**
 * 导入失败的模型信息
 */
export interface ImportFromUpstreamErrorItem {
  model_id: string
  error: string
}

/**
 * 从上游提供商导入模型响应
 */
export interface ImportFromUpstreamResponse extends BatchResponse {
  success: ImportFromUpstreamSuccessItem[]
  errors: ImportFromUpstreamErrorItem[]
}
