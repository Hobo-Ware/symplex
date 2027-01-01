import { useEffect, useRef } from 'react';
import { ScrollView, TVFocusGuideView, View } from 'react-native';
import Animated, { interpolateColor, useAnimatedStyle } from 'react-native-reanimated';
import { palette } from '../look/palette';
import { far, gutter, rail, round, size, tv } from '../look/sizes';
import { type Reach, Target } from './Target';
import { Words } from './Words';

type Pill = { key: string; label: string };

/** A choice of one out of a few, such as the seasons of a show. */
export function Pills({ items, chosen, onChoose, inset = true }: { items: Pill[]; chosen: string; onChoose: (key: string) => void; inset?: boolean }) {
  const scroller = useRef<React.ComponentRef<typeof ScrollView>>(null);
  const places = useRef<Record<string, number>>({});
  const edge = inset ? gutter + rail : 0;
  useEffect(() => {
    const timer = setTimeout(() => scroller.current?.scrollTo({ x: Math.max(0, (places.current[chosen] ?? 0) - edge), animated: true }), 80);
    return () => clearTimeout(timer);
  }, [chosen, edge]);
  return (
    <TVFocusGuideView autoFocus>
      <ScrollView ref={scroller} horizontal showsHorizontalScrollIndicator={false} contentContainerStyle={{ gap: size(8, 16), paddingLeft: edge, paddingRight: inset ? gutter : 0, paddingVertical: tv ? far(8) : 0 }} style={{ flexGrow: 0 }}>
        {items.map((item) => (
          <View key={item.key} onLayout={(event) => (places.current[item.key] = event.nativeEvent.layout.x)}>
            <Target role="tab" label={item.label} state={{ selected: item.key === chosen }} onPress={() => onChoose(item.key)}>
              {(reach) => <Face label={item.label} on={item.key === chosen} reach={reach} />}
            </Target>
          </View>
        ))}
      </ScrollView>
    </TVFocusGuideView>
  );
}

function Face({ label, on, reach }: { label: string; on: boolean; reach: Reach }) {
  const box = useAnimatedStyle(() => ({ backgroundColor: interpolateColor(reach.focus.value, [0, 1], [on ? palette.washStrong : 'rgba(128, 128, 128, 0)', palette.text]) }));
  return (
    <Animated.View style={[{ height: size(36, 62), paddingHorizontal: size(14, 28), borderRadius: round.full, justifyContent: 'center' }, box]}>
      <Words size="s" weight="medium" numberOfLines={1} style={{ color: reach.focused && tv ? palette.bg : on ? palette.accent : palette.soft }}>{label}</Words>
    </Animated.View>
  );
}
