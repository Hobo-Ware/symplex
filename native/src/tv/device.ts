import type * as Constants from 'expo-constants';

export type Kind = 'samsung' | 'lg' | 'browser';
export type Device = { kind: Kind; year?: number; platform: string; name: string };

const TIZEN_YEARS: Record<string, number> = { '2.3': 2015, '2.4': 2016, '3.0': 2017, '4.0': 2018, '5.0': 2019, '5.5': 2020, '6.0': 2021, '6.5': 2022, '7.0': 2023, '8.0': 2024, '9.0': 2025, '10.0': 2026 };
/** The Chromium version each webOS release ships with, newest first. */
const WEBOS_YEARS: [number, number][] = [[132, 2026], [120, 2025], [108, 2024], [94, 2023], [87, 2022], [79, 2021], [68, 2020], [53, 2018], [38, 2016]];

export function describe(agent: string): Device {
  const tizen = /Tizen (\d+\.\d+)/.exec(agent)?.[1];
  if (tizen) return { kind: 'samsung', year: TIZEN_YEARS[tizen], platform: 'Samsung TV', name: 'Samsung TV' };
  if (/Web0S|webOS/i.test(agent)) {
    const chromium = Number(/Chr[o0]me\/(\d+)/.exec(agent)?.[1] ?? 0);
    return { kind: 'lg', year: WEBOS_YEARS.find(([from]) => chromium >= from)?.[1], platform: 'LG TV', name: 'LG TV' };
  }
  return { kind: 'browser', platform: 'Web', name: 'Web browser' };
}

type Samsung = {
  network?: { getIp(): string };
  productinfo?: { getRealModel(): string; isUdPanelSupported(): boolean };
  appcommon?: { setScreenSaver(state: unknown, done?: () => void, failed?: () => void): void; AppCommonScreenSaverState: { SCREEN_SAVER_ON: unknown; SCREEN_SAVER_OFF: unknown } };
};
type Bridge = { onservicecallback: (reply: string) => void; call(address: string, params: string): void };
type Globals = {
  webapis?: Samsung;
  tizen?: { application: { getCurrentApplication(): { exit(): void } }; tvinputdevice?: { registerKey(name: string): void } };
  webOS?: { platformBack?(): void };
  PalmSystem?: { platformBack?(): void; deviceInfo?: string };
  PalmServiceBridge?: new () => Bridge;
};

const set = () => globalThis as unknown as Globals;

function safely<T>(run: () => T) {
  try {
    return run();
  } catch {
    return undefined;
  }
}

export const device = describe(globalThis.navigator?.userAgent ?? '');
export const version = () => (require('expo-constants') as typeof Constants).default.expoConfig?.version ?? '';
export const model = () => safely(() => set().webapis?.productinfo?.getRealModel()) ?? safely(() => (JSON.parse(set().PalmSystem?.deviceInfo ?? '{}') as { modelName?: string }).modelName) ?? '';

const ANSWER_WAIT = 1500;

function luna<T>(address: string, params: object = {}) {
  return new Promise<T | undefined>((resolve) => {
    const Made = set().PalmServiceBridge;
    if (!Made) return resolve(undefined);
    const timer = setTimeout(() => resolve(undefined), ANSWER_WAIT);
    const done = (value?: T) => {
      clearTimeout(timer);
      resolve(value);
    };
    try {
      const bridge = new Made();
      bridge.onservicecallback = (reply) => done(safely(() => JSON.parse(reply) as T));
      bridge.call(address, JSON.stringify(params));
    } catch {
      done();
    }
  });
}

let uhd = safely(() => set().webapis?.productinfo?.isUdPanelSupported());
if (device.kind === 'lg') void luna<{ UHD?: string }>('luna://com.webos.service.tv.systemproperty/getSystemInfo', { keys: ['UHD'] }).then((said) => said?.UHD && (uhd = said.UHD === 'true'));

/** Whether the panel is 4K, or nothing when the set does not say. */
export const isUhd = () => uhd;

export const panel = () => ({ year: device.year, uhd: isUhd(), decodes: (type: string) => !!document.createElement('video').canPlayType(type) });

type Link = { state?: string; ipAddress?: string };

/** The set's own address on the home network, or an empty text when it cannot tell. */
export async function ownAddress() {
  const samsung = safely(() => set().webapis?.network?.getIp());
  if (samsung) return samsung;
  const said = await luna<{ wired?: Link; wifi?: Link }>('luna://com.palm.connectionmanager/getStatus');
  return [said?.wired, said?.wifi].find((link) => link?.state === 'connected' && link.ipAddress)?.ipAddress ?? '';
}

const leavers = new Set<() => void>();
const leaving = () => leavers.forEach((run) => safely(run));
globalThis.addEventListener?.('pagehide', leaving);

/** Runs when the app is being closed, while there is still time to send something. */
export function onLeaving(run: () => void) {
  leavers.add(run);
  return () => void leavers.delete(run);
}

export function onShownChange(run: (shown: boolean) => void) {
  const told = () => run(!document.hidden);
  document.addEventListener('visibilitychange', told);
  return () => document.removeEventListener('visibilitychange', told);
}

/** Sends a message that still arrives after the page is gone. */
export const parting = (address: string) => void safely(() => navigator.sendBeacon?.(address));

export function exitApp() {
  const { tizen, webOS, PalmSystem } = set();
  if (tizen) {
    leaving();
    tizen.application.getCurrentApplication().exit();
  } else if (webOS?.platformBack) webOS.platformBack();
  else if (PalmSystem?.platformBack) PalmSystem.platformBack();
  else globalThis.close();
}

let awake: Promise<{ release(): Promise<void> } | undefined> | undefined;

/** LG keeps its screen saver off by itself while a film plays. */
export function screensaver(on: boolean) {
  const common = set().webapis?.appcommon;
  if (common) return void safely(() => common.setScreenSaver(on ? common.AppCommonScreenSaverState.SCREEN_SAVER_ON : common.AppCommonScreenSaverState.SCREEN_SAVER_OFF, () => {}, () => {}));
  const lock = (globalThis.navigator as { wakeLock?: { request(type: string): Promise<{ release(): Promise<void> }> } } | undefined)?.wakeLock;
  if (on) {
    void awake?.then((held) => held?.release().catch(() => {}));
    awake = undefined;
  } else if (lock && !awake) awake = lock.request('screen').catch(() => undefined);
}

for (const key of ['MediaPlay', 'MediaPause', 'MediaPlayPause', 'MediaStop', 'MediaRewind', 'MediaFastForward', 'MediaTrackPrevious', 'MediaTrackNext']) safely(() => set().tizen?.tvinputdevice?.registerKey(key));
