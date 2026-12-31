import { withToken } from './api';
import { loadSections } from './session.svelte';

type Entry = { sectionID?: string; itemID?: string };
type Notification = { TimelineEntry?: Entry[]; ActivityNotification?: { event: string; Activity: { type: string } }[] };
type News = { sections: Set<string>; items: Set<string>; everything: boolean };

const FIRST_WAIT = 700;
const BETWEEN = 4000;
const LONGEST_RETRY = 30_000;

const nothing = (): News => ({ sections: new Set(), items: new Set(), everything: false });

let current = $state.raw({ count: 0, news: nothing() });

export const newsCount = () => current.count;
export const touchesItem = (id: string) => current.news.everything || current.news.items.has(id);
export const touchesSection = (id: string | number | undefined) => current.news.everything || current.news.sections.has(String(id));

export function listen() {
  let socket: WebSocket | undefined;
  let gathered = nothing();
  let waiting = false;
  let sectionsChanged = false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let lastTold = 0;
  let retry = 1000;
  let retryTimer: ReturnType<typeof setTimeout> | undefined;
  let dropped = false;
  let stopped = false;

  function tell() {
    timer = undefined;
    if (document.hidden) return;
    lastTold = Date.now();
    if (sectionsChanged) void loadSections().catch(() => {});
    sectionsChanged = false;
    if (!waiting) return;
    waiting = false;
    current = { count: current.count + 1, news: gathered };
    gathered = nothing();
  }

  function soon() {
    timer ??= setTimeout(tell, Math.max(FIRST_WAIT, lastTold + BETWEEN - Date.now()));
  }

  function hear(message: MessageEvent<string>) {
    const heard = JSON.parse(message.data).NotificationContainer as Notification;
    for (const entry of heard.TimelineEntry ?? []) {
      if (entry.sectionID) gathered.sections.add(entry.sectionID);
      if (entry.itemID) gathered.items.add(entry.itemID);
      waiting = true;
    }
    if (heard.ActivityNotification?.some((a) => a.event !== 'updated' && a.Activity.type.startsWith('library.'))) sectionsChanged = true;
    if (waiting || sectionsChanged) soon();
  }

  function connect() {
    const url = new URL(withToken('/:/websockets/notifications', { filters: 'timeline,activity' }), location.href);
    url.protocol = url.protocol.replace('http', 'ws');
    socket = new WebSocket(url);
    socket.onopen = () => {
      retry = 1000;
      if (!dropped) return;
      dropped = false;
      gathered.everything = waiting = sectionsChanged = true;
      soon();
    };
    socket.onmessage = hear;
    socket.onclose = () => {
      if (stopped) return;
      dropped = true;
      retryTimer = setTimeout(connect, retry);
      retry = Math.min(LONGEST_RETRY, retry * 2);
    };
  }

  const shown = () => !document.hidden && (waiting || sectionsChanged) && soon();
  document.addEventListener('visibilitychange', shown);
  connect();

  return () => {
    stopped = true;
    clearTimeout(timer);
    clearTimeout(retryTimer);
    document.removeEventListener('visibilitychange', shown);
    socket?.close();
  };
}
