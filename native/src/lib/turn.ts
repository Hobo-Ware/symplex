import type * as Turning from 'expo-screen-orientation';
import { tablet, tv } from '../look/sizes';

const turning = tv ? null : (require('expo-screen-orientation') as typeof Turning);

/** A phone holds pages upright and films sideways. Tablets turn as they are held. */
export function turnFor(what: 'film' | 'pages') {
  if (!turning || tablet) return;
  void turning.lockAsync(what === 'film' ? turning.OrientationLock.LANDSCAPE : turning.OrientationLock.PORTRAIT_UP).catch(() => {});
}
