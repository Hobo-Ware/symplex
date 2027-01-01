import { useEffect } from 'react';
import { View } from 'react-native';
import Animated, { FadeInDown, FadeOutDown } from 'react-native-reanimated';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { palette } from '../look/palette';
import { gutter, round, size, tabBar, tv } from '../look/sizes';
import { store, useStore } from '../lib/store';
import { Words } from './Words';

const note = store<{ text: string; at: number }>({ text: '', at: 0 });
const STAYS = 3200;

export function toast(text: string) {
  note.set({ text, at: Date.now() });
}

export function Toasts() {
  const edge = useSafeAreaInsets();
  const { text, at } = useStore(note, (now) => now);
  useEffect(() => {
    if (!text) return;
    const timer = setTimeout(() => note.set({ text: '' }), STAYS);
    return () => clearTimeout(timer);
  }, [text, at]);
  return (
    <View pointerEvents="none" style={{ position: 'absolute', left: gutter, right: gutter, bottom: (tv ? gutter * 0.7 : edge.bottom + 14) + tabBar, alignItems: 'center' }}>
      {text ? (
        <Animated.View key={at} entering={FadeInDown.duration(240)} exiting={FadeOutDown.duration(180)} accessibilityLiveRegion="polite" style={{ maxWidth: size(460, 1000), backgroundColor: palette.float, borderRadius: round.m, borderWidth: 1, borderColor: palette.line, paddingHorizontal: size(16, 32), paddingVertical: size(11, 20) }}>
          <Words size="s" weight="medium" align="center">{text}</Words>
        </Animated.View>
      ) : null}
    </View>
  );
}
