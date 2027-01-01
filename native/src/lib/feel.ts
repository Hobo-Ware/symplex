import type * as Haptics from 'expo-haptics';
import { tv } from '../look/sizes';

const haptics = tv ? null : (require('expo-haptics') as typeof Haptics);

/** A light tick in the hand. Televisions have nothing to shake. */
export const tick = () => void haptics?.selectionAsync();
export const tap = () => void haptics?.impactAsync(haptics.ImpactFeedbackStyle.Light);
