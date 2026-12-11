import { expect, mock, test } from 'claude-code/testing'
import type { On, RenderSurface } from 'claude-code'

const AGENT = JSON.stringify({
  name: 'Dax',
  detail: 'working on shop-web · 2 queued',
})
const OFFLINE = JSON.stringify({ name: null, detail: 'offline' })

const BAND = {
  plugin: 'tasket',
  component: 'AbovePrompt',
  props: {
    hasSurvey: false,
    isCollapsed: false,
    isWorking: false,
    maxRows: 5,
    bodyColumns: 80,
    scroll: { offset: 0, bodyRows: 5 },
    view: {},
  },
} as const
const STATUS = {
  plugin: 'tasket',
  surface: 'terminal',
  component: 'StatusLine',
} as const
const STATUS_PROPS = {
  isManaged: false,
  isWorking: false,
  maxRows: 5,
  columns: 80,
} as const
const CELL = {
  plugin: 'tasket',
  surface: 'desktop',
  component: 'BesidePrompt',
  props: {
    maxColumns: 30,
    floatRows: 10,
    floatColumns: 80,
    isWorking: false,
    view: {},
  },
} as const

// Each hook stands for the engine beneath the plugin; `stdout` is what the
// `tasket statusline --json` child prints, and `pinned` what was last given to
// `$.ui.status`.
const beneath = (
  on: On,
  stdout: string,
  surfaces: readonly RenderSurface[] = ['desktop'],
) => {
  const clock = mock.clock(on)
  const pinned: (string | undefined)[] = []
  const ran: (readonly string[])[] = []
  on('ui.status', (_, e) => {
    pinned.push(e.text)

    return { value: undefined }
  })
  on('session.surfaces', () => ({ value: surfaces }))
  on('session.start', (_, e) => ({ cwd: e.cwd }))
  on('session.id', () => ({ value: 'abc' }))
  on('process.run', (_, e) => {
    ran.push(e.argv)

    return {
      value: {
        exitCode: 0,
        stdout,
        stderr: '',
        isStdoutTruncated: false,
        isStderrTruncated: false,
      },
    }
  })

  return { clock, pinned, ran }
}

test('the terminal row is drawn once, above no one or under another status line', async ($, on) => {
  const { clock, pinned, ran } = beneath(on, AGENT, ['terminal'])
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await clock.settle()

  expect(ran[0]?.slice(1)).toEqual(['statusline', '--json'])

  // What an earlier install's `statusLine` entry prints is dropped.
  const own = await $.ui.mount({
    ...STATUS,
    props: { ...STATUS_PROPS, text: '\x1b[2mTasket\x1b[0m  \x1b[1mDax\x1b[0m' },
  })

  expect((await own.find({ type: 'Text', text: /Dax/ }))?.text).toBe('Dax')
  expect((await own.find({ type: 'Text', text: /queued/ }))?.text).toBe(
    '· working on shop-web · 2 queued',
  )
  expect(await own.keepsBeneath()).toBe(false)
  await own.unmount()

  // Another tool's status line stays, also one that holds the word.
  for (const text of ['main · 12% context', 'Tasket-web · main\nTasket  Dax']) {
    const other = await $.ui.mount({
      ...STATUS,
      props: { ...STATUS_PROPS, text },
    })

    expect((await other.find({ type: 'Text', text: /Dax/ }))?.text).toBe('Dax')
    expect(await other.keepsBeneath()).toBe(true)
    await other.unmount()
  }

  // The row has it all: nothing is pinned, no band above the prompt.
  expect(pinned.every(text => text === undefined)).toBe(true)
  const band = await $.ui.mount({ ...BAND, surface: 'terminal' })
  expect(await band.find({ type: 'Text', text: /Dax/ })).toBeUndefined()
  await band.unmount()
})

test('the desktop app greets by name beside the prompt and pins the rest', async ($, on) => {
  const { clock, pinned } = beneath(on, AGENT)
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
  await clock.settle()

  const cell = await $.ui.mount(CELL)
  expect((await cell.find({ type: 'Text', text: /Hi/ }))?.text).toBe("Hi, I'm")
  expect((await cell.find({ type: 'Text', text: /Dax/ }))?.text).toBe('Dax')
  await cell.unmount()

  expect(pinned.at(-1)).toBe('working on shop-web · 2 queued')

  const band = await $.ui.mount({ ...BAND, surface: 'desktop' })
  expect(await band.find({ type: 'Text', text: /Dax/ })).toBeUndefined()
  await band.unmount()
})

test('a cell too narrow for the greeting is left to the engine', async ($, on) => {
  const { clock } = beneath(on, AGENT)
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
  await clock.settle()

  const cell = await $.ui.mount({
    ...CELL,
    props: { ...CELL.props, maxColumns: 8 },
  })
  expect(await cell.find({ type: 'Text', text: /Dax/ })).toBeUndefined()
  await cell.unmount()
})

test('without an agent the cell says so and nothing is pinned', async ($, on) => {
  const { clock, pinned } = beneath(on, OFFLINE)
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
  await clock.settle()

  // The words fit a cell of their own width.
  const cell = await $.ui.mount({
    ...CELL,
    props: { ...CELL.props, maxColumns: 'Tasket offline'.length },
  })
  expect((await cell.find({ type: 'Text', text: /Tasket/ }))?.text).toBe(
    'Tasket offline',
  )
  await cell.unmount()

  expect(pinned.every(text => text === undefined)).toBe(true)
})

test('VS Code and the mobile apps hold the whole line above the prompt', async ($, on) => {
  const { clock, pinned } = beneath(on, AGENT, ['mobile'])
  await $.session.start({ cwd: '/', surface: 'mobile', isInteractive: true })
  await clock.settle()

  for (const surface of ['vscode', 'mobile'] as const) {
    const band = await $.ui.mount({ ...BAND, surface })

    expect((await band.find({ type: 'Text', text: /Dax/ }))?.text).toBe('Dax')
    expect((await band.find({ type: 'Text', text: /queued/ }))?.text).toBe(
      '· working on shop-web · 2 queued',
    )
    await band.unmount()
  }

  expect(pinned.every(text => text === undefined)).toBe(true)
})

test('a terminal beside the desktop app keeps the rest from being pinned', async ($, on) => {
  const { clock, pinned } = beneath(on, AGENT, ['terminal', 'desktop'])
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await clock.settle()

  expect(pinned.every(text => text === undefined)).toBe(true)
})

test('output that is no line reads as unavailable', async ($, on) => {
  const { clock } = beneath(on, 'error: unexpected argument')
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
  await clock.settle()

  const cell = await $.ui.mount(CELL)
  expect((await cell.find({ type: 'Text', text: /Tasket/ }))?.text).toBe(
    'Tasket unavailable',
  )
  await cell.unmount()
})

test('a line that changes is drawn anew at the next poll', async ($, on) => {
  let stdout = AGENT
  const clock = mock.clock(on)
  on('ui.status', () => ({ value: undefined }))
  on('session.surfaces', () => ({ value: ['desktop'] as const }))
  on('session.start', (_, e) => ({ cwd: e.cwd }))
  on('session.id', () => ({ value: 'abc' }))
  on('process.run', () => ({
    value: {
      exitCode: 0,
      stdout,
      stderr: '',
      isStdoutTruncated: false,
      isStderrTruncated: false,
    },
  }))
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
  await clock.settle()

  const cell = await $.ui.mount(CELL)
  expect((await cell.find({ type: 'Text', text: /Dax/ }))?.text).toBe('Dax')

  stdout = OFFLINE
  await clock.advance(5000)
  await clock.settle()
  await cell.redraw()

  expect((await cell.find({ type: 'Text', text: /Tasket/ }))?.text).toBe(
    'Tasket offline',
  )
  await cell.unmount()
})

test('a slow answer does not replace a newer one', async ($, on) => {
  type Ran = {
    exitCode: number
    stdout: string
    stderr: string
    isStdoutTruncated: boolean
    isStderrTruncated: boolean
  }
  const waiting: Array<(ran: { value: Ran }) => void> = []
  const answer = (stdout: string) => {
    waiting.shift()?.({
      value: {
        exitCode: 0,
        stdout,
        stderr: '',
        isStdoutTruncated: false,
        isStderrTruncated: false,
      },
    })
  }
  const clock = mock.clock(on)
  on('ui.status', () => ({ value: undefined }))
  on('session.surfaces', () => ({ value: ['desktop'] as const }))
  on('session.start', (_, e) => ({ cwd: e.cwd }))
  on('session.id', () => ({ value: 'abc' }))
  on(
    'process.run',
    () =>
      new Promise<{ value: Ran }>(resolve => {
        waiting.push(resolve)
      }),
  )
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
  await clock.advance(1000)
  expect(waiting.length).toBe(2)

  // The second poll's answer comes first; the first poll's, from before the
  // server was up, comes after it.
  const slow = waiting.shift()
  answer(AGENT)
  await clock.settle()
  slow?.({
    value: {
      exitCode: 0,
      stdout: OFFLINE,
      stderr: '',
      isStdoutTruncated: false,
      isStderrTruncated: false,
    },
  })
  await clock.settle()

  const cell = await $.ui.mount(CELL)
  expect((await cell.find({ type: 'Text', text: /Dax/ }))?.text).toBe('Dax')
  await cell.unmount()
})

test('an agent registered a moment after the start is named within a second', async ($, on) => {
  let stdout = JSON.stringify({ name: null, detail: '' })
  const clock = mock.clock(on)
  on('ui.status', () => ({ value: undefined }))
  on('session.surfaces', () => ({ value: ['desktop'] as const }))
  on('session.start', (_, e) => ({ cwd: e.cwd }))
  on('session.id', () => ({ value: 'abc' }))
  on('process.run', () => ({
    value: {
      exitCode: 0,
      stdout,
      stderr: '',
      isStdoutTruncated: false,
      isStderrTruncated: false,
    },
  }))
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
  await clock.settle()

  const cell = await $.ui.mount(CELL)
  expect((await cell.find({ type: 'Text', text: /Tasket/ }))?.text).toBe(
    'Tasket',
  )

  stdout = AGENT
  await clock.advance(1000)
  await clock.settle()
  await cell.redraw()

  expect((await cell.find({ type: 'Text', text: /Dax/ }))?.text).toBe('Dax')
  await cell.unmount()
})

test('Tasket is told of each turn of the session, not of a subagent', async ($, on) => {
  const { clock, ran } = beneath(on, AGENT)
  on('turn.start', (_, e) => ({ turnId: e.turnId }))
  const told = () =>
    ran.filter(argv => argv.slice(1).join(' ') === 'hook turn-start').length

  // One that starts by itself, as after a prompt typed during the turn before.
  await $.turn.start({ text: '', turnId: 't1' })
  await clock.settle()
  expect(told()).toBe(1)

  await $.turn.start({ text: 'look into it', turnId: 't2', agentId: 'a1' })
  await clock.settle()
  expect(told()).toBe(1)
})
