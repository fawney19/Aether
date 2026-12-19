import { CanceledError } from 'axios'
import client from './client'

interface CatalogPage<T> {
  items: T[]
  total?: number
}

/**
 * Read a complete selection list. A partial snapshot must never become the
 * baseline for batch editing, especially after a page shift or account change.
 */
export async function readCatalogPages<T extends { id: string }>(
  limit: number,
  read: (skip: number, limit: number) => Promise<CatalogPage<T>>,
  isCurrent?: () => boolean,
): Promise<T[]> {
  const currentSession = client.captureSession()
  const rows: T[] = []
  const seen = new Set<string>()
  const checkSession = () => {
    if (!currentSession() || isCurrent?.() === false) throw new CanceledError('Catalog request superseded')
  }
  let total: number | undefined
  while (true) {
    checkSession()
    const page = await read(rows.length, limit)
    checkSession()
    if (!rows.length) total = page.total
    if (!Array.isArray(page.items) || page.items.length > limit || page.total !== total
      || (total !== undefined && (!Number.isSafeInteger(total) || total < rows.length + page.items.length
        || (!page.items.length && rows.length < total)))) {
      throw new Error('Inconsistent catalog page')
    }
    for (const item of page.items) {
      if (!item.id || seen.has(item.id)) throw new Error('Catalog changed during pagination')
      seen.add(item.id)
      rows.push(item)
    }
    if (total === undefined ? page.items.length < limit : rows.length === total) return rows
  }
}
