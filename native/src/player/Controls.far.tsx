import { clock, endsAt } from '@web/lib/format';
import { type ComponentRef, useEffect, useRef, useState } from 'react';
import { ActivityIndicator, BackHandler, Platform, Pressable, StyleSheet, TVEventControl, TVFocusGuideView, useTVEventHandler, View } from 'react-native';
import Animated, { FadeIn, FadeOut, interpolateColor, useAnimatedStyle, useDerivedValue, withTiming } from 'react-native-reanimated';
import { palette } from '../look/palette';
import { far, gutter, round } from '../look/sizes';
import { Icon, type IconName } from '../parts/Icon';
import { sheetOpen } from '../parts/Sheet';
import { type Reach, Target } from '../parts/Target';
import { Words } from '../parts/Words';
import { Heading, Line, NextUp, Preview, SKIP_LABEL, Subtitles } from './Parts';
import type { Watch } from './watch';

const SLEEPS = 4200;
const LETS_GO = 750;
const HELD_EVERY = 110;
const QUICK = 420;
const WIDTH = far(1920) - gutter * 2;

/** Ten seconds at first, and longer steps the longer a person keeps going the same way. */
const stepFor = (run: number) => (run < 4 ? 10 : run < 9 ? 30 : run < 20 ? 60 : 180);

export function FarControls({ watch }: { watch: Watch }) {
  const [awake, setAwake] = useState(true);
  const [aim, setAim] = useState<number | null>(null);
  const [zone, setZone] = useState<'line' | 'tools' | 'offer'>('line');
  const sleep = useRef<ReturnType<typeof setTimeout>>(undefined);
  const settle = useRef<ReturnType<typeof setTimeout>>(undefined);
  const held = useRef<ReturnType<typeof setInterval>>(undefined);
  const run = useRef({ count: 0, way: 0, at: 0, aim: null as number | null });
  const line = useRef<ComponentRef<typeof Pressable>>(null);
  const shown = awake || aim !== null || !watch.playing || zone === 'tools';
  const offer = watch.ending && watch.next ? 'next' : watch.marker ? 'skip' : null;

  const backToLine = () => (line.current as unknown as { requestTVFocus?: () => void } | null)?.requestTVFocus?.();

  const wake = () => {
    setAwake(true);
    clearTimeout(sleep.current);
    sleep.current = setTimeout(() => {
      if (sheetOpen()) return wake();
      setAwake(false);
      setZone('line');
      backToLine();
    }, SLEEPS);
  };

  const land = () => {
    clearTimeout(settle.current);
    clearInterval(held.current);
    const target = run.current.aim;
    run.current = { count: 0, way: 0, at: 0, aim: null };
    setAim(null);
    if (target !== null) watch.seek(target);
  };

  const move = (way: number) => {
    const now = run.current;
    const same = now.way === way && Date.now() - now.at < QUICK;
    now.count = same ? now.count + 1 : 0;
    now.way = way;
    now.at = Date.now();
    now.aim = Math.min(watch.length - 1, Math.max(0, (now.aim ?? watch.time) + way * stepFor(now.count)));
    setAim(now.aim);
    wake();
    clearTimeout(settle.current);
    settle.current = setTimeout(land, LETS_GO);
  };
  const hold = (way: number, down: boolean) => {
    clearInterval(held.current);
    if (down) held.current = setInterval(() => steps.current.move(way), HELD_EVERY);
  };
  const steps = useRef({ move, land, wake });
  steps.current = { move, land, wake };

  useTVEventHandler((event) => {
    if (sheetOpen()) return;
    const { eventType, eventKeyAction } = event;
    const web = Platform.OS === 'web';
    if (web && eventType === 'stop') return watch.leave();
    if (eventType === 'playPause' || (web && eventType === (watch.playing ? 'pause' : 'play'))) {
      watch.toggle();
      return wake();
    }
    if (eventType === 'longLeft' || eventType === 'longRight') {
      if (zone === 'line') hold(eventType === 'longLeft' ? -1 : 1, eventKeyAction !== 1);
      return;
    }
    if (eventType === 'rewind' || eventType === 'fastForward') return move(eventType === 'rewind' ? -1 : 1);
    if (['left', 'right', 'up', 'down', 'select'].includes(eventType)) wake();
    if (zone === 'line' && (eventType === 'left' || eventType === 'right')) move(eventType === 'left' ? -1 : 1);
  });

  useEffect(() => {
    TVEventControl.enableTVMenuKey();
    return () => {
      TVEventControl.disableTVMenuKey();
      clearTimeout(sleep.current);
      clearTimeout(settle.current);
      clearInterval(held.current);
    };
  }, []);
  useEffect(wake, [watch.playing, watch.id]);

  useEffect(() => {
    const back = BackHandler.addEventListener('hardwareBackPress', () => {
      if (sheetOpen()) return false;
      if (run.current.aim !== null) {
        run.current.aim = null;
        land();
      } else if (shown && watch.playing) {
        setAwake(false);
        setZone('line');
        backToLine();
      } else watch.leave();
      return true;
    });
    return () => back.remove();
  });

  const seen = useDerivedValue(() => withTiming(shown ? 1 : 0, { duration: shown ? 180 : 320 }));
  const veil = useAnimatedStyle(() => ({ opacity: seen.value }));
  const at = aim ?? watch.time;
  return (
    <View style={StyleSheet.absoluteFill}>
      {watch.waiting ? <View pointerEvents="none" style={[StyleSheet.absoluteFill, { alignItems: 'center', justifyContent: 'center' }]}><ActivityIndicator size="large" color="#fff" /></View> : !watch.playing && aim === null ? <Animated.View entering={FadeIn.duration(160)} exiting={FadeOut.duration(160)} pointerEvents="none" style={[StyleSheet.absoluteFill, { alignItems: 'center', justifyContent: 'center' }]}><Icon name="pause" size={far(120)} color="#fff" fill stroke={1} /></Animated.View> : null}
      <Animated.View pointerEvents="none" style={[StyleSheet.absoluteFill, veil]}>
        <View style={[StyleSheet.absoluteFill, { experimental_backgroundImage: 'linear-gradient(to bottom, rgba(0, 0, 0, 0.5) 0%, rgba(0, 0, 0, 0) 26%, rgba(0, 0, 0, 0) 40%, rgba(0, 0, 0, 0.72) 68%, rgba(0, 0, 0, 0.93) 86%, rgba(0, 0, 0, 0.96) 100%)' }]} />
        <View style={{ position: 'absolute', left: gutter, right: gutter, bottom: far(268) }}>{aim === null ? <Heading item={watch.item} /> : null}</View>
        <View style={{ position: 'absolute', left: gutter, bottom: far(206), width: WIDTH }}>
          {aim !== null ? <Preview watch={watch} aim={aim} width={WIDTH} /> : null}
          <Line watch={watch} aim={aim} active={zone === 'line'} width={WIDTH} />
        </View>
        <View style={{ position: 'absolute', left: gutter, right: gutter, bottom: far(166), flexDirection: 'row', justifyContent: 'space-between' }}>
          <Words size="s" numbers weight="medium" style={{ color: palette.text }}>{clock(at * 1000)}</Words>
          <Words size="s" numbers style={{ color: palette.soft }}>-{clock((watch.length - at) * 1000)} · Ends at {endsAt((watch.length - at) * 1000)}</Words>
        </View>
      </Animated.View>
      <Subtitles lines={aim === null ? watch.lines : []} scale={watch.subtitleSize} lifted={shown ? far(300) : 0} />
      <TVFocusGuideView trapFocusUp={!offer} trapFocusLeft trapFocusRight style={{ position: 'absolute', left: 0, right: 0, bottom: far(190), height: far(70) }}>
        <Pressable ref={line} hasTVPreferredFocus accessibilityRole="adjustable" accessibilityLabel="Position" accessibilityValue={{ text: `${clock(at * 1000)} of ${clock(watch.length * 1000)}` }} tvParallaxProperties={{ enabled: false }} onFocus={() => setZone('line')} onPress={() => (run.current.aim !== null ? land() : watch.toggle())} style={{ flex: 1 }} />
      </TVFocusGuideView>
      <Animated.View style={[{ position: 'absolute', left: gutter, bottom: far(62) }, veil]}>
        <TVFocusGuideView autoFocus trapFocusLeft trapFocusRight trapFocusDown focusable={shown} style={{ flexDirection: 'row', gap: far(16) }}>
          <Tool label="Audio and subtitles" icon="subtitles" onFocus={() => setZone('tools')} onPress={watch.openLanguages} />
          <Tool label={watch.qualityLabel} icon="quality" onFocus={() => setZone('tools')} onPress={watch.openQuality} />
          {watch.chapters.length > 1 ? <Tool label="Chapters" icon="chapters" onFocus={() => setZone('tools')} onPress={watch.openChapters} /> : null}
          {watch.next ? <Tool label="Next episode" icon="next" onFocus={() => setZone('tools')} onPress={() => watch.change(watch.next!)} /> : null}
        </TVFocusGuideView>
      </Animated.View>
      {offer ? (
        <Animated.View key={offer} entering={FadeIn.duration(260)} exiting={FadeOut.duration(180)} style={{ position: 'absolute', right: gutter, bottom: shown ? far(360) : far(90) }}>
          <Target first lift={1.04} label={offer === 'next' ? `Play the next episode, ${watch.next!.title}` : SKIP_LABEL[watch.marker!.type]} onFocus={() => setZone('offer')} onPress={() => { setZone('line'); backToLine(); if (offer === 'next') watch.change(watch.next!); else watch.seek(watch.marker!.endTimeOffset / 1000); }}>
            {(reach) => (offer === 'next' ? <View style={{ padding: far(22), borderRadius: round.l, backgroundColor: palette.float, borderWidth: far(4), borderColor: reach.focused ? palette.text : palette.line }}><NextUp item={watch.next!} left={watch.left} /></View> : <Face label={SKIP_LABEL[watch.marker!.type]} icon="next" reach={reach} open />)}
          </Target>
        </Animated.View>
      ) : null}
    </View>
  );
}

function Tool({ label, icon, onFocus, onPress }: { label: string; icon: IconName; onFocus: () => void; onPress: () => void }) {
  return <Target label={label} lift={1} onFocus={onFocus} onPress={onPress}>{(reach) => <Face label={label} icon={icon} reach={reach} />}</Target>;
}

function Face({ label, icon, reach, open }: { label: string; icon: IconName; reach: Reach; open?: boolean }) {
  const box = useAnimatedStyle(() => ({ backgroundColor: interpolateColor(reach.focus.value, [0, 1], [open ? 'rgba(25, 31, 34, 0.9)' : 'rgba(11, 15, 17, 0.42)', palette.text]), borderColor: interpolateColor(reach.focus.value, [0, 1], [palette.lineStrong, palette.text]) }));
  const ink = reach.focused ? palette.bg : palette.text;
  return (
    <Animated.View style={[{ height: far(76), borderRadius: round.full, borderWidth: far(2.5), flexDirection: 'row', alignItems: 'center', gap: far(14), paddingHorizontal: far(28) }, box]}>
      <Icon name={icon} size={far(32)} color={ink} />
      <Words size="s" weight="medium" style={{ color: ink }}>{label}</Words>
    </Animated.View>
  );
}
