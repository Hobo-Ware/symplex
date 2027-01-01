import type { Colors } from '@web/lib/types';
import { Image } from 'expo-image';
import { useEffect, useRef, useState } from 'react';
import { StyleSheet, useWindowDimensions, View } from 'react-native';
import Animated, { useAnimatedStyle, useSharedValue, withTiming } from 'react-native-reanimated';
import { glowOf, softly } from '../look/glow';
import { palette } from '../look/palette';
import { tablet, tv } from '../look/sizes';
import { picture } from '../lib/items';
import { Grain } from './Grain';
import { GLIDE } from './Target';

export type Scene = { url?: string; colors?: Colors };
type Layer = Scene & { key: number };

const wide = tv || tablet;
const ARRIVES = tv ? 620 : 420;
const PATIENCE = 900;

/** The artwork of a title, which melts into a page colour taken from that same artwork. */
export function Backdrop({ url, colors, share = wide ? 1 : 0.62, quiet }: Scene & { share?: number; quiet?: boolean }) {
  const [layers, setLayers] = useState<Layer[]>([{ key: 0, url, colors }]);
  const count = useRef(0);
  const top = layers.at(-1)!;
  if (top.url !== url || top.colors?.topLeft !== colors?.topLeft) {
    setLayers([...layers.slice(-2), { key: top.key + 1, url, colors }]);
  }
  count.current = top.key;
  return (
    <View nativeID="scenery" pointerEvents="none" style={StyleSheet.absoluteFill}>
      {layers.map((layer, at) => (
        <Sheet key={layer.key} layer={layer} share={share} quiet={quiet} instant={at === 0 && layer.key === 0} onThere={() => setLayers((now) => now.filter((other) => other.key >= layer.key))} />
      ))}
    </View>
  );
}

function Sheet({ layer, share, quiet, instant, onThere }: { layer: Layer; share: number; quiet?: boolean; instant: boolean; onThere: () => void }) {
  const window = useWindowDimensions();
  const glow = glowOf(layer.colors);
  const shown = useSharedValue(instant ? 1 : 0);
  const settled = useRef(false);
  const [late, setLate] = useState(false);
  const settle = () => {
    if (settled.current) return;
    settled.current = true;
    shown.set(withTiming(1, { duration: ARRIVES, easing: GLIDE }));
    setTimeout(onThere, ARRIVES + 60);
  };
  useEffect(() => {
    if (!layer.url) return settle();
    const timer = setTimeout(() => {
      setLate(true);
      settle();
    }, PATIENCE);
    return () => clearTimeout(timer);
  }, []);
  const sheet = useAnimatedStyle(() => ({ opacity: shown.value }));
  const width = wide ? window.width * 0.8 : window.width;
  const height = wide ? Math.min(window.height, (width * 9) / 16) : window.height * share;
  const source = picture(layer.url, width, height);
  const over = wide
    ? [softly('to right', glow, quiet ? 0 : 6, quiet ? 78 : 72, 1), softly('to top', glow, 0, 52, 1), ...(quiet ? [`linear-gradient(${glow.fade(0.22)}, ${glow.fade(0.22)})`] : [])]
    : [softly('to top', glow, 0, 66, 1), softly('to bottom', glow, 0, 22, 0.5)];
  return (
    <Animated.View renderToHardwareTextureAndroid style={[StyleSheet.absoluteFill, { backgroundColor: glow.base }, sheet]}>
      {source ? (
        <View style={{ position: 'absolute', top: 0, right: 0, width, height }}>
          <Image source={source} style={StyleSheet.absoluteFill} contentFit="cover" contentPosition={{ top: '25%', left: '50%' }} onLoad={settle} onError={settle} transition={late ? ARRIVES : 0} priority="high" cachePolicy="memory-disk" />
          <View style={[StyleSheet.absoluteFill, { left: -1, bottom: -1, experimental_backgroundImage: over.join(', ') }]} />
        </View>
      ) : null}
      <View style={[StyleSheet.absoluteFill, { experimental_backgroundImage: glow.spots }]} />
      <Grain />
    </Animated.View>
  );
}
