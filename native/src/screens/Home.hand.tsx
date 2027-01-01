import type { Hub, Item } from '@web/lib/types';
import { Image } from 'expo-image';
import { RefreshControl, StyleSheet, useWindowDimensions, View } from 'react-native';
import Animated, { Extrapolation, interpolate, type SharedValue, useAnimatedScrollHandler, useAnimatedStyle, useSharedValue } from 'react-native-reanimated';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { artOf, logoOf, nameOf } from '../lib/facts';
import { open, picture, play } from '../lib/items';
import { glowOf, softly } from '../look/glow';
import { palette } from '../look/palette';
import { gutter, rail, tabBar, tablet } from '../look/sizes';
import { Button } from '../parts/Button';
import { Facts } from '../parts/Facts';
import { Grain } from '../parts/Grain';
import { Logo } from '../parts/Logo';
import { Words } from '../parts/Words';
import { HubShelf } from '../parts/HubShelf';

export function HandHome({ hubs, large, refreshing, onRefresh }: { hubs: Hub[]; large: Item[]; refreshing: boolean; onRefresh: () => void }) {
  const window = useWindowDimensions();
  const edge = useSafeAreaInsets();
  const across = useSharedValue(0);
  const down = useSharedValue(0);
  const tall = Math.round(Math.min(window.height * (tablet ? 0.62 : 0.68), window.width * 1.5));
  const onAcross = useAnimatedScrollHandler((event) => across.set(event.contentOffset.x / window.width));
  const onDown = useAnimatedScrollHandler((event) => down.set(event.contentOffset.y));
  return (
    <View style={{ flex: 1 }}>
      <View pointerEvents="none" style={StyleSheet.absoluteFill}>
        {large.map((item, n) => <Sheet key={item.ratingKey} item={item} n={n} across={across} down={down} tall={tall} />)}
        <Grain />
      </View>
      <Animated.ScrollView onScroll={onDown} scrollEventThrottle={16} showsVerticalScrollIndicator={false} contentInsetAdjustmentBehavior="never" contentContainerStyle={{ paddingBottom: tabBar + edge.bottom + 28, gap: tablet ? 36 : 28 }} refreshControl={<RefreshControl refreshing={refreshing} onRefresh={onRefresh} progressViewOffset={edge.top} />}>
        {large.length ? (
          <View>
            <Animated.ScrollView horizontal pagingEnabled onScroll={onAcross} scrollEventThrottle={16} showsHorizontalScrollIndicator={false} style={{ height: tall }}>
              {large.map((item, n) => <Front key={item.ratingKey} item={item} n={n} across={across} width={window.width} />)}
            </Animated.ScrollView>
            <Dots count={large.length} across={across} />
          </View>
        ) : <View style={{ height: edge.top + 8 }} />}
        {hubs.map((hub) => <HubShelf key={hub.hubIdentifier} hub={hub} />)}
      </Animated.ScrollView>
    </View>
  );
}

/** One title's artwork on its own page colour. The next one fades in over it exactly as far as the finger has moved. */
function Sheet({ item, n, across, down, tall }: { item: Item; n: number; across: SharedValue<number>; down: SharedValue<number>; tall: number }) {
  const window = useWindowDimensions();
  const glow = glowOf(item.UltraBlurColors);
  const width = tablet ? Math.round(window.width * 0.86) : window.width;
  const sheet = useAnimatedStyle(() => {
    const at = across.value - n;
    return { opacity: n === 0 ? 1 : interpolate(at, [-0.85, -0.1], [0, 1], Extrapolation.CLAMP), display: Math.abs(at) < 1.01 || (n === 0 && at < 1.01) ? 'flex' : 'none' };
  });
  const art = useAnimatedStyle(() => ({
    opacity: interpolate(down.value, [0, tall * 0.85], [1, 0], Extrapolation.CLAMP),
    transform: [{ translateX: (n - across.value) * window.width * 0.12 }, { translateY: down.value > 0 ? -down.value * 0.42 : 0 }, { scale: down.value < 0 ? 1 - down.value / tall : 1 }],
  }));
  return (
    <Animated.View style={[StyleSheet.absoluteFill, { backgroundColor: glow.base }, sheet]}>
      <Animated.View style={[{ position: 'absolute', top: 0, right: 0, width, height: tall, transformOrigin: 'top' }, art]}>
        <Image source={picture(artOf(item), tablet ? width : tall * 1.5, tall)} style={StyleSheet.absoluteFill} contentFit="cover" contentPosition={{ top: '20%', left: '50%' }} transition={260} priority={n ? 'normal' : 'high'} />
        <View style={[StyleSheet.absoluteFill, { left: -1, bottom: -1, experimental_backgroundImage: [softly('to top', glow, 0, 64), softly('to bottom', glow, 0, 20, 0.45), ...(tablet ? [softly('to right', glow, 0, 62)] : [])].join(', ') }]} />
      </Animated.View>
      <View style={[StyleSheet.absoluteFill, { experimental_backgroundImage: glow.spots }]} />
    </Animated.View>
  );
}

function Front({ item, n, across, width }: { item: Item; n: number; across: SharedValue<number>; width: number }) {
  const leaving = useAnimatedStyle(() => ({ opacity: interpolate(Math.abs(across.value - n), [0, 0.55], [1, 0], Extrapolation.CLAMP) }));
  const centred = !tablet;
  const started = !!item.viewOffset;
  return (
    <Animated.View style={[{ width, justifyContent: 'flex-end', alignItems: centred ? 'center' : 'flex-start', paddingLeft: gutter + rail, paddingRight: gutter, paddingBottom: 18, gap: 12 }, leaving]}>
      <Logo url={logoOf(item)} title={nameOf(item)} centred={centred} width={tablet ? 420 : 290} height={tablet ? 150 : 104} />
      <Facts item={item} centred={centred} />
      {tablet ? <Words tone="soft" numberOfLines={3} style={{ maxWidth: 520 }}>{item.summary}</Words> : null}
      <View style={{ flexDirection: 'row', gap: 10, marginTop: 4 }}>
        <Button label={started ? 'Resume' : 'Play'} icon="play" fill main onPress={() => play(item)} />
        <Button label="Details" icon="info" onPress={() => open(item)} />
      </View>
    </Animated.View>
  );
}

function Dots({ count, across }: { count: number; across: SharedValue<number> }) {
  if (count < 2) return null;
  return (
    <View style={{ flexDirection: 'row', justifyContent: tablet ? 'flex-start' : 'center', gap: 6, height: 6, paddingLeft: tablet ? gutter + rail : 0 }} accessible={false}>
      {Array.from({ length: count }, (_, n) => <Dot key={n} n={n} across={across} />)}
    </View>
  );
}

function Dot({ n, across }: { n: number; across: SharedValue<number> }) {
  const style = useAnimatedStyle(() => {
    const near = interpolate(Math.abs(across.value - n), [0, 1], [1, 0], Extrapolation.CLAMP);
    return { width: 6 + near * 12, opacity: 0.34 + near * 0.66 };
  });
  return <Animated.View style={[{ height: 6, borderRadius: 3, backgroundColor: palette.text }, style]} />;
}
