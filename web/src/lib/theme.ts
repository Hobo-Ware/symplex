export type Theme = 'auto' | 'light' | 'dark';

export const theme = () => (localStorage.getItem('theme') as Theme | null) ?? 'auto';

export function setTheme(value: Theme) {
  if (value === 'auto') {
    localStorage.removeItem('theme');
    delete document.documentElement.dataset.theme;
  } else {
    localStorage.setItem('theme', value);
    document.documentElement.dataset.theme = value;
  }
}
