import { useRef } from 'react';
import { type Guide, guides, into } from './focus';
import { useNode } from './refs';
import { type Props as ViewProps, View } from './View';

type Props = ViewProps & {
  autoFocus?: boolean;
  destinations?: (unknown | null)[];
  trapFocusUp?: boolean;
  trapFocusDown?: boolean;
  trapFocusLeft?: boolean;
  trapFocusRight?: boolean;
  onFocusEnter?: () => void;
  onFocusLeave?: () => void;
  focusable?: boolean;
};

export function TVFocusGuideView({ autoFocus, destinations, trapFocusUp, trapFocusDown, trapFocusLeft, trapFocusRight, onFocusEnter, onFocusLeave, focusable, ref, ...rest }: Props) {
  const guide = useRef<Guide>({ trap: {} }).current;
  Object.assign(guide, { autoFocus, destinations: destinations as Guide['destinations'], trap: { up: trapFocusUp, down: trapFocusDown, left: trapFocusLeft, right: trapFocusRight }, enter: onFocusEnter, leave: onFocusLeave, focusable });
  const [, set] = useNode(ref, (node) => {
    guides.set(node, guide);
    Object.assign(node, { requestTVFocus: () => into(node) });
    return () => void guides.delete(node);
  });
  return <View {...rest} ref={set} dataSet={{ tvg: '', tvb: destinations?.length ? '' : undefined }} />;
}
