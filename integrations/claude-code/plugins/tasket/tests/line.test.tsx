import { expect, mock, test } from 'claude-code/testing'
import type { On } from 'claude-code'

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
const DESKTOP_BAND = { ...BAND, surface: 'desktop' } as const

// Each hook stands for the engine beneath the plugin; `stdout` is what the
// `tasket statusline --json` child prints.
const beneath = (on: On, stdout: string) => {
  const clock = mock.clock(on)
  const ran: (readonly string[])[] = []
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

  return { clock, ran }
}

test('the terminal row is drawn once, above no one or under another status line', async ($, on) => {
  const { clock, ran } = beneath(on, AGENT)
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

  // The row has it all: no band above the prompt.
  const band = await $.ui.mount({ ...BAND, surface: 'terminal' })
  expect(await band.find({ type: 'Text', text: /Dax/ })).toBeUndefined()
  await band.unmount()
})

test('the desktop app, VS Code and the mobile apps hold the whole line above the prompt', async ($, on) => {
  const { clock } = beneath(on, AGENT)
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
  await clock.settle()

  for (const surface of ['desktop', 'vscode', 'mobile'] as const) {
    const band = await $.ui.mount({ ...BAND, surface })

    expect((await band.find({ type: 'Text', text: /Dax/ }))?.text).toBe('Dax')
    expect((await band.find({ type: 'Text', text: /queued/ }))?.text).toBe(
      '· working on shop-web · 2 queued',
    )
    await band.unmount()
  }
})

test('without an agent the row says so', async ($, on) => {
  const { clock } = beneath(on, OFFLINE)
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
  await clock.settle()

  const band = await $.ui.mount(DESKTOP_BAND)
  expect((await band.find({ type: 'Text', text: /Tasket/ }))?.text).toBe(
    'Tasket offline',
  )
  await band.unmount()
})

test('a survey keeps the band', async ($, on) => {
  const { clock } = beneath(on, AGENT)
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
  await clock.settle()

  const band = await $.ui.mount({
    ...DESKTOP_BAND,
    props: { ...BAND.props, hasSurvey: true },
  })
  expect(await band.find({ type: 'Text', text: /Dax/ })).toBeUndefined()
  await band.unmount()
})

test('output that is no line reads as unavailable', async ($, on) => {
  const { clock } = beneath(on, 'error: unexpected argument')
  await $.session.start({ cwd: '/', surface: 'desktop', isInteractive: true })
  await clock.settle()

  const band = await $.ui.mount(DESKTOP_BAND)
  expect((await band.find({ type: 'Text', text: /Tasket/ }))?.text).toBe(
    'Tasket unavailable',
  )
  await band.unmount()
})

test('a line that changes is drawn anew at the next poll', async ($, on) => {
  let stdout = AGENT
  const clock = mock.clock(on)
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

  const band = await $.ui.mount(DESKTOP_BAND)
  expect((await band.find({ type: 'Text', text: /Dax/ }))?.text).toBe('Dax')

  stdout = OFFLINE
  await clock.advance(5000)
  await clock.settle()
  await band.redraw()

  expect((await band.find({ type: 'Text', text: /Tasket/ }))?.text).toBe(
    'Tasket offline',
  )
  await band.unmount()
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

  const band = await $.ui.mount(DESKTOP_BAND)
  expect((await band.find({ type: 'Text', text: /Dax/ }))?.text).toBe('Dax')
  await band.unmount()
})

test('an agent registered a moment after the start is named within a second', async ($, on) => {
  let stdout = JSON.stringify({ name: null, detail: '' })
  const clock = mock.clock(on)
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

  const band = await $.ui.mount(DESKTOP_BAND)
  expect((await band.find({ type: 'Text', text: /Tasket/ }))?.text).toBe(
    'Tasket',
  )

  stdout = AGENT
  await clock.advance(1000)
  await clock.settle()
  await band.redraw()

  expect((await band.find({ type: 'Text', text: /Dax/ }))?.text).toBe('Dax')
  await band.unmount()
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
