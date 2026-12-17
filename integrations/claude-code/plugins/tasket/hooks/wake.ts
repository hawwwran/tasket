// Tasket's idle wake where Claude Code runs no plugin monitor. A terminal session
// runs `tasket watch` as the plugin's monitor (monitors/monitors.json). A session
// of the desktop app, VS Code or the other apps runs headless under the app and
// runs no monitor, so a task queued for it while it sat idle waited for the user
// to type (seen on 2026-12-17). There this module runs the watch itself and hands
// each line it prints to the session as a prompt, which starts a turn once the
// session is idle (plan, Phase 4). Claude Code takes one hooks module per plugin,
// with one hook on an event: line.tsx's hooks call `wakeOnStart` and `wakeOnAttach`.
import type { EngineInterface } from 'claude-code'

// Before a watch that could not start, or ended, is started again. It ends by
// itself only with its session, or when it cannot run at all.
const RESTART_MS = 30_000

// A plain `claude -p` run is headless too, but no app attaches to it: it gets no
// watch, as it got no monitor.
let isHeadless = false
let isAttached = false
let isWatching = false

function log($: EngineInterface, text: string) {
  $.ui.log(`tasket: ${text}`, { to: 'debug' })
}

// The lines go over in the order printed: each submission resolves once its turn
// starts, and the next waits for it.
let handed: Promise<unknown> = Promise.resolve()

function hand($: EngineInterface, line: string) {
  handed = handed
    .then(() => $.prompt.submit({ text: line }))
    .catch((error: unknown) => log($, String(error)))
}

async function watch($: EngineInterface, tasket: string) {
  for (;;) {
    let pending = ''
    try {
      // The monitor's variables: the watch finds its agent through `CLAUDE_PID`.
      const env = await $.process.hookEnv()

      for await (const { stream, text } of $.process.spawn({
        argv: [tasket, 'watch'],
        env,
      })) {
        if (stream === 'stderr') {
          log($, text.trimEnd())
          continue
        }
        const lines = (pending + text).split('\n')
        pending = lines.pop() ?? ''
        for (const line of lines) {
          if (line.trim() !== '') {
            hand($, line)
          }
        }
      }
    } catch (error) {
      log($, String(error))
    }
    await $.clock.sleep(RESTART_MS)
  }
}

function wakeIfHeadless($: EngineInterface, tasket: string) {
  if (!isHeadless || !isAttached || isWatching) {
    return
  }
  isWatching = true
  watch($, tasket).catch((error: unknown) => log($, String(error)))
}

// Past an import, Claude Code follows `$` only into a function declaration.

// At the session's start; `tasket` is the binary's path. Nobody awaits it.
export function wakeOnStart($: EngineInterface, isInteractive: boolean, tasket: string) {
  if (isInteractive) {
    return
  }
  isHeadless = true
  const started = async () => {
    // An app that attached before the start reached this module.
    isAttached ||= (await $.session.surfaces()).length > 0
    wakeIfHeadless($, tasket)
  }
  started().catch((error: unknown) => log($, String(error)))
}

// When an app attaches to the session.
export function wakeOnAttach($: EngineInterface, tasket: string) {
  isAttached = true
  wakeIfHeadless($, tasket)
}
