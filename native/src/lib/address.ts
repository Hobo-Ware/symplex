export type Params = Record<string, string | number | boolean | undefined | null>;

export function withQuery(path: string, params: Params = {}) {
  const query = Object.entries(params)
    .filter(([, value]) => value !== undefined && value !== null && value !== false && value !== '')
    .map(([key, value]) => `${encodeURIComponent(key)}=${encodeURIComponent(value === true ? '1' : String(value))}`)
    .join('&');
  return query ? `${path}${path.includes('?') ? '&' : '?'}${query}` : path;
}

const DEFAULT_PORT = 32400;

export function tidyAddress(typed: string) {
  const plain = typed.trim().replace(/\/+$/, '');
  if (!plain) return '';
  const full = /^https?:\/\//i.test(plain) ? plain : `http://${plain}`;
  return /^https?:\/\/(\[[^\]]+\]|[^/:]+)$/i.test(full) && !/^https:/i.test(full) ? `${full}:${DEFAULT_PORT}` : full;
}
