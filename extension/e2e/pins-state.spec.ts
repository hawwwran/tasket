// The sites pins are switched on for, through Chrome's prompt, which the e2e build never
// shows: it has every host already. These are the changes the background makes.

import { expect, test } from "@playwright/test";
import {
  grantedNow,
  NO_PIN_SITES,
  switchedOff,
  switchedOn,
  withoutRevoked,
} from "../src/lib/pins";

const SITE = "http://localhost/*";
const MINUTE = 60_000;

test("a site granted when switched on is on, and its grant not the switch's", () => {
  const sites = switchedOn(NO_PIN_SITES, SITE, true, 0);
  expect(sites).toEqual({ on: [SITE], pending: {}, ours: [] });
  // Switched off, it leaves the grant alone: the user gave it in Chrome's menu.
  expect(switchedOff(sites, SITE, 0)).toEqual(NO_PIN_SITES);
});

test("a site waits for Chrome, and its grant is then the switch's", () => {
  const waiting = switchedOn(NO_PIN_SITES, SITE, false, 0);
  expect(waiting.on).toEqual([]);
  // The panel says "on" again when Chrome grants it, or `permissions.onAdded` finds it.
  for (const granted of [
    switchedOn(waiting, SITE, true, MINUTE),
    grantedNow(waiting, (site) => site === SITE, (site) => site === SITE, MINUTE),
  ]) {
    expect(granted).toEqual({ on: [SITE], pending: {}, ours: [SITE] });
  }
  // A grant of every site, from Chrome's menu, turns it on but is not the switch's.
  expect(grantedNow(waiting, () => true, () => false, MINUTE)).toEqual({
    on: [SITE],
    pending: {},
    ours: [],
  });
});

test("a grant taken back in Chrome's settings turns the site off", () => {
  const on = switchedOn(switchedOn(NO_PIN_SITES, SITE, false, 0), SITE, true, MINUTE);
  expect(withoutRevoked(on, () => false)).toEqual(NO_PIN_SITES);
  expect(withoutRevoked(on, () => true)).toEqual(on);
});

test("a refusal, or a wait that runs out, leaves the site off", () => {
  const waiting = switchedOn(NO_PIN_SITES, SITE, false, 0);
  // The panel saw the refusal.
  expect(switchedOff(waiting, SITE, MINUTE)).toEqual(NO_PIN_SITES);
  // The panel closed while Chrome asked; much later Chrome grants the site for another
  // reason.
  expect(grantedNow(waiting, () => true, () => true, 10 * MINUTE)).toEqual({
    on: [],
    pending: {},
    ours: [],
  });
});
