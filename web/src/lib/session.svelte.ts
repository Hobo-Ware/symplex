import { get, identity, setToken, whenSignedOut, ApiError } from './api';
import type { Section } from './types';

export type Me = { id: number; name: string; admin: boolean };

export const session = $state<{
  stage: 'starting' | 'ready' | 'sign-in' | 'offline';
  name: string;
  machine: string;
  version: string;
  claimed: boolean;
  me: Me | null;
  sections: Section[];
}>({ stage: 'starting', name: 'SymPlex', machine: '', version: '', claimed: false, me: null, sections: [] });

export async function loadSections() {
  session.sections = ((await get('/library/sections')).Directory ?? []) as Section[];
}

export async function start() {
  whenSignedOut(() => {
    if (session.stage === 'ready' || session.stage === 'starting') session.stage = 'sign-in';
  });
  try {
    const hello = await get('/identity');
    session.machine = String(hello.machineIdentifier);
    session.claimed = Boolean(hello.claimed);
    const about = await get('/');
    session.name = String(about.friendlyName ?? 'SymPlex');
    session.version = String(about.version ?? '');
    session.me = await get('/symplex/me')
      .then((me) => me as unknown as Me)
      .catch(() => ({ id: 1, name: 'Owner', admin: true }));
    await loadSections();
    session.stage = 'ready';
  } catch (error) {
    if (error instanceof ApiError && error.status === 401) {
      if (identity.token) setToken('');
      session.stage = 'sign-in';
    } else {
      session.stage = 'offline';
    }
  }
}

export function sectionIcon(type: string) {
  return { movie: 'film', show: 'tv', artist: 'music', photo: 'image' }[type] ?? 'folder';
}
