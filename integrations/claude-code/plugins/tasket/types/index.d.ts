/** `name` is null while Tasket has no agent for the session: `detail` is then empty, `offline` or `unavailable`. */
export type Line = { name: string | null; detail: string }

declare module 'claude-code' {
  interface PluginState {
    tasket: { line: Line | null }
  }
}
