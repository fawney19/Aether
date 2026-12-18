/** Match positions from the decimal point so adding a thousands separator
 * doesn't roll unrelated digits. Keep the caller's exact formatting and units. */
export function numberParts(text: string) {
  let slot = 0
  return text.split(/(\d+(?:,\d{3})*(?:\.\d+)?)/).flatMap((part, i) => {
    if (!part) return []
    if (!(i % 2)) return [{ id: 'text-' + i, text: part, place: null }]
    const group = slot++
    let place = part.split('.')[0].replaceAll(',', '').length
    return Array.from(part, char => {
      const digit = /\d/.test(char)
      if (digit) place--
      return { id: group + ':' + (digit ? '' : char) + place, text: char, place: digit ? place : null }
    })
  })
}
