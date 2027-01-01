import { clock } from '@web/lib/format';
import { VideoAirPlayButton } from 'expo-video';
import { useEffect, useRef, useState } from 'react';
import { ActivityIndicator, Platform, StyleSheet, useWindowDimensions, View } from 'react-native';
import { Gesture, GestureDetector } from 'react-native-gesture-handler';
import Animated, { FadeIn, FadeOut, useAnimatedStyle, useDerivedValue, withTiming } from 'react-native-reanimated';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { scheduleOnRN } from 'react-native-worklets';
import { tap, tick } from '../lib/feel';
import { palette } from '../look/palette';
import { round } from '../look/sizes';
import { Icon, type IconName } from '../parts/Icon';
import { Target } from '../parts/Target';
import { Words } from '../parts/Words';
import { Heading, Line, NextUp, Preview, SKIP_LABEL, Subtitles } from './Parts';
import type { Watch } from './watch';

const SLEEPS = 3200;
const STEP = 10;

export function HandControls({ watch, pip }: { watch: Watch; pip?: () => void }) {
  const window = useWindowDimensions();
  const edge = useSafeAreaInsets();
  const [awake, setAwake] = useState(true);
  const [aim, setAim] = useState<number | null>(null);
  const [nudge, setNudge] = useState<{ by: number; key: number } | null>(null);
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  const chapter = useRef<string>(undefined);
  const shown = awake || aim !== null || !watch.playing;

  const wake = () => {
    setAwake(true);
    clearTimeout(timer.current);
    timer.current = setTimeout(() => setAwake(false), SLEEPS);
  };
  useEffect(() => {
    wake();
    return () => clearTimeout(timer.current);
  }, [watch.playing]);

  const hop = (side: number) => {
    const by = side < 0.36 ? -STEP : side > 0.64 ? STEP : 0;
    if (!by) return watch.toggle();
    watch.jump(by);
    tap();
    setNudge((now) => ({ by: now && Math.sign(now.by) === Math.sign(by) && Date.now() - now.key < 900 ? now.by + by : by, key: Date.now() }));
  };
  useEffect(() => {
    if (!nudge) return;
    const gone = setTimeout(() => setNudge(null), 700);
    return () => clearTimeout(gone);
  }, [nudge]);

  const flip = () => (shown && watch.playing ? setAwake(false) : wake());
  const twice = Gesture.Tap().numberOfTaps(2).maxDelay(240).onEnd((event) => scheduleOnRN(hop, event.x / window.width));
  const once = Gesture.Tap().onEnd(() => scheduleOnRN(flip));
  const taps = Gesture.Exclusive(twice, once);

  const sides = { paddingLeft: Math.max(edge.left, 22), paddingRight: Math.max(edge.right, 22) };
  const width = window.width - sides.paddingLeft - sides.paddingRight;
  const point = (x: number) => {
    const next = Math.min(1, Math.max(0, x / width)) * watch.length;
    const name = watch.chapterAt(next);
    if (name !== chapter.current) tick();
    chapter.current = name;
    setAim(next);
  };
  const drop = (x: number) => {
    watch.seek(Math.min(1, Math.max(0, x / width)) * watch.length);
    setAim(null);
    wake();
  };
  const scrub = Gesture.Pan()
    .minDistance(0)
    .hitSlop({ vertical: 14 })
    .onBegin((event) => scheduleOnRN(point, event.x))
    .onUpdate((event) => scheduleOnRN(point, event.x))
    .onEnd((event) => scheduleOnRN(drop, event.x))
    .onFinalize((_, done) => {
      if (!done) scheduleOnRN(setAim, null);
    });

  const seen = useDerivedValue(() => withTiming(shown ? 1 : 0, { duration: shown ? 160 : 260 }));
  const veil = useAnimatedStyle(() => ({ opacity: seen.value }));
  const at = aim ?? watch.time;
  return (
    <View style={StyleSheet.absoluteFill}>
      <Subtitles lines={watch.lines} scale={watch.subtitleSize} lifted={shown ? 62 : 0} />
      <GestureDetector gesture={taps}><View collapsable={false} style={StyleSheet.absoluteFill} accessible accessibilityRole="button" accessibilityLabel={shown ? 'Hide controls' : 'Show controls'} accessibilityActions={[{ name: 'activate' }]} onAccessibilityAction={flip} /></GestureDetector>
      {nudge ? (
        <Animated.View key={Math.sign(nudge.by)} pointerEvents="none" entering={FadeIn.duration(90)} exiting={FadeOut.duration(260)} style={{ position: 'absolute', top: 0, bottom: 0, [nudge.by < 0 ? 'left' : 'right']: 0, width: '36%', alignItems: 'center', justifyContent: 'center', experimental_backgroundImage: `linear-gradient(to ${nudge.by < 0 ? 'left' : 'right'}, rgba(240, 244, 244, 0), rgba(240, 244, 244, 0.16))` }}>
          <Icon name={nudge.by < 0 ? 'rewind' : 'forward'} size={30} color="#fff" />
          <Words weight="strong" numbers style={{ color: '#fff' }}>{Math.abs(nudge.by)} s</Words>
        </Animated.View>
      ) : null}
      <Animated.View pointerEvents={shown ? 'box-none' : 'none'} style={[StyleSheet.absoluteFill, veil]}>
        <View pointerEvents="none" style={[StyleSheet.absoluteFill, { experimental_backgroundImage: 'linear-gradient(to bottom, rgba(0, 0, 0, 0.66) 0%, rgba(0, 0, 0, 0.36) 28%, rgba(0, 0, 0, 0.36) 58%, rgba(0, 0, 0, 0.78) 100%)' }]} />
        <View pointerEvents="box-none" style={[sides, { flexDirection: 'row', alignItems: 'center', gap: 8, paddingTop: Math.max(edge.top, 14) }]}>
          <Tool label="Close the player" icon="close" onPress={watch.leave} style={{ marginLeft: -10 }} />
          <View style={{ flex: 1 }}><Heading item={watch.item} /></View>
          {Platform.OS === 'ios' ? <VideoAirPlayButton tint="#f0f4f4" activeTint={palette.accent} prioritizeVideoDevices style={{ width: 44, height: 44 }} /> : null}
          {pip ? <Tool label="Picture in picture" icon="pip" onPress={pip} /> : null}
          {watch.chapters.length > 1 ? <Tool label="Chapters" icon="chapters" onPress={watch.openChapters} /> : null}
          <Tool label="Audio and subtitles" icon="subtitles" onPress={watch.openLanguages} />
          <Tool label="Quality and speed" icon="quality" onPress={watch.openQuality} style={{ marginRight: -10 }} />
        </View>
        <View pointerEvents="box-none" style={[StyleSheet.absoluteFill, { flexDirection: 'row', alignItems: 'center', justifyContent: 'center', gap: 54, opacity: aim === null ? 1 : 0 }]}>
          <Tool label="Back 10 seconds" icon="rewind" big onPress={() => { watch.jump(-STEP); wake(); }} />
          {watch.waiting ? <View style={{ width: 76, height: 76, alignItems: 'center', justifyContent: 'center' }}><ActivityIndicator size="large" color="#fff" /></View> : <Tool label={watch.playing ? 'Pause' : 'Play'} icon={watch.playing ? 'pause' : 'play'} huge onPress={() => { watch.toggle(); wake(); }} />}
          <Tool label="Forward 10 seconds" icon="forward" big onPress={() => { watch.jump(STEP); wake(); }} />
        </View>
        <View pointerEvents="box-none" style={[sides, { position: 'absolute', left: 0, right: 0, bottom: Math.max(edge.bottom, 14) }]}>
          <GestureDetector gesture={scrub}>
            <View collapsable={false} accessible accessibilityRole="adjustable" accessibilityLabel="Position" accessibilityValue={{ text: `${clock(at * 1000)} of ${clock(watch.length * 1000)}` }} accessibilityActions={[{ name: 'increment' }, { name: 'decrement' }]} onAccessibilityAction={(event) => watch.jump(event.nativeEvent.actionName === 'increment' ? STEP : -STEP)}>
              {aim !== null ? <Preview watch={watch} aim={aim} width={width} /> : null}
              <Line watch={watch} aim={aim} active={aim !== null} width={width} />
            </View>
          </GestureDetector>
          <View pointerEvents="none" style={{ flexDirection: 'row', justifyContent: 'space-between' }}>
            <Words size="xs" numbers weight="medium" allowFontScaling={false} style={{ color: palette.text }}>{clock(at * 1000)}</Words>
            <Words size="xs" numbers allowFontScaling={false} style={{ color: palette.soft }}>-{clock((watch.length - at) * 1000)}</Words>
          </View>
        </View>
      </Animated.View>
      {watch.ending && watch.next ? (
        <Animated.View entering={FadeIn.duration(240)} exiting={FadeOut.duration(160)} style={{ position: 'absolute', right: sides.paddingRight, bottom: Math.max(edge.bottom, 14) + (shown ? 62 : 8), padding: 12, borderRadius: round.m, backgroundColor: palette.float, flexDirection: 'row', alignItems: 'center', gap: 6 }}>
          <Target label={`Play the next episode, ${watch.next.title}`} onPress={() => watch.change(watch.next!)}>{() => <NextUp item={watch.next!} left={watch.left} />}</Target>
          <Tool label="Stay on this episode" icon="close" onPress={watch.stay} />
        </Animated.View>
      ) : watch.marker ? (
        <Animated.View entering={FadeIn.duration(240)} exiting={FadeOut.duration(160)} style={{ position: 'absolute', right: sides.paddingRight, bottom: Math.max(edge.bottom, 14) + (shown ? 62 : 8) }}>
          <Target label={SKIP_LABEL[watch.marker.type]} onPress={() => watch.seek(watch.marker!.endTimeOffset / 1000)}>
            {() => <View style={{ height: 44, borderRadius: round.full, paddingHorizontal: 20, flexDirection: 'row', alignItems: 'center', gap: 8, backgroundColor: palette.float, borderWidth: 1.5, borderColor: palette.lineStrong }}><Words weight="medium" style={{ color: palette.text }}>{SKIP_LABEL[watch.marker!.type]}</Words><Icon name="next" color={palette.text} /></View>}
          </Target>
        </Animated.View>
      ) : null}
    </View>
  );
}

function Tool({ label, icon, big, huge, onPress, style }: { label: string; icon: IconName; big?: boolean; huge?: boolean; onPress: () => void; style?: object }) {
  const box = huge ? 76 : big ? 60 : 44;
  return (
    <Target label={label} onPress={onPress} style={style}>
      {() => <View style={{ width: box, height: box, alignItems: 'center', justifyContent: 'center' }}><Icon name={icon} size={huge ? 48 : big ? 40 : 23} color="#fff" fill={huge} stroke={huge ? 1.2 : big ? 1.6 : 1.9} />{big ? <Words weight="strong" numbers allowFontScaling={false} style={{ position: 'absolute', color: '#fff', fontSize: 11.5, lineHeight: 14 }}>{STEP}</Words> : null}</View>}
    </Target>
  );
}
