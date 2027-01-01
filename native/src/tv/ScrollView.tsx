import { useImperativeHandle, useLayoutEffect, useRef, useState } from 'react';
import type { ScrollViewProps } from 'react-native-web';
import { scrollers } from './focus';
import { useNode } from './refs';
import { scroller } from './scroller';
import { type Props as ViewProps, View } from './View';

type Props = ScrollViewProps & { ref?: React.Ref<unknown>; children?: React.ReactNode };

export function ScrollView({ ref, style, contentContainerStyle, horizontal, children, showsVerticalScrollIndicator, showsHorizontalScrollIndicator, keyboardShouldPersistTaps, keyboardDismissMode, ...rest }: Props) {
  const inner = useRef<HTMLElement>(null);
  const [outer, set] = useNode<HTMLElement>(undefined, (node) => void scrollers.set(node, scroll.reveal));
  const [scroll] = useState(() => scroller(() => outer.current, () => inner.current, !!horizontal));
  useImperativeHandle(ref, () => ({ scrollTo: ({ x = 0, y = 0, animated = true }) => scroll.to(horizontal ? x : y, animated) }), [scroll, horizontal]);
  useLayoutEffect(scroll.clamp);
  return (
    <View {...(rest as ViewProps)} ref={set} style={[{ flexGrow: 1, flexShrink: 1, overflow: 'hidden', flexDirection: 'column' }, style]}>
      <View ref={inner} style={[horizontal ? { flexDirection: 'row', alignSelf: 'flex-start', minWidth: '100%' } : null, contentContainerStyle]}>{children}</View>
    </View>
  );
}
export default ScrollView;
