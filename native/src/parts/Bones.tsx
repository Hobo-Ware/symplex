import { useEffect } from 'react';
import { useWindowDimensions, View } from 'react-native';
import Animated, { useAnimatedStyle, useSharedValue, withRepeat, withTiming } from 'react-native-reanimated';
import { palette } from '../look/palette';
import { card, gutter, rail, round, size, text, tv } from '../look/sizes';
import { fitted } from './Shelf';

export function Bone({ width, height, radius = round.s }: { width: number | `${number}%`; height: number; radius?: number }) {
  return <View style={{ width, height, borderRadius: radius, backgroundColor: palette.washStrong }} />;
}

/** Grey stand-ins of the final size, so nothing moves when the real thing arrives. */
export function Breathing({ children, style }: { children: React.ReactNode; style?: object }) {
  const glow = useSharedValue(1);
  useEffect(() => glow.set(withRepeat(withTiming(0.5, { duration: 900 }), -1, true)), [glow]);
  const breathing = useAnimatedStyle(() => ({ opacity: glow.value }));
  return <Animated.View accessibilityLabel="Loading" style={[breathing, style]}>{children}</Animated.View>;
}

export function ShelfBones({ look = 'poster', width: given }: { look?: 'poster' | 'still'; width?: number }) {
  const window = useWindowDimensions();
  const width = given ?? (tv ? fitted(window.width - gutter - rail, card[look], card.gap) : card[look]);
  const height = Math.round(look === 'poster' ? width * 1.5 : (width * 9) / 16);
  return (
    <Breathing style={{ gap: size(12, 24), paddingLeft: gutter + rail, overflow: 'hidden' }}>
      <Bone width={size(150, 300)} height={text.xl} />
      <View style={{ flexDirection: 'row', gap: card.gap }}>
        {Array.from({ length: tv ? 8 : 5 }, (_, n) => <Bone key={n} width={width} height={height} radius={round.m} />)}
      </View>
    </Breathing>
  );
}
