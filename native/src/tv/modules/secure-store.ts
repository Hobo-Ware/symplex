const PREFIX = 'symplex.';
/** What this run has written, which still answers when a set refuses to keep it. */
const written = new Map<string, string | null>();

export function getItem(key: string): string | null {
  if (written.has(key)) return written.get(key)!;
  try {
    return localStorage.getItem(PREFIX + key);
  } catch {
    return null;
  }
}

export function setItem(key: string, value: string) {
  written.set(key, value);
  try {
    localStorage.setItem(PREFIX + key, value);
  } catch {}
}

function deleteItem(key: string) {
  written.set(key, null);
  try {
    localStorage.removeItem(PREFIX + key);
  } catch {}
}

export const getItemAsync = async (key: string) => getItem(key);
export const setItemAsync = async (key: string, value: string) => setItem(key, value);
export const deleteItemAsync = async (key: string) => deleteItem(key);
