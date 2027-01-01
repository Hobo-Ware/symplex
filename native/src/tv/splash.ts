const GOES = 260;

export const preventAutoHideAsync = async () => {};
export const setOptions = () => {};

export function hide() {
  const mark = document.getElementById('splash');
  if (!mark) return;
  mark.removeAttribute('id');
  mark.style.opacity = '0';
  setTimeout(() => mark.remove(), GOES);
}
