const BASE = '/web';
const SHORT_FOR_TYPING: Record<string, string> = { '/tv': '/settings/connect' };

function read() {
  const path = location.pathname.startsWith(BASE) ? location.pathname.slice(BASE.length) : location.pathname;
  return { path: path === '' || path === '/index.html' ? '/' : (SHORT_FOR_TYPING[path] ?? path), query: new URLSearchParams(location.search) };
}

const first = read();
export const route = $state({ path: first.path, query: first.query, opened: 0 });

const scrolls = new Map<number, number>();
const strips = new Map<string, number>();
let visit = (history.state?.visit as number | undefined) ?? 0;
let newest = visit;
history.replaceState({ visit }, '');
history.scrollRestoration = 'manual';

export function stripMemory(name: string) {
  const key = `${visit} ${name}`;
  return { left: strips.get(key) ?? 0, keep: (left: number) => strips.set(key, left) };
}

function settle(top: number) {
  let tries = 40;
  const step = () => {
    window.scrollTo(0, top);
    if (Math.abs(window.scrollY - top) > 2 && tries-- > 0) requestAnimationFrame(step);
  };
  requestAnimationFrame(step);
}

function apply(top: number) {
  const now = read();
  const change = () => {
    route.path = now.path;
    route.query = now.query;
    route.opened++;
  };
  change();
  settle(top);
}

export function href(path: string) {
  return BASE + path;
}

export function go(path: string, options: { replace?: boolean; keepScroll?: boolean } = {}) {
  scrolls.set(visit, window.scrollY);
  if (options.replace) {
    history.replaceState({ visit }, '', href(path));
  } else {
    visit = ++newest;
    history.pushState({ visit }, '', href(path));
  }
  if (options.keepScroll) {
    const now = read();
    route.path = now.path;
    route.query = now.query;
    return;
  }
  apply(0);
}

export function back(fallback = '/') {
  if (visit > 0) history.back();
  else go(fallback, { replace: true });
}

window.addEventListener('popstate', (event) => {
  scrolls.set(visit, window.scrollY);
  visit = event.state?.visit ?? 0;
  apply(scrolls.get(visit) ?? 0);
});

document.addEventListener('click', (event) => {
  if (event.defaultPrevented || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
  const link = (event.target as Element).closest?.('a[href]') as HTMLAnchorElement | null;
  if (!link || link.target || link.hasAttribute('download') || link.origin !== location.origin || !link.pathname.startsWith(BASE)) return;
  event.preventDefault();
  go(link.pathname.slice(BASE.length) + link.search);
});

export function setQuery(changes: Record<string, string | null>) {
  const next = new URLSearchParams(route.query);
  for (const [key, value] of Object.entries(changes)) {
    if (value === null || value === '') next.delete(key);
    else next.set(key, value);
  }
  const text = next.toString();
  go(route.path + (text ? `?${text}` : ''), { replace: true, keepScroll: true });
}
