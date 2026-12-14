/**
 * How the Koaloader proxy DLL is chosen in SmokeAPI hook mode.
 */
export type ProxyChoice = { mode: 'auto' } | { mode: 'manual'; dll: string }

/**
 * Options sent with the install_smoke_hook game action.
 */
export interface HookOptions {
  proxy: ProxyChoice
  allow_overwrite: boolean
}

export interface HookInspection {
  exe: string
  is_64bit: boolean
  auto_pick: {
    method: 'self_hook' | 'koaloader'
    dll: string
    is_fallback: boolean
  }
  selectable: string[]
  existing: string[]
  last_choice: string | null
}
