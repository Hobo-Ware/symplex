import { MediaQuery } from 'svelte/reactivity';

export type Theme = 'auto' | 'light' | 'dark';

export const small = new MediaQuery('max-width: 640px');

const light = matchMedia('(prefers-color-scheme: light)');

export const theme = () => (localStorage.getItem('theme') as Theme | null) ?? 'auto';

function show() {
  const wanted = theme();
  const root = document.documentElement.dataset;
  if (wanted === 'auto') delete root.theme;
  else root.theme = wanted;
  root.look = wanted === 'auto' ? (light.matches ? 'light' : 'dark') : wanted;
}

show();
light.addEventListener('change', show);

export function setTheme(value: Theme) {
  if (value === 'auto') localStorage.removeItem('theme');
  else localStorage.setItem('theme', value);
  show();
}
