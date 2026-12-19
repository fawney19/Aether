/** Shared response metadata. A null total means only a lookahead was requested. */
export interface ConsolePagination<Total extends number | null = number> {
  total: Total
  limit: number
  offset: number
  has_more: boolean
  total_is_estimated?: boolean
}

/** Legacy data sources can still return the original fields without this object. */
export interface PaginatedResponse<Total extends number | null = number> {
  pagination?: ConsolePagination<Total>
}
