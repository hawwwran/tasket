// Tasket's line: the agent's name and what it is on. Claude Code runs the
// `statusLine` settings command in the terminal alone, so this module draws the
// line itself, there and in the desktop app, VS Code and the mobile apps.
//
// It also tells Tasket when a turn begins, which no settings hook does for a
// turn that starts by itself.
import { atom, read, update } from 'claude-code'
import type { EngineInterface, Register } from 'claude-code'

import type { Line } from '../types'

// `tasket install` writes the binary's path here, escaped as for a JSON string:
// hence the double quotes.
const TASKET = "{{TASKET}}"
const POLL_MS = 5000
// The session-start hook registers the agent a moment after the module starts:
// asked again soon, the name does not wait for the first full interval.
const SOON_MS = [1000, 2500]

const line = atom({ plugin: 'tasket', key: 'line' } as const, null)

const UNAVAILABLE: Line = { name: null, detail: 'unavailable' }

const SGR = /\x1b\[[0-9;]*m/g

// What `tasket statusline` prints as a `statusLine` command: one row that
// starts with the word. A status line of another tool may hold the word too.
const isOwnRow = (text: string) =>
  /^Tasket( [^\n]*)?$/.test(text.replace(SGR, '').trim())

// What `tasket statusline --json` prints: the name, and what follows it.
const parse = (stdout: string): Line => {
  const said: unknown = JSON.parse(stdout)

  if (typeof said !== 'object' || said === null) {
    return UNAVAILABLE
  }

  const { name, detail } = said as Record<string, unknown>

  return (typeof name === 'string' || name === null) && typeof detail === 'string'
    ? { name, detail }
    : UNAVAILABLE
}

// `Tasket  Paul · working on shop-web · 2 queued`, or a bare `Tasket` or
// `Tasket offline` while there is no agent to name.
const segments = (shown: Line) =>
  shown.name === null
    ? { head: `Tasket ${shown.detail}`.trimEnd(), name: '', tail: '' }
    : {
        head: 'Tasket',
        name: shown.name,
        tail: shown.detail === '' ? '' : `· ${shown.detail}`,
      }

// The desktop app has a cell beside the message box for the name, so what
// follows the name is pinned as its status text. `$.ui.status` is the
// session's, with no surface to ask about: a terminal has the whole line in its
// status row, VS Code and the mobile apps in the row above the prompt, and
// pinned there it would be said twice.
const pin = async ($: EngineInterface) => {
  const surfaces = await $.session.surfaces()
  const shown = await read($, line)
  const hasCellAlone =
    surfaces.includes('desktop') && !surfaces.includes('terminal')

  $.ui.status(
    hasCellAlone && shown !== null && shown.name !== null && shown.detail !== ''
      ? shown.detail
      : undefined,
  )
}

const ask = async ($: EngineInterface): Promise<Line> => {
  try {
    const stdin = JSON.stringify({ session_id: await $.session.id() })
    const ran = await $.process.run([TASKET, 'statusline', '--json'], {
      stdin,
      timeoutMs: 3000,
    })

    return parse(ran.stdout)
  } catch (error) {
    $.ui.log(`tasket: ${String(error)}`, { to: 'debug' })

    return UNAVAILABLE
  }
}

// Polls overlap just after the start. Each is numbered, so that a slow answer is
// dropped once a newer one is written.
let asked = 0
let written = 0

const refresh = async ($: EngineInterface) => {
  asked += 1
  const turn = asked
  const fresh = await ask($)

  if (turn < written) {
    return
  }

  written = turn
  const shown = await read($, line)

  // A newer answer arrived while the line was read: that one decides.
  if (turn !== written) {
    return
  }

  // A write redraws every reader, so an unchanged line is not written.
  if (shown?.name !== fresh.name || shown.detail !== fresh.detail) {
    await update($, line, () => fresh)
  }

  // Also on an unchanged line: a reload starts with nothing pinned.
  await pin($)
}

// Nobody awaits a poll: what it could not write or pin is logged, not thrown.
const poll = ($: EngineInterface) => {
  refresh($).catch((error: unknown) => {
    $.ui.log(`tasket: ${String(error)}`, { to: 'debug' })
  })
}

// The turn of a prompt typed during the one before it runs no UserPromptSubmit
// hook, so without this its agent would read as idle while it works. Nobody
// awaits the call: the turn's first request waits for this hook.
const tellOfTurn = ($: EngineInterface) => {
  // Taken before anything is awaited: Tasket orders this against the turn's end,
  // and a process slow to start must not date the start after it.
  const at = Date.now()
  const told = async () => {
    const stdin = JSON.stringify({ session_id: await $.session.id(), at })

    await $.process.run([TASKET, 'hook', 'turn-start'], {
      stdin,
      timeoutMs: 3000,
    })
  }

  told().catch((error: unknown) => {
    $.ui.log(`tasket: ${String(error)}`, { to: 'debug' })
  })
}

export const register: Register = on => {
  on('turn.start', async ($, e, next) => {
    // A subagent's turns are not the session's.
    if (e.agentId === undefined) {
      tellOfTurn($)
    }

    return next(e)
  })

  on('session.start', async ($, e, next) => {
    poll($)
    for (const soon of SOON_MS) {
      $.clock.after(soon, () => poll($))
    }
    $.clock.every(POLL_MS, () => poll($))

    return next(e)
  })

  on('ui.render', { component: 'StatusLine' }, async ($, e, next) => {
    const shown = await read($, line)

    if (shown === null) {
      return next(e)
    }

    const { Box, Text } = $.ui.resolve(e)
    const { head, name, tail } = segments(shown)
    // A `statusLine` entry of an earlier install prints the same line: its
    // output is dropped, anyone else's status line keeps its rows above.
    const said = e.props.text ?? null
    const isOwn = said === null || isOwnRow(said)

    return (
      <Box flexDirection="column">
        {isOwn ? '' : await next(e)}
        <Box gap={1}>
          <Text dimColor>{head}</Text>
          <Text weight="bold">{name}</Text>
          <Text dimColor wrap="truncate-end">
            {tail}
          </Text>
        </Box>
      </Box>
    )
  })

  // VS Code and the mobile apps have no cell beside the prompt: the whole line
  // goes in the row above it.
  on('ui.render', { component: 'AbovePrompt' }, async ($, e, next) => {
    const shown = await read($, line)
    const isElsewhere =
      e.surface === 'terminal' ||
      e.surface === 'desktop' ||
      shown === null ||
      e.props.hasSurvey

    if (isElsewhere) {
      return next(e)
    }

    const { Box, Text } = $.ui.resolve(e)
    const { head, name, tail } = segments(shown)

    return (
      <Box gap={1}>
        <Text dimColor>{head}</Text>
        <Text weight="bold">{name}</Text>
        <Text dimColor wrap="truncate-end">
          {tail}
        </Text>
      </Box>
    )
  })

  on('ui.render', { component: 'BesidePrompt' }, async ($, e, next) => {
    const shown = await read($, line)

    if (e.surface === 'terminal' || shown === null) {
      return next(e)
    }

    // A cell keeps a steady width, so it holds the name and leaves the rest
    // to the pinned text, whose label already says Tasket: hence the greeting.
    const { head, name } = segments(shown)
    const label = shown.name === null ? head : "Hi, I'm"

    const columns = name === '' ? label.length : label.length + 1 + name.length

    if (e.props.maxColumns < columns) {
      return next(e)
    }

    const { Box, Text } = $.ui.resolve(e)

    return (
      <Box gap={1}>
        <Text dimColor>{label}</Text>
        <Text weight="bold">{name}</Text>
      </Box>
    )
  })
}
