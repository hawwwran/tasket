import { expect, mock, test } from 'claude-code/testing'
import type { On, ProcessSpawnChunk } from 'claude-code'

const ENV = { CLAUDE_PID: '4242', CLAUDE_CODE_SESSION_ID: 'abc' }
const DESKTOP = { surface: 'desktop', clientId: 'desktop:default' } as const

// The engine beneath the plugin: `pieces` is what each `tasket watch` child
// writes before it ends, and `surfaces` the apps attached before the start.
const beneath = (
  on: On,
  pieces: readonly ProcessSpawnChunk[],
  surfaces: readonly ('desktop' | 'terminal')[] = [],
) => {
  const clock = mock.clock(on)
  const spawned: { argv: readonly string[]; env?: Record<string, string> }[] = []
  const prompts: string[] = []
  on('session.start', (_, e) => ({ cwd: e.cwd }))
  on('session.attach', (_, e) => ({ clientId: e.clientId }))
  on('session.id', () => ({ value: 'abc' }))
  on('session.surfaces', () => ({ value: surfaces }))
  // The line's polls, which this file does not look at.
  on('process.run', () => ({
    value: {
      exitCode: 0,
      stdout: JSON.stringify({ name: 'Dax', detail: '' }),
      stderr: '',
      isStdoutTruncated: false,
      isStderrTruncated: false,
    },
  }))
  on('process.hookEnv', () => ({ value: ENV }))
  // What the watch writes to standard error goes to the debug log.
  const logged: string[] = []
  on('ui.log', (_, e) => {
    logged.push(e.text)

    return { value: undefined }
  })
  on('process.spawn', async function* (_, e) {
    spawned.push({ argv: e.argv, env: e.env })
    yield* pieces

    return { value: { code: 0, signal: null } }
  })
  on('prompt.submit', (_, e) => {
    prompts.push(e.text)

    return { text: e.text }
  })
  const watches = () =>
    spawned.filter(child => child.argv.slice(1).join(' ') === 'watch')

  return { clock, prompts, watches, logged }
}

const out = (text: string): ProcessSpawnChunk => ({ stream: 'stdout', text })

test('in an app the watch runs with the hooks variables and each line it prints becomes a prompt', async ($, on) => {
  const { clock, prompts, watches, logged } = beneath(on, [
    out('Tasket: task #7 Fix the'),
    out(' footer is queued for you.\nTasket: news on #3\n'),
    { stream: 'stderr', text: 'tasket watch: no server yet\n' },
  ])
  await $.session.start({ cwd: '/', surface: null, isInteractive: false })
  await $.session.attach(DESKTOP)
  await clock.settle()

  expect(watches()).toHaveLength(1)
  expect(watches()[0]?.env).toEqual(ENV)
  expect(prompts).toEqual([
    'Tasket: task #7 Fix the footer is queued for you.',
    'Tasket: news on #3',
  ])
  expect(logged).toEqual(['tasket: tasket watch: no server yet'])
})

test('a terminal session leaves the wake to the monitor', async ($, on) => {
  const { clock, watches } = beneath(on, [], ['terminal'])
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.session.attach(DESKTOP)
  await clock.settle()

  expect(watches()).toHaveLength(0)
})

test('a headless run gets a watch only once an app attaches', async ($, on) => {
  const { clock, watches } = beneath(on, [])
  await $.session.start({ cwd: '/', surface: null, isInteractive: false })
  await clock.settle()
  expect(watches()).toHaveLength(0)

  await $.session.attach(DESKTOP)
  await clock.settle()
  expect(watches()).toHaveLength(1)
})

test('an app attached before the start gets its watch at the start', async ($, on) => {
  const { clock, watches } = beneath(on, [], ['desktop'])
  await $.session.start({ cwd: '/', surface: null, isInteractive: false })
  await clock.settle()

  expect(watches()).toHaveLength(1)
})

test('a watch that ended starts again after half a minute, and a second start adds none', async ($, on) => {
  const { clock, watches } = beneath(on, [], ['desktop'])
  await $.session.start({ cwd: '/', surface: null, isInteractive: false })
  await clock.settle()
  await $.session.start({ cwd: '/', surface: null, isInteractive: false })
  await clock.settle()
  expect(watches()).toHaveLength(1)

  await clock.advance(29_000)
  await clock.settle()
  expect(watches()).toHaveLength(1)

  await clock.advance(1_000)
  await clock.settle()
  expect(watches()).toHaveLength(2)
})
