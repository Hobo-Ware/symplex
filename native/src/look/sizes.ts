import { Dimensions, Platform } from 'react-native';

export const tv = Platform.isTV;

const screen = Dimensions.get('screen');
const long = Math.max(screen.width, screen.height);
const short = Math.min(screen.width, screen.height);

export const tablet = !tv && short >= 600;

const TV_CANVAS = 1920;

/** The first number is for a screen in the hand, the second for a television, drawn on a canvas 1920 wide. */
export const size = (hand: number, far: number) => (tv ? (far * long) / TV_CANVAS : hand);

export const far = (n: number) => (n * long) / TV_CANVAS;

export const gutter = size(tablet ? 32 : 20, 80);
export const rail = tv ? far(132) : tablet ? 84 : 0;
export const tabBar = tv || tablet ? 0 : 56;

export const round = { s: size(8, 12), m: size(12, 16), l: size(18, 24), full: 999 };

export const text = {
  xs: size(tablet ? 13 : 12, 24),
  s: size(tablet ? 14 : 13, 26),
  m: size(15, 28),
  l: size(17, 32),
  xl: size(21, 36),
  title: size(tablet ? 44 : 34, 84),
};

export const card = {
  poster: size(tablet ? 148 : 122, 212),
  still: size(tablet ? 300 : 236, 392),
  gap: size(tablet ? 18 : 12, 32),
};
