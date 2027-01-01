import { createContext, type ReactNode, use, useEffect, useState } from 'react';
import { Platform, ScrollView, type StyleProp, TVFocusGuideView, View, type ViewStyle } from 'react-native';
import Animated, { useAnimatedStyle, useSharedValue, withTiming } from 'react-native-reanimated';
import { pointing } from '../lib/pointer';
import { tv } from '../look/sizes';
import { GLIDE } from './Target';

export type DeckRow = { key: string; body: ReactNode };

/** Hidden, and yet still a place the remote can move back to. tvOS skips anything fainter than 0.01, a browser does not. */
export const GHOST = Platform.OS === 'web' ? 0 : 0.011;
const MOVES = 420;
const AHEAD = 3;

type Props = { rows: DeckRow[]; anchor?: number; lead?: boolean; gap: number; onRow?: (at: number) => void; style?: StyleProp<ViewStyle>; top?: ReactNode; bottom?: number };

const Active = createContext(true);
export const useActiveRow = () => use(Active);

/**
 * Rows under each other. In the hand it scrolls. On a television the row in use glides to one fixed place, so the eye never has to look for it.
 * With `lead`, the first row stays where it is drawn, such as the top of a title's page.
 */
export function Deck(props: Props) {
  return tv ? <FarDeck {...props} /> : <HandDeck {...props} />;
}

function HandDeck({ rows, gap, style, top, bottom = 0 }: Props) {
  return (
    <ScrollView style={style} contentContainerStyle={{ gap, paddingBottom: bottom }} showsVerticalScrollIndicator={false} contentInsetAdjustmentBehavior="never">
      {top}
      {rows.map((row) => (
        <View key={row.key}>{row.body}</View>
      ))}
    </ScrollView>
  );
}

function FarDeck({ rows, anchor = 0, lead, gap, onRow, style }: Props) {
  const [active, setActive] = useState(0);
  const [places, setPlaces] = useState<Record<string, number>>({});
  const at = Math.min(active, rows.length - 1);
  const [made, setMade] = useState(AHEAD);
  useEffect(() => {
    if (made > at + AHEAD || made >= rows.length) return;
    const timer = setTimeout(() => setMade(at + AHEAD + 1), MOVES);
    return () => clearTimeout(timer);
  }, [at, made, rows.length]);
  const place = places[rows[at]?.key ?? ''] ?? 0;
  const target = lead && at === 0 ? 0 : anchor - place;
  const shift = useSharedValue(target);
  useEffect(() => shift.set(withTiming(target, { duration: MOVES, easing: GLIDE })), [target, shift]);
  const moving = useAnimatedStyle(() => ({ transform: [{ translateY: shift.value }] }));
  return (
    <View style={[{ flex: 1 }, style]}>
      <Animated.View style={[{ gap }, moving]}>
        {rows.slice(0, made).map((row, n) => (
          <Fading key={row.key} gone={n < at} onPlace={(y) => setPlaces((now) => (now[row.key] === y ? now : { ...now, [row.key]: y }))}>
            <TVFocusGuideView
              autoFocus
              trapFocusRight
              onFocusEnter={() => {
                if (pointing()) return;
                setActive(n);
                onRow?.(n);
              }}
            >
              <Active value={n === at}>{row.body}</Active>
            </TVFocusGuideView>
          </Fading>
        ))}
      </Animated.View>
    </View>
  );
}

function Fading({ gone, onPlace, children }: { gone: boolean; onPlace: (y: number) => void; children: ReactNode }) {
  const opacity = useSharedValue(1);
  useEffect(() => opacity.set(withTiming(gone ? GHOST : 1, { duration: gone ? 110 : MOVES, easing: GLIDE })), [gone, opacity]);
  const style = useAnimatedStyle(() => ({ opacity: opacity.value }));
  return (
    <Animated.View style={style} onLayout={(event) => onPlace(event.nativeEvent.layout.y)}>
      {children}
    </Animated.View>
  );
}
