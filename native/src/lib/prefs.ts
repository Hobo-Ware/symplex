import * as SecureStore from 'expo-secure-store';
import { store } from './store';

type Prefs = { quality: string; subtitleSize: number; autoplay: boolean };

const KEY = 'preferences';
const FIRST: Prefs = { quality: '', subtitleSize: 1, autoplay: true };

function saved(): Partial<Prefs> {
  try {
    return JSON.parse(SecureStore.getItem(KEY) ?? '{}') as Partial<Prefs>;
  } catch {
    return {};
  }
}

export const prefs = store<Prefs>({ ...FIRST, ...saved() });

export function setPrefs(next: Partial<Prefs>) {
  prefs.set(next);
  SecureStore.setItem(KEY, JSON.stringify(prefs.get()));
}
