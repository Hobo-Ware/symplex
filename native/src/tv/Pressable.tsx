import { type ReactNode, useLayoutEffect, useRef } from 'react';
import type { PressableProps } from 'react-native-web';
import { focus, type Item, items, prefer } from './focus';
import { useNode } from './refs';
import { type Props as ViewProps, View } from './View';

type State = { pressed: boolean; focused: boolean };
type Props = Omit<ViewProps, 'style' | 'children'> &
  Pick<PressableProps, 'onPress' | 'onLongPress' | 'delayLongPress' | 'onPressIn' | 'onPressOut' | 'onFocus' | 'onBlur' | 'disabled' | 'accessibilityState'> & {
    style?: ViewProps['style'] | ((state: State) => ViewProps['style']);
    children?: ReactNode | ((state: State) => ReactNode);
    focusable?: boolean;
    hasTVPreferredFocus?: boolean;
    tvParallaxProperties?: unknown;
    accessibilityRole?: string;
    accessibilityLabel?: string;
    accessibilityHint?: string;
    accessibilityValue?: { text?: string };
  };

const IDLE: State = { pressed: false, focused: false };

export function Pressable({ style, children, onPress, onLongPress, delayLongPress, onPressIn, onPressOut, onFocus, onBlur, focusable = true, disabled, hasTVPreferredFocus, tvParallaxProperties, accessibilityRole, accessibilityLabel, accessibilityHint, accessibilityState, accessibilityValue, ref, ...rest }: Props) {
  const item = useRef<Item>({}).current;
  Object.assign(item, { press: onPress, long: onLongPress, pressIn: onPressIn, pressOut: onPressOut, focus: onFocus, blur: onBlur, delay: delayLongPress, reachable: focusable, disabled: !!disabled, preferred: hasTVPreferredFocus });
  const [node, set] = useNode(ref, (element) => {
    items.set(element, item);
    Object.assign(element, { requestTVFocus: () => focus(element) });
    if (accessibilityRole) element.setAttribute('role', accessibilityRole === 'adjustable' ? 'slider' : accessibilityRole);
  });
  useLayoutEffect(() => {
    if (hasTVPreferredFocus && node.current) prefer(node.current);
  }, [hasTVPreferredFocus]);
  return (
    <View
      {...rest}
      ref={set}
      style={typeof style === 'function' ? style(IDLE) : style}
      dataSet={{ tvf: '' }}
      tabIndex={-1}
      aria-label={accessibilityLabel}
      aria-selected={accessibilityState?.selected}
      aria-busy={accessibilityState?.busy}
      aria-valuetext={accessibilityValue?.text}
    >
      {typeof children === 'function' ? children(IDLE) : children}
    </View>
  );
}
export default Pressable;
