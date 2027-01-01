import { RootNavigationStateContext } from 'expo-router/build/react-navigation/core/RootNavigationStateContext';
import { Component, use } from 'react';

const OUT = 90;
/** Under a closing menu the old page would show again, so it leaves sooner. */
const OUT_UNDER_MENU = 50;
const IN = 160;
const WAITS = 250;
const PICTURE = 100;

type State = { index?: number; routes: { key: string; state?: unknown }[] };

const shown = (state?: State): string => {
  const route = state?.routes[state.index ?? 0];
  return route ? (route.state ? shown(route.state as State) : route.key) : '';
};

let layer: HTMLElement | null = null;
let turn = 0;
let since = 0;

/** What the next page draws the same way: the art behind everything, and a film's last picture. */
const STAYS = 'canvas, [id="scenery"]';

function clear(node: Element, time: number) {
  for (const child of node.children as unknown as HTMLElement[]) {
    if (child.matches(STAYS)) continue;
    if (child.querySelector(STAYS)) clear(child, time);
    else child.animate([{ opacity: getComputedStyle(child).opacity }, { opacity: 0 }], { duration: time, easing: 'ease-out', fill: 'forwards' });
  }
}

/** A menu that both pages have is not copied: the old page goes right under the real one, which closes by itself. */
function underMenu(old: HTMLElement) {
  const menu = Array.from(document.querySelectorAll<HTMLElement>('#root [id="rail"]')).find((node) => !node.closest('[inert], [data-old]') && node.getClientRects().length > 0);
  const copied = old.querySelectorAll('[id="rail"]');
  if (!menu || !copied.length) return false;
  for (const node of copied) node.remove();
  Object.assign(old.style, { position: 'absolute', zIndex: '0' });
  menu.parentElement!.insertBefore(old, menu);
  return true;
}

function keep() {
  if (layer?.isConnected && !layer.style.transition) return layer;
  layer?.remove();
  const root = document.getElementById('root')!;
  const copy = root.cloneNode(true) as HTMLElement;
  copy.removeAttribute('id');
  copy.setAttribute('data-old', '');
  for (const older of copy.querySelectorAll('[data-old]')) older.remove();
  for (const hidden of copy.querySelectorAll('[inert]')) hidden.remove();
  for (const marked of copy.querySelectorAll('[data-tvon]')) marked.removeAttribute('data-tvon');
  for (const picture of copy.querySelectorAll('img')) picture.decoding = 'sync';
  const films = root.querySelectorAll('video');
  copy.querySelectorAll('video').forEach((video, at) => {
    const still = document.createElement('canvas');
    const film = films[at]!;
    still.width = film.videoWidth;
    still.height = film.videoHeight;
    still.style.cssText = video.style.cssText;
    still.className = video.className;
    if (film.videoWidth) still.getContext('2d')!.drawImage(film, 0, 0);
    video.removeAttribute('src');
    video.replaceWith(still);
  });
  for (const player of copy.querySelectorAll('object')) player.remove();
  copy.style.cssText = 'position:fixed;left:0;top:0;width:100%;height:100%;display:flex;flex-direction:column;z-index:9;pointer-events:none;background:#0b0f11';
  document.body.insertBefore(copy, root);
  since = performance.now();
  return (layer = copy);
}

const drawn = () => Array.from(document.querySelectorAll<HTMLImageElement>('#root img')).some((picture) => picture.complete && picture.naturalWidth > 0 && picture.width > PICTURE && !picture.closest('[inert], [data-old]'));

function lift(old: HTMLElement) {
  const mine = ++turn;
  const wait = () => {
    if (mine !== turn || !old.isConnected) return;
    const gone = performance.now() - since;
    if (gone < out || (!drawn() && gone < WAITS)) return void requestAnimationFrame(wait);
    old.style.transition = `opacity ${IN}ms linear`;
    old.style.opacity = '0';
    setTimeout(() => mine === turn && old.remove(), IN + 50);
  };
  const out = underMenu(old) ? OUT_UNDER_MENU : OUT;
  since = performance.now();
  clear(old, out);
  requestAnimationFrame(wait);
}

class Between extends Component<{ page: string }> {
  getSnapshotBeforeUpdate(before: { page: string }) {
    return before.page && before.page !== this.props.page ? keep() : null;
  }

  componentDidUpdate(_: unknown, __: unknown, old: HTMLElement | null) {
    if (old) lift(old);
  }

  render() {
    return null;
  }
}

export function Fade() {
  return <Between page={shown(use(RootNavigationStateContext) as State | undefined)} />;
}
export default Fade;
