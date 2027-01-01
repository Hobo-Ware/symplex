import { get, send, toQuery } from './api';
import { session } from './session.svelte';
import type { Item, Setting, Tag } from './types';

export type Mapping = { channelKey: string; deviceIdentifier: string; enabled: string };
export type Tuner = { key: string; uuid: string; title: string; make?: string; model?: string; tuners: string; status: string; uri?: string; lastSeenAt: number; ChannelMapping?: Mapping[] };
export type Dvr = { key: string; lineupTitle: string; epgIdentifier: string; lineup?: string; refreshedAt?: number; Device?: Tuner[]; Setting?: Setting[] };
export type Channel = { id: string; vcn: string; title: string; thumb?: string; isHd: string; dvr: string };
export type Showing = { beginsAt: number; endsAt: number; channelIdentifier: string; channelVcn?: string; channelCallSign?: string; channelThumb?: string };
export type Programme = Omit<Item, 'Media'> & { Media: Showing[]; Genre?: Tag[] };
export type Grab = { id: string; key: string; mediaSubscriptionID: number; status: 'scheduled' | 'inactive' | 'inprogress' | 'complete' | 'cancelled' | 'error'; percent: number; currentSize: number; message?: string; Metadata: Programme };
export type Rule = { key: string; type: number; title: string; airingsType: string; librarySectionTitle: string; createdAt: number; Setting?: Setting[]; MediaGrabOperation?: Grab[] };
export type Offer = { type: number; title: string; parameters: string; targetLibrarySectionID: number; targetSectionLocationID: number };

export const HOUR = 3600;

export const seconds = () => Math.floor(Date.now() / 1000);
export const showingOf = (p: Programme) => p.Media[0]!;
export const idOf = (p: Programme) => `${showingOf(p).channelIdentifier} ${showingOf(p).beginsAt}`;
export const nameOf = (p: Programme) => p.grandparentTitle || p.title;
export const isOn = (p: Programme, at: number) => showingOf(p).beginsAt <= at && at < showingOf(p).endsAt;
export const share = (p: Programme, at: number) => Math.min(1, Math.max(0, (at - showingOf(p).beginsAt) / (showingOf(p).endsAt - showingOf(p).beginsAt)));

export function timeOf(at: number) {
  return new Date(at * 1000).toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' });
}

export function dayOf(at: number) {
  const day = new Date(at * 1000);
  const today = new Date();
  const gap = Math.round((new Date(day).setHours(12, 0, 0, 0) - new Date(today).setHours(12, 0, 0, 0)) / 86_400_000);
  if (gap === 0) return 'Today';
  if (gap === 1) return 'Tomorrow';
  return day.toLocaleDateString('en-GB', gap > 1 && gap < 7 ? { weekday: 'long' } : { weekday: 'short', day: 'numeric', month: 'short' });
}

const IS_DATE = /^\d{4}-\d{2}-\d{2}$/;

export function partOf(p: Programme) {
  if (p.type === 'movie') return p.year ? `Film, ${p.year}` : 'Film';
  const code = p.index === undefined ? '' : p.parentIndex === undefined ? `Episode ${p.index}` : `S${p.parentIndex} E${p.index}`;
  const title = p.title === p.grandparentTitle || IS_DATE.test(p.title) ? '' : p.title;
  return [code, title].filter(Boolean).join(' · ');
}

export async function loadChannels(): Promise<Channel[]> {
  const lists = await Promise.all(session.tv.map(async (dvr) => ((await get(`/${dvr.epgIdentifier}/lineups/dvr/channels`)).Channel as Channel[] | undefined ?? []).map((c) => ({ ...c, dvr: dvr.key }))));
  return lists.flat();
}

export async function loadGrid(from: number, to: number, channel?: string): Promise<Programme[]> {
  const lists = await Promise.all(session.tv.map(async (dvr) => (await get(`/${dvr.epgIdentifier}/grid`, { 'endsAt>': from + 1, 'beginsAt<': to - 1, channelGridKey: channel })).Metadata as unknown as Programme[] | undefined));
  return lists.flatMap((list) => list ?? []);
}

export function byChannel(list: Programme[]) {
  const out = new Map<string, Programme[]>();
  for (const p of list) {
    const key = showingOf(p).channelIdentifier;
    const row = out.get(key);
    if (row) row.push(p);
    else out.set(key, [p]);
  }
  for (const row of out.values()) row.sort((a, b) => showingOf(a).beginsAt - showingOf(b).beginsAt);
  return out;
}

export const plans = $state<{ list: Grab[]; loaded: boolean }>({ list: [], loaded: false });

export async function loadPlans() {
  if (!session.me?.admin) return;
  plans.list = ((await get('/media/subscriptions/scheduled')).MediaGrabOperation as Grab[] | undefined) ?? [];
  plans.loaded = true;
}

export function planFor(p: Programme) {
  return plans.list.find((g) => g.status !== 'inactive' && g.Metadata.guid === p.guid && showingOf(g.Metadata).beginsAt === showingOf(p).beginsAt);
}

export async function offersFor(p: Programme): Promise<Offer[]> {
  const found = (await get('/media/subscriptions/template', { guid: p.guid })).SubscriptionTemplate as { MediaSubscription?: Offer[] }[] | undefined;
  return found?.[0]?.MediaSubscription ?? [];
}

export async function record(offer: Offer) {
  await send('POST', `/media/subscriptions?${offer.parameters}&${toQuery({ type: offer.type, targetLibrarySectionID: offer.targetLibrarySectionID, targetSectionLocationID: offer.targetSectionLocationID })}`);
  await loadPlans();
}

export async function cancel(grab: Grab) {
  await send('DELETE', grab.key);
  await loadPlans();
}

export const picked = $state<{ programme: Programme | null }>({ programme: null });
