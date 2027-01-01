import { clock, episodeCode } from '@web/lib/format';
import type { Item } from '@web/lib/types';
import { Image } from 'expo-image';
import { View } from 'react-native';
import Animated, { FadeIn, FadeOut, useAnimatedStyle, useDerivedValue, withTiming } from 'react-native-reanimated';
import { artOf, stillOf } from '../lib/facts';
import { palette } from '../look/palette';
import { far, round, size, text, tv } from '../look/sizes';
import { Picture } from '../parts/Picture';
import { Words } from '../parts/Words';
import type { Watch } from './watch';

const SHADOW = { textShadowColor: 'rgba(0, 0, 0, 0.95)', textShadowRadius: size(5, 9), textShadowOffset: { width: 0, height: size(1, 2) } };

export function Subtitles({ lines, scale, lifted }: { lines: string[]; scale: number; lifted: number }) {
  const rise = useDerivedValue(() => withTiming(-lifted, { duration: 220 }));
  const style = useAnimatedStyle(() => ({ transform: [{ translateY: rise.value }] }));
  const tall = size(21, 50) * scale;
  return (
    <Animated.View pointerEvents="none" style={[{ position: 'absolute', left: '10%', right: '10%', bottom: size(26, 76), alignItems: 'center' }, style]}>
      {lines.map((line, n) => (
        <Words key={`${n}${line}`} weight="medium" align="center" allowFontScaling={false} style={[{ color: '#fff', fontSize: tall, lineHeight: tall * 1.28 }, SHADOW]}>{line}</Words>
      ))}
    </Animated.View>
  );
}

export function Heading({ item }: { item?: Item }) {
  if (!item) return null;
  const episode = item.type === 'episode';
  return (
    <View style={{ flexShrink: 1 }}>
      <Words weight="heading" numberOfLines={1} style={{ color: palette.text, fontSize: size(18, 52), lineHeight: size(23, 62) }}>{episode ? item.grandparentTitle : item.title}</Words>
      {episode ? <Words size="s" numberOfLines={1} style={{ color: palette.soft }}>{[episodeCode(item), item.title].filter(Boolean).join(' · ')}</Words> : item.year ? <Words size="s" style={{ color: palette.soft }}>{item.year}</Words> : null}
    </View>
  );
}

const THICK = size(4, 8);
const THICKER = size(7, 20);

/** The line of the film, cut at its chapters. `aim` is where the finger or the remote points before letting go. */
export function Line({ watch, aim, active, width }: { watch: Watch; aim: number | null; active: boolean; width: number }) {
  const { length, time, buffered, chapters } = watch;
  const at = aim ?? time;
  const thick = useDerivedValue(() => withTiming(active ? THICKER : THICK, { duration: 160 }));
  const bar = useAnimatedStyle(() => ({ height: thick.value, borderRadius: thick.value / 2 }));
  const knob = useAnimatedStyle(() => ({ transform: [{ scale: thick.value / THICKER }] }));
  const share = (seconds: number) => (length ? Math.min(1, Math.max(0, seconds / length)) * width : 0);
  const cuts = chapters.filter((chapter) => chapter.startTimeOffset > 1000 && share(chapter.startTimeOffset / 1000) < width - 4);
  const dot = size(15, 44);
  return (
    <View style={{ height: size(24, 40), width, justifyContent: 'center' }}>
      <Animated.View style={[{ width, overflow: 'hidden', backgroundColor: 'rgba(240, 244, 244, 0.24)' }, bar]}>
        <View style={{ position: 'absolute', left: 0, top: 0, bottom: 0, width: share(buffered), backgroundColor: 'rgba(240, 244, 244, 0.26)' }} />
        <View style={{ position: 'absolute', left: 0, top: 0, bottom: 0, width: share(at), backgroundColor: palette.accent }} />
        {cuts.map((chapter) => <View key={chapter.startTimeOffset} style={{ position: 'absolute', left: share(chapter.startTimeOffset / 1000) - 1, top: 0, bottom: 0, width: size(2, 4), backgroundColor: 'rgba(4, 7, 8, 0.85)' }} />)}
      </Animated.View>
      <Animated.View style={[{ position: 'absolute', left: share(at) - dot / 2, width: dot, height: dot, borderRadius: dot / 2, backgroundColor: '#fff' }, knob]} />
    </View>
  );
}

const PICTURE = size(176, 380);
const previewWidth = (watch: Watch) => (watch.previewAt ? PICTURE : size(110, 260));
export const previewLeft = (watch: Watch, aim: number, width: number) => Math.min(width - previewWidth(watch), Math.max(0, (watch.length ? aim / watch.length : 0) * width - previewWidth(watch) / 2));

export function Preview({ watch, aim, width }: { watch: Watch; aim: number; width: number }) {
  const wide = PICTURE;
  const tall = Math.round((wide * 9) / 16);
  const source = watch.previewAt?.(aim);
  const box = previewWidth(watch);
  const x = previewLeft(watch, aim, width);
  const chapter = watch.chapterAt(aim);
  return (
    <Animated.View pointerEvents="none" entering={FadeIn.duration(120)} exiting={FadeOut.duration(120)} style={{ position: 'absolute', bottom: size(34, 60), left: x, width: box, alignItems: 'center', gap: size(5, 10) }}>
      {source ? (
        <View style={{ width: wide, height: tall, borderRadius: round.s, overflow: 'hidden', backgroundColor: '#000', borderWidth: size(1.5, 3), borderColor: 'rgba(240, 244, 244, 0.85)' }}>
          <Image source={source} style={{ flex: 1 }} contentFit="cover" placeholderContentFit="cover" transition={0} />
        </View>
      ) : null}
      <Words weight="strong" numbers align="center" allowFontScaling={false} style={[{ color: '#fff', fontSize: size(15, 36), lineHeight: size(19, 44) }, SHADOW]}>{clock(aim * 1000)}</Words>
      {chapter ? <Words size="xs" align="center" numberOfLines={1} style={[{ color: palette.soft, lineHeight: text.xs * 1.3 }, SHADOW]}>{chapter}</Words> : null}
    </Animated.View>
  );
}

export function NextUp({ item, left }: { item: Item; left: number }) {
  const width = size(136, 300);
  return (
    <View style={{ flexDirection: 'row', gap: size(12, 24), alignItems: 'center' }}>
      <Picture url={stillOf(item)} instead={artOf(item)} width={width} height={Math.round((width * 9) / 16)} radius={round.s} />
      <View style={{ width: size(150, far(360)) }}>
        <Words size="xs" numbers style={{ color: palette.soft }}>{left < 60 ? `Next in ${Math.ceil(left)} s` : 'Next episode'}</Words>
        <Words size={tv ? 'm' : 's'} weight="medium" numberOfLines={2} style={{ color: palette.text }}>{item.title}</Words>
        <Words size="xs" style={{ color: palette.faint }}>{episodeCode(item)}</Words>
      </View>
    </View>
  );
}

export const SKIP_LABEL = { intro: 'Skip intro', credits: 'Skip credits', commercial: 'Skip ads' };
