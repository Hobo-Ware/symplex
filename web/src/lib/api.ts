import type { Container, Item } from './types';

const CLIENT_KEY = 'client-id';
const TOKEN_KEY = 'token';

const clientId = localStorage.getItem(CLIENT_KEY) ?? crypto.randomUUID?.() ?? Math.random().toString(36).slice(2) + Date.now().toString(36);
localStorage.setItem(CLIENT_KEY, clientId);

function browserName() {
  const agent = navigator.userAgent;
  if (agent.includes('Edg/')) return 'Edge';
  if (agent.includes('Firefox/')) return 'Firefox';
  if (agent.includes('Chrome/')) return 'Chrome';
  return agent.includes('Safari/') ? 'Safari' : 'Browser';
}

export const identity = {
  client: clientId,
  token: localStorage.getItem(TOKEN_KEY) ?? '',
  browser: browserName(),
};

export function setToken(token: string) {
  identity.token = token;
  if (token) localStorage.setItem(TOKEN_KEY, token);
  else localStorage.removeItem(TOKEN_KEY);
  cache.clear();
}

export class ApiError extends Error {
  constructor(
    readonly status: number,
    message: string,
  ) {
    super(message);
  }
}

export type Params = Record<string, string | number | boolean | undefined | null>;

export function toQuery(params: Params) {
  const out = new URLSearchParams();
  for (const [key, value] of Object.entries(params)) {
    if (value === undefined || value === null || value === false || value === '') continue;
    out.append(key, value === true ? '1' : String(value));
  }
  return out.toString();
}

export function address(path: string, params: Params = {}) {
  const query = toQuery(params);
  return query ? `${path}${path.includes('?') ? '&' : '?'}${query}` : path;
}

export function withToken(path: string, params: Params = {}) {
  return address(path, { ...params, 'X-Plex-Token': identity.token, 'X-Plex-Client-Identifier': identity.client });
}

export function headers(): Record<string, string> {
  const base: Record<string, string> = {
    Accept: 'application/json',
    'X-Plex-Client-Identifier': identity.client,
    'X-Plex-Product': 'SymPlex Web',
    'X-Plex-Platform': identity.browser,
    'X-Plex-Device-Name': `SymPlex Web (${identity.browser})`,
  };
  if (identity.token) base['X-Plex-Token'] = identity.token;
  return base;
}

let onSignedOut = () => {};
export function whenSignedOut(run: () => void) {
  onSignedOut = run;
}

async function reasonOf(reply: Response): Promise<string | undefined> {
  if (!reply.headers.get('content-type')?.includes('json')) return;
  const said = (await reply.json().catch(() => null)) as { MediaContainer?: { message?: string } } | null;
  return said?.MediaContainer?.message;
}

async function call(method: string, url: string, body?: unknown, signal?: AbortSignal) {
  const json = body !== undefined && !(body instanceof Blob);
  let reply: Response;
  try {
    reply = await fetch(url, {
      method,
      signal,
      priority: 'high',
      headers: json ? { ...headers(), 'Content-Type': 'application/json' } : headers(),
      body: json ? JSON.stringify(body) : (body as Blob | undefined),
    });
  } catch (error) {
    if (signal?.aborted && (signal.reason as Error | undefined)?.name !== 'TimeoutError') throw error;
    throw new ApiError(0, 'The server is not answering');
  }
  if (reply.status === 401) onSignedOut();
  if (!reply.ok) throw new ApiError(reply.status, (await reasonOf(reply)) || (reply.status === 404 ? 'Not found' : `The server answered with an error (${reply.status})`));
  return reply;
}

/** Reports playback, and answers with the owner's words when they ended it. */
export async function tellServer(params: Params, final = false): Promise<string | undefined> {
  const reply = await fetch(withToken('/:/timeline', params), { method: 'POST', headers: headers(), keepalive: final }).catch(() => null);
  const said = (await reply?.json().catch(() => null)) as { MediaContainer?: { terminationText?: string } } | null;
  return said?.MediaContainer?.terminationText;
}

const cache = new Map<string, unknown>();
const CACHE_LIMIT = 120;

function remember(url: string, value: unknown) {
  cache.delete(url);
  cache.set(url, value);
  if (cache.size > CACHE_LIMIT) cache.delete(cache.keys().next().value!);
}

export function remembered(path: string, params: Params = {}) {
  return cache.get(address(path, params)) as Container | undefined;
}

export function forget() {
  cache.clear();
}

const PATIENCE = 45_000;

export async function get(path: string, params: Params = {}, signal?: AbortSignal): Promise<Container> {
  const url = address(path, params);
  const tooLong = AbortSignal.timeout(PATIENCE);
  const reply = await call('GET', url, undefined, signal ? AbortSignal.any([signal, tooLong]) : tooLong);
  const body = await reply.json();
  const value = body.MediaContainer ?? body;
  remember(url, value);
  return value;
}

export async function send(method: 'POST' | 'PUT' | 'DELETE', path: string, params: Params = {}, body?: unknown) {
  const reply = await call(method, address(path, params), body);
  cache.clear();
  const text = await reply.text();
  if (!text || !reply.headers.get('content-type')?.includes('json')) return undefined;
  const parsed = JSON.parse(text);
  return (parsed.MediaContainer ?? parsed) as Container;
}

export async function item(id: string, params: Params = {}) {
  const found = await get(`/library/metadata/${id}`, params);
  const first = found.Metadata?.[0];
  if (!first) throw new ApiError(404, 'Not found');
  return first;
}

export function uriOf(target: Item, machine: string) {
  return `server://${machine}/com.plexapp.plugins.library${target.key.replace(/\/children$/, '')}`;
}
