// Record APIs use [from, to) at whole-second resolution. Keep an already
// aligned ISO value intact, including its offset, when constructing links.
export function recordRange(from: string, to: string) {
  const start = Date.parse(from)
  const end = Date.parse(to)
  // Date.parse discards precision below a millisecond. Preserve the order
  // of two instants within one millisecond without widening an empty range.
  const remainder = (value: string) => (value.match(/\.\d{3}(\d{1,6})/)?.[1] ?? '').padEnd(6, '0')
  if (!Number.isFinite(start) || !Number.isFinite(end) || start > end ||
    (start === end && remainder(from) >= remainder(to))) return { from, to }
  const floor = Math.floor(start / 1000) * 1000
  const ceil = Math.max(floor + 1000, Math.ceil(end / 1000) * 1000)
  // Date.parse drops microseconds from gateway timestamps.
  const aligned = (value: string) => !/\.\d*[1-9]\d*(?:Z|[+-]\d\d:\d\d)$/i.test(value)
  const until = end === ceil && !aligned(to) ? ceil + 1000 : ceil
  return {
    from: start === floor && aligned(from) ? from : new Date(floor).toISOString(),
    to: end === until ? to : new Date(until).toISOString(),
  }
}
