import { useEffect, type ReactNode } from 'react'
import { ChevronLeft, ChevronRight } from 'lucide-react'
import { useConsole } from '../console/store'
import { Button, Select } from '../ui/Controls'
import { Blank } from './Structure'

type Column<Row> = {
  key: string
  label: string
  className?: string
  render: (row: Row) => ReactNode
}
export interface Pagination {
  current: number
  pageSize: number
  total: number
  goToPage: (page: number) => void
  resize: (size: number) => void
}
const pageSizes = [10, 20, 50, 100]
export function ServerTable<Row extends { id: string }>({
  label,
  rows,
  columns,
  pages,
  toolbar,
  select,
  pending,
  empty,
  reset,
  cacheKey,
}: {
  label: string
  rows: Row[]
  columns: Column<Row>[]
  pages: Pagination
  toolbar?: ReactNode
  select?: (row: Row) => void
  pending: boolean
  empty?: ReactNode
  reset?: () => void
  cacheKey?: string
}) {
  const { tr } = useConsole()
  return (
    <section className="grid-panel" aria-label={label} aria-busy={pending}>
      {toolbar && <div className="grid-tools">{toolbar}</div>}
      {!rows.length ? (
        <Blank reset={!pending ? reset : undefined}>{pending ? tr('正在加载…', 'Loading…') : empty}</Blank>
      ) : (
        <div className="grid-scroll" tabIndex={0} aria-label={label}>
          <table className="records" aria-label={label}>
            <thead>
              <tr>
                {columns.map(c => (
                  <th key={c.key} className={c.className} scope="col">
                    {c.label}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {rows.map(row => (
                <tr
                  key={row.id}
                  data-can-open={!!select}
                  onClick={
                    select
                      ? event => {
                          if (
                            (event.target as Element).closest('a,button,input,select,[role=button]') ||
                            window.getSelection()?.toString()
                          )
                            return
                          select(row)
                        }
                      : undefined
                  }
                >
                  {columns.map(c => (
                    <td key={c.key} data-column={c.label} className={c.className}>
                      {c.render(row)}
                    </td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      <PageControls pages={pages} pending={pending} cacheKey={cacheKey} />
    </section>
  )
}

export function PageControls({
  pages,
  pending,
  cacheKey,
}: {
  pages: Pagination
  pending: boolean
  cacheKey?: string
}) {
  const { tr } = useConsole()
  const { current, pageSize, total, goToPage, resize } = pages
  const max = Math.max(1, Math.ceil(total / pageSize))
  useEffect(() => {
    if (!cacheKey) return
    try {
      const size = Number(localStorage.getItem(cacheKey))
      if (pageSizes.includes(size) && size !== pageSize) resize(size)
    } catch {
      /* local storage is optional */
    }
  }, [cacheKey, resize])
  const changeSize = (size: number) => {
    try {
      if (cacheKey) localStorage.setItem(cacheKey, String(size))
    } catch {
      /* session only */
    }
    resize(size)
  }
  if (total <= Math.min(...pageSizes)) return null
  return (
    <footer className="pager">
      <span>{tr('共 ' + total + ' 条', total + ' records')}</span>
      <div className="actions">
        <Select
          label={tr('每页行数', 'Rows per page')}
          value={String(pageSize)}
          disabled={pending}
          options={pageSizes.map(s => ({ id: String(s), label: s + tr(' 条 / 页', ' per page') }))}
          onChange={s => changeSize(Number(s))}
        />
        <Button
          kind="icon"
          aria-label={tr('上一页', 'Previous page')}
          disabled={pending || current <= 1}
          onPress={() => goToPage(current - 1)}
        >
          <ChevronLeft size={15} />
        </Button>
        <span aria-live="polite">
          {current} / {max}
        </span>
        <Button
          kind="icon"
          aria-label={tr('下一页', 'Next page')}
          disabled={pending || current >= max}
          onPress={() => goToPage(current + 1)}
        >
          <ChevronRight size={15} />
        </Button>
      </div>
    </footer>
  )
}
