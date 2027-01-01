import type { Container, Item, Section } from '@web/lib/types';
import * as SecureStore from 'expo-secure-store';
import { useEffect } from 'react';
import { Platform } from 'react-native';
import { tablet, tv } from '../look/sizes';
import type * as Device from '../tv/device';
import { type Params, withQuery } from './address';
import { useAgain } from './again';
import { store, useStore } from './store';

export type Me = { id: number; name: string; admin: boolean };
export type Known = { address: string; name: string; token: string };
type Stage = 'starting' | 'connect' | 'sign-in' | 'ready' | 'offline';

export const session = store<{ stage: Stage; address: string; token: string; name: string; machine: string; version: string; me: Me | null; sections: Section[] }>({
  stage: 'starting',
  address: '',
  token: '',
  name: '',
  machine: '',
  version: '',
  me: null,
  sections: [],
});

const web = Platform.OS === 'web' ? (require('../tv/device') as typeof Device).device : null;
const PLATFORM = web ? web.platform : tv ? (Platform.OS === 'ios' ? 'tvOS' : 'Android TV') : Platform.OS === 'ios' ? 'iOS' : 'Android';
const DEVICE = web ? web.name : tv ? (Platform.OS === 'ios' ? 'Apple TV' : 'Android TV') : Platform.OS === 'ios' ? (tablet ? 'iPad' : 'iPhone') : tablet ? 'Android tablet' : 'Android phone';
const PRODUCT = `SymPlex for ${PLATFORM}`;

let client = '';

const randomId = () => Array.from({ length: 4 }, () => Math.random().toString(36).slice(2, 10)).join('');

export class ServerError extends Error {
  constructor(
    readonly status: number,
    message: string,
  ) {
    super(message);
  }
}

export function headers(): Record<string, string> {
  const { token } = session.get();
  return {
    Accept: 'application/json',
    'X-Plex-Client-Identifier': client,
    'X-Plex-Product': PRODUCT,
    'X-Plex-Platform': PLATFORM,
    'X-Plex-Device': DEVICE,
    'X-Plex-Device-Name': DEVICE,
    ...(token ? { 'X-Plex-Token': token } : {}),
  };
}

/** A full address that carries its own sign-in, for players and pictures. */
export function link(path: string, params: Params = {}) {
  const { address, token } = session.get();
  return address + withQuery(path, { ...params, 'X-Plex-Token': token, 'X-Plex-Client-Identifier': client, 'X-Plex-Product': PRODUCT, 'X-Plex-Platform': PLATFORM, 'X-Plex-Device-Name': DEVICE });
}

const PATIENCE = 30_000;

async function ask(method: string, url: string, body?: unknown, patience = PATIENCE, signal?: AbortSignal) {
  const limit = new AbortController();
  const timer = setTimeout(() => limit.abort(), patience);
  const stop = () => limit.abort();
  signal?.addEventListener('abort', stop);
  try {
    const reply = await fetch(url, { method, signal: limit.signal, headers: { ...headers(), ...(body === undefined ? {} : { 'Content-Type': 'application/json' }) }, body: body === undefined ? undefined : JSON.stringify(body) });
    const text = await reply.text();
    const found = text && reply.headers.get('content-type')?.includes('json') ? JSON.parse(text) : undefined;
    const value = found?.MediaContainer ?? found;
    if (!reply.ok) throw new ServerError(reply.status, value?.message || (reply.status === 404 ? 'Not found' : `The server answered with an error (${reply.status})`));
    return value as Container;
  } catch (error) {
    if (error instanceof ServerError) throw error;
    throw new ServerError(0, 'The server is not answering');
  } finally {
    clearTimeout(timer);
    signal?.removeEventListener('abort', stop);
  }
}

type Kept = { value?: Container; failure?: string; away?: boolean; asking?: Promise<void>; at: number };
const answers = store<{ kept: Record<string, Kept> }>({ kept: {} });
const ANSWER_LIMIT = 160;

function keep(url: string, next: Partial<Kept>) {
  answers.set(({ kept }) => {
    const all = { ...kept, [url]: { at: Date.now(), ...kept[url], ...next } };
    const names = Object.keys(all);
    if (names.length > ANSWER_LIMIT) delete all[names.sort((a, b) => all[a]!.at - all[b]!.at)[0]!];
    return { kept: all };
  });
}

export async function get(path: string, params: Params = {}, signal?: AbortSignal) {
  const url = withQuery(path, params);
  const value = await ask('GET', session.get().address + url, undefined, PATIENCE, signal);
  keep(url, { value, failure: undefined, away: false, at: Date.now() });
  return value;
}

export function load(path: string, params: Params = {}) {
  const url = withQuery(path, params);
  const asking = answers.get().kept[url]?.asking;
  if (asking) return asking;
  const next = get(path, params)
    .then(() => undefined)
    .catch((error: Error) => {
      if ((error as ServerError).status === 401) session.set({ stage: 'sign-in' });
      keep(url, { failure: error.message, away: !(error as ServerError).status });
    })
    .finally(() => keep(url, { asking: undefined }));
  keep(url, { asking: next });
  return next;
}

const FRESH = 20_000;

/** The last known answer at once, and a newer one when it arrives. */
export function useAnswer(path: string | null, params: Params = {}) {
  const url = path ? withQuery(path, params) : '';
  const kept = useStore(answers, (now) => now.kept[url]);
  useEffect(() => {
    if (!path) return;
    const known = answers.get().kept[url];
    if (!known?.value || Date.now() - known.at > FRESH) void load(url);
  }, [path, url]);
  useAgain(!!path && !!kept?.away && !kept.value, () => void load(url));
  return { value: kept?.value, failure: kept?.value ? undefined : kept?.failure, reload: () => void (path && load(url)) };
}

function patched(container: Container, ids: Set<string>, patch: Partial<Item>): Container {
  let touched = false;
  const list = (items?: Item[]) =>
    items?.map((item) => {
      if (!ids.has(item.ratingKey)) return item;
      touched = true;
      return { ...item, ...patch };
    });
  const next = { ...container, Metadata: list(container.Metadata), Hub: container.Hub?.map((hub) => ({ ...hub, Metadata: list(hub.Metadata) })) };
  return touched ? next : container;
}

type Listener = (ids: string[], patch: Partial<Item>) => void;
const listeners = new Set<Listener>();

export function onPatch(listener: Listener) {
  listeners.add(listener);
  return () => void listeners.delete(listener);
}

/** Shows a change on every screen before the server repeats it. */
export function patchEverywhere(ids: string[], patch: Partial<Item>) {
  for (const tell of listeners) tell(ids, patch);
  const wanted = new Set(ids);
  answers.set(({ kept }) => ({ kept: Object.fromEntries(Object.entries(kept).map(([url, entry]) => [url, entry.value ? { ...entry, value: patched(entry.value, wanted, patch) } : entry])) }));
}

export function expire() {
  answers.set(({ kept }) => ({ kept: Object.fromEntries(Object.entries(kept).map(([url, entry]) => [url, { ...entry, at: 0 }])) }));
}

export async function send(method: 'POST' | 'PUT' | 'DELETE', path: string, params: Params = {}, body?: unknown) {
  const value = await ask(method, session.get().address + withQuery(path, params), body);
  expire();
  return value;
}

/** Reports playback, and answers with the owner's words when they ended it. */
export async function tellServer(params: Params): Promise<string | undefined> {
  const said = await ask('POST', session.get().address + withQuery('/:/timeline', { ...params, ...Object.fromEntries(Object.entries(headers()).filter(([name]) => name.startsWith('X-Plex'))) })).catch(() => undefined);
  return said?.terminationText as string | undefined;
}

const KNOWN = 'servers';
const CLIENT = 'client';

export function knownServers(): Known[] {
  try {
    return JSON.parse(SecureStore.getItem(KNOWN) ?? '[]') as Known[];
  } catch {
    return [];
  }
}

function saveServer(next: Known) {
  SecureStore.setItem(KNOWN, JSON.stringify([next, ...knownServers().filter((known) => known.address !== next.address)].slice(0, 5)));
}

export function forgetServer(address: string) {
  SecureStore.setItem(KNOWN, JSON.stringify(knownServers().filter((known) => known.address !== address)));
}

export async function meet(address: string, patience = 6000) {
  const hello = await ask('GET', `${address}/identity`, undefined, patience);
  if (!hello?.machineIdentifier) throw new ServerError(0, 'There is no media server at this address');
  return String(hello.machineIdentifier);
}

export async function connect(known: Known) {
  session.set({ address: known.address, token: known.token, stage: 'starting' });
  answers.set({ kept: {} });
  try {
    const machine = await meet(known.address);
    const about = await ask('GET', `${known.address}/`);
    const me = await ask('GET', `${known.address}/symplex/me`)
      .then((found) => found as unknown as Me)
      .catch(() => ({ id: 1, name: 'Owner', admin: true }));
    const sections = ((await ask('GET', `${known.address}/library/sections`)).Directory ?? []) as Section[];
    const name = String(about.friendlyName ?? 'SymPlex');
    saveServer({ ...known, name });
    session.set({ stage: 'ready', machine, name, version: String(about.version ?? ''), me, sections });
  } catch (error) {
    session.set({ stage: (error as ServerError).status === 401 ? 'sign-in' : 'offline', name: known.name });
  }
}

export async function signIn(name: string, password: string) {
  const answer = (await ask('POST', `${session.get().address}/symplex/sign-in`, { name, password })) as unknown as { token: string };
  await connect({ address: session.get().address, name: session.get().name, token: answer.token });
}

export async function askToPair() {
  return (await ask('POST', `${session.get().address}/symplex/pair`, { name: DEVICE })) as unknown as { code: string; secret: string };
}

export async function collectSignIn(secret: string) {
  return ((await ask('POST', `${session.get().address}/symplex/pair/token`, { secret })) as unknown as { token?: string }).token;
}

export async function needsOwner() {
  const answer = (await ask('GET', `${session.get().address}/symplex/setup`).catch(() => null)) as { needed?: boolean; code?: boolean } | null;
  return { needed: !!answer?.needed, code: !!answer?.needed && !!answer.code };
}

export async function createOwner(name: string, password: string, code: string) {
  const answer = (await ask('POST', `${session.get().address}/symplex/setup`, { name, password, code: code || undefined })) as unknown as { token: string };
  await connect({ address: session.get().address, name: session.get().name, token: answer.token });
}

export function signOut() {
  const { address, name } = session.get();
  saveServer({ address, name, token: '' });
  session.set({ token: '', stage: 'sign-in' });
}

export function leaveServer() {
  session.set({ stage: 'connect' });
}

export async function begin() {
  client = SecureStore.getItem(CLIENT) ?? randomId();
  SecureStore.setItem(CLIENT, client);
  const last = knownServers()[0];
  if (last) await connect(last);
  else session.set({ stage: 'connect' });
}
