import type { Role } from './navigation.ts'

export function readFolded(role: Role): string[] {
  try {
    const stored: unknown = JSON.parse(localStorage.getItem(`aether.preview.folded.${role}`) ?? '[]')
    return Array.isArray(stored) ? stored.filter((v): v is string => typeof v === 'string') : []
  } catch {
    return []
  }
}
export function saveFolded(role: Role, groups: string[]) {
  try {
    localStorage.setItem(`aether.preview.folded.${role}`, JSON.stringify(groups))
  } catch {
    /* Preferences are optional in private windows. */
  }
}
