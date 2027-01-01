import { type ReactElement, type ReactNode, useState } from 'react';
import { FlatList, useWindowDimensions, View } from 'react-native';
import Animated, { interpolate, type SharedValue, useAnimatedStyle, useSharedValue, withTiming } from 'react-native-reanimated';
import { stays } from '../lib/pointer';
import { card, gutter, rail, size, tv } from '../look/sizes';
import { GHOST } from './Deck';
import { GLIDE } from './Target';
import { Words } from './Words';

type Props<T> = { title?: string; note?: ReactNode; items: T[]; width: number; gap?: number; keyOf: (item: T) => string; draw: (item: T, at: number, onFocus: () => void) => ReactElement; start?: number };

const edge = gutter + rail;
const AHEAD = 4;

export function Shelf<T>({ title, note, ...rest }: Props<T>) {
  return (
    <View style={{ gap: size(10, 28) }}>
      {title ? (
        <View style={{ flexDirection: 'row', alignItems: 'baseline', gap: size(10, 20), paddingLeft: edge, paddingRight: gutter }}>
          <Words size="xl" weight="heading" accessibilityRole="header">{title}</Words>
          {note}
        </View>
      ) : null}
      {tv ? <FarShelf {...rest} /> : <HandShelf {...rest} />}
    </View>
  );
}

function HandShelf<T>({ items, width, gap = card.gap, keyOf, draw, start = 0 }: Props<T>) {
  return (
    <FlatList
      horizontal
      data={items}
      keyExtractor={keyOf}
      renderItem={({ item, index }) => draw(item, index, () => {})}
      getItemLayout={(_, index) => ({ length: width + gap, offset: edge + (width + gap) * index, index })}
      initialScrollIndex={start > 1 ? start : undefined}
      contentContainerStyle={{ gap, paddingLeft: edge, paddingRight: gutter }}
      showsHorizontalScrollIndicator={false}
      initialNumToRender={5}
      windowSize={5}
      decelerationRate="fast"
      keyboardShouldPersistTaps="handled"
      snapToInterval={width + gap}
    />
  );
}

/** The title in use always stands in the same place, and the shelf moves under it until its end comes into view. */
function FarShelf<T>({ items, width, gap = card.gap, keyOf, draw, start = 0 }: Props<T>) {
  const window = useWindowDimensions();
  const step = width + gap;
  const last = Math.max(0, items.length * step - gap - (window.width - edge - gutter));
  const placeOf = (at: number) => Math.min(at * step, last);
  const shift = useSharedValue(placeOf(start));
  const moving = useAnimatedStyle(() => ({ transform: [{ translateX: -shift.value }] }));
  const ahead = Math.ceil(window.width / step) + AHEAD;
  const [made, setMade] = useState(start + ahead);
  const reach = (at: number) => {
    if (!stays()) shift.set(withTiming(placeOf(at), { duration: 360, easing: GLIDE }));
    if (at + ahead > made && made < items.length) setMade(at + ahead * 2);
  };
  return (
    <Animated.View style={[{ flexDirection: 'row', gap, paddingLeft: edge }, moving]}>
      {items.slice(0, made).map((item, at) => (
        <Passing key={keyOf(item)} x={at * step} width={width} shift={shift}>
          {draw(item, at, () => reach(at))}
        </Passing>
      ))}
    </Animated.View>
  );
}

function Passing({ x, width, shift, children }: { x: number; width: number; shift: SharedValue<number>; children: ReactNode }) {
  const style = useAnimatedStyle(() => ({ opacity: interpolate(x - shift.value, [-width * 0.7, -width * 0.05], [GHOST, 1], 'clamp') }));
  return <Animated.View style={style}>{children}</Animated.View>;
}
