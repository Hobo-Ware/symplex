import { type ReactElement, type ReactNode, useState } from 'react';
import { FlatList, useWindowDimensions, View } from 'react-native';
import Animated, { Easing, type SharedValue, useAnimatedStyle, useDerivedValue, useSharedValue, withTiming } from 'react-native-reanimated';
import { stays } from '../lib/pointer';
import { card, gutter, rail, size, tv } from '../look/sizes';
import { GHOST } from './Deck';
import { GLIDE } from './Target';
import { Words } from './Words';

type Props<T> = { title?: string; note?: ReactNode; items: T[]; width: number; gap?: number; keyOf: (item: T) => string; draw: (item: T, at: number, onFocus: () => void, width: number) => ReactElement; start?: number };

const edge = gutter + rail;
const AHEAD = 4;
/** How much of the next card shows past the last whole one, so that a row never ends just short of the screen's edge. */
const PEEK = 0.42;

/** The card width near the wanted one that gives a row of this room that peek. */
export function fitted(room: number, width: number, gap: number) {
  const whole = Math.max(1, Math.round((room - PEEK * width) / (width + gap)));
  return Math.floor((room - whole * gap) / (whole + PEEK));
}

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
      renderItem={({ item, index }) => draw(item, index, () => {}, width)}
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
function FarShelf<T>({ items, width: wanted, gap = card.gap, keyOf, draw, start = 0 }: Props<T>) {
  const window = useWindowDimensions();
  const [across, setAcross] = useState(window.width);
  const width = fitted(across - edge, wanted, gap);
  const step = width + gap;
  const last = Math.max(0, Math.ceil((items.length * step - gap - (across - edge - gutter)) / step) * step);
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
    <View onLayout={(event) => setAcross(event.nativeEvent.layout.width)}>
      <Animated.View style={[{ flexDirection: 'row', gap, paddingLeft: edge }, moving]}>
        {items.slice(0, made).map((item, at) => (
          <Passing key={keyOf(item)} x={at * step} shift={shift}>
            {draw(item, at, () => reach(at), width)}
          </Passing>
        ))}
      </Animated.View>
    </View>
  );
}

// A card leaving its place moves fastest at first, so it is gone within a few frames, before it reaches the menu's icons.
const LEAVES = { duration: 80, easing: Easing.bezier(0, 0, 0.4, 1) };
const RETURNS = { duration: 300, easing: Easing.bezier(0.6, 0, 1, 1) };

function Passing({ x, shift, children }: { x: number; shift: SharedValue<number>; children: ReactNode }) {
  const seen = useDerivedValue(() => (x - shift.value < -1 ? withTiming(GHOST, LEAVES) : withTiming(1, RETURNS)));
  const style = useAnimatedStyle(() => ({ opacity: seen.value }));
  return <Animated.View style={style}>{children}</Animated.View>;
}
