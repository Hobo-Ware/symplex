import type { ReactNode } from 'react';
import { View } from './View';

export const BlurView = () => null;

export const GestureHandlerRootView = View;
export const GestureDetector = ({ children }: { children: ReactNode }) => children;
const gesture: Record<string, () => unknown> = new Proxy({}, { get: () => () => gesture });
export const Gesture = { Pan: () => gesture };

export const scheduleOnRN = <A extends unknown[]>(run: (...args: A) => void, ...args: A) => run(...args);

/** A set opens no links, and in a browser the page's own address would pass for one. */
export const useLinkingURL = () => null;
export const parse = () => null;
