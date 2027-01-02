import { clock, endsAt } from '@web/lib/format';
import { type ComponentRef, type Ref, useEffect, useRef, useState } from 'react';
import { ActivityIndicator, BackHandler, Platform, Pressable, StyleSheet, TVEventControl, TVFocusGuideView, useTVEventHandler, View } from 'react-native';
import Animated, { FadeIn, FadeOut, interpolateColor, useAnimatedStyle, useDerivedValue, withTiming } from 'react-native-reanimated';
import { palette } from '../look/palette';
import { far, gutter, round } from '../look/sizes';
import { Icon, type IconName } from '../parts/Icon';
import { sheetOpen } from '../parts/Sheet';
import { type Reach, Target } from '../parts/Target';
import { Words } from '../parts/Words';
import { useMouse } from './mouse';
import { Heading, Line, NextUp, Preview, previewLeft, SKIP_LABEL, Subtitles } from './Parts';
import { scrubSpeed } from './scrub';
import type { Watch } from './watch';

const SLEEPS = 4200;
const LETS_GO = 750;
const HELD_EVERY = 110;
const TAP = 10;
/** A media key that is held repeats faster than a thumb can press. */
const REPEATS = 250;
/** Holding a key never ends the film by itself. */
const SHORT_OF_END = 10;
const DARKENS = 500;
/** What the title rises by so the time above the line, or the picture with it, passes under. */
const LIFT_TIME = far(96);
const LIFT_PICTURE = far(320);
const WIDTH = far(1920) - gutter * 2;
const appleTV = Platform.OS === 'ios';

export function FarControls({ watch }: { watch: Watch }) {
  const [awake, setAwake] = useState(true);
  const [aim, setAim] = useState<number | null>(null);
  const [zone, setZone] = useState<'line' | 'tools' | 'offer'>('line');
  const sleep = useRef<ReturnType<typeof setTimeout>>(undefined);
  const settle = useRef<ReturnType<typeof setTimeout>>(undefined);
  const held = useRef<ReturnType<typeof setInterval>>(undefined);
  const run = useRef({ aim: null as number | null, way: 0, since: 0, at: 0 });
  const [titleWidth, setTitleWidth] = useState(0);
  const line = useRef<ComponentRef<typeof Pressable>>(null);
  const tool = useRef<ComponentRef<typeof View>>(null);
  const shown = !watch.over && (awake || aim !== null || !watch.playing || zone === 'tools');
  const offer = watch.over ? null : watch.ending && watch.next ? 'next' : watch.marker ? 'skip' : null;

  const focusOn = (view: unknown) => (view as { requestTVFocus?: () => void } | null)?.requestTVFocus?.();
  const backToLine = () => focusOn(line.current);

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
    run.current.aim = null;
    setAim(null);
    if (target !== null) watch.seek(target);
  };

  const move = (way: number, by = TAP, end = watch.length - 1) => {
    const now = run.current;
    const from = now.aim ?? watch.time;
    now.aim = way > 0 ? Math.min(from + by, Math.max(from, end)) : Math.max(0, from - by);
    setAim(now.aim);
    wake();
    clearTimeout(settle.current);
    settle.current = setTimeout(land, LETS_GO);
  };
  const carry = (way: number, since: number, last: number) => {
    const now = Date.now();
    move(way, (scrubSpeed((now - since) / 1000, watch.length) * (now - last)) / 1000, watch.length - SHORT_OF_END);
    return now;
  };
  const hold = (way: number, down: boolean) => {
    clearInterval(held.current);
    if (!down) return;
    const since = Date.now();
    let last = since;
    held.current = setInterval(() => (last = steps.current.carry(way, since, last)), HELD_EVERY);
  };
  const wind = (way: number) => {
    const key = run.current;
    const now = Date.now();
    if (key.way === way && now - key.at < REPEATS) return void (key.at = carry(way, key.since, key.at));
    Object.assign(key, { way, since: now, at: now });
    move(way);
  };
  const steps = useRef({ carry, wake });
  steps.current = { carry, wake };

  const pointed = useMouse(gutter, WIDTH, () => !watch.over && steps.current.wake(), () => {
    watch.toggle();
    wake();
  });

  const press = () => {
    const at = pointed();
    if (at !== null && shown) {
      run.current.aim = null;
      land();
      watch.seek(at * watch.length);
      wake();
    } else if (run.current.aim !== null) land();
    else watch.toggle();
  };

  useTVEventHandler((event) => {
    if (sheetOpen()) return;
    const { eventType, eventKeyAction } = event;
    const web = Platform.OS === 'web';
    if (web && eventType === 'stop') return watch.leave();
    if (watch.over) return;
    if (eventType === 'playPause' || (web && eventType === (watch.playing ? 'pause' : 'play'))) {
      watch.toggle();
      return wake();
    }
    if (eventType === 'longLeft' || eventType === 'longRight') {
      if (zone === 'line') hold(eventType === 'longLeft' ? -1 : 1, eventKeyAction !== 1);
      return;
    }
    if (eventType === 'rewind' || eventType === 'fastForward') return wind(eventType === 'rewind' ? -1 : 1);
    if (['left', 'right', 'up', 'down', 'select'].includes(eventType)) wake();
    // tvOS drops the focus somewhere unseen when down is pressed while the buttons are faded out.
    if (appleTV && zone === 'line' && eventType === 'down') focusOn(shown ? tool.current : line.current);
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
  const covered = aim !== null && previewLeft(watch, aim, WIDTH) < titleWidth + far(40);
  const there = useRef(shown);
  const rise = useDerivedValue(() => withTiming(covered ? (watch.previewAt ? -LIFT_PICTURE : -LIFT_TIME) : 0, { duration: there.current ? 180 : 0 }));
  useEffect(() => void (there.current = shown), [shown]);
  const title = useAnimatedStyle(() => ({ transform: [{ translateY: rise.value }] }));
  const dark = useDerivedValue(() => withTiming(watch.over ? 1 : 0, { duration: watch.over ? DARKENS : 0 }));
  const night = useAnimatedStyle(() => ({ opacity: dark.value }));
  return (
    <View style={StyleSheet.absoluteFill}>
      <Animated.View pointerEvents="none" style={[StyleSheet.absoluteFill, { backgroundColor: '#000' }, night]} />
      {watch.waiting && !watch.over ? <View pointerEvents="none" style={[StyleSheet.absoluteFill, { alignItems: 'center', justifyContent: 'center' }]}><ActivityIndicator size="large" color="#fff" /></View> : !watch.playing && !watch.over && aim === null ? <Animated.View entering={FadeIn.duration(160)} exiting={FadeOut.duration(160)} pointerEvents="none" style={[StyleSheet.absoluteFill, { alignItems: 'center', justifyContent: 'center' }]}><Icon name="pause" size={far(120)} color="#fff" fill stroke={1} /></Animated.View> : null}
      <Animated.View pointerEvents="none" style={[StyleSheet.absoluteFill, veil]}>
        <View style={[StyleSheet.absoluteFill, { experimental_backgroundImage: 'linear-gradient(to bottom, rgba(0, 0, 0, 0.5) 0%, rgba(0, 0, 0, 0) 26%, rgba(0, 0, 0, 0) 40%, rgba(0, 0, 0, 0.72) 68%, rgba(0, 0, 0, 0.93) 86%, rgba(0, 0, 0, 0.96) 100%)' }]} />
        <Animated.View style={[{ position: 'absolute', left: gutter, right: gutter, bottom: far(268), alignItems: 'flex-start' }, title]}>
          <View onLayout={(event) => setTitleWidth(event.nativeEvent.layout.width)} style={{ maxWidth: '100%' }}>
            <Heading item={watch.item} />
          </View>
        </Animated.View>
        <View style={{ position: 'absolute', left: gutter, bottom: far(206), width: WIDTH }}>
          {aim !== null ? <Preview watch={watch} aim={aim} width={WIDTH} /> : null}
          <Line watch={watch} aim={aim} active={zone === 'line'} width={WIDTH} />
        </View>
        <View style={{ position: 'absolute', left: gutter, right: gutter, bottom: far(166), flexDirection: 'row', justifyContent: 'space-between' }}>
          <Words size="s" numbers weight="medium" style={{ color: palette.text }}>{clock(at * 1000)}</Words>
          <Words size="s" numbers style={{ color: palette.soft }}>-{clock((watch.length - at) * 1000)} · Ends at {endsAt((watch.length - at) * 1000)}</Words>
        </View>
      </Animated.View>
      <Subtitles lines={aim === null && !watch.over ? watch.lines : []} scale={watch.subtitleSize} lifted={shown ? far(300) : 0} />
      <TVFocusGuideView trapFocusUp={!offer} trapFocusLeft trapFocusRight style={{ position: 'absolute', left: 0, right: 0, bottom: far(190), height: far(70) }}>
        <Pressable ref={line} hasTVPreferredFocus accessibilityRole="adjustable" accessibilityLabel="Position" accessibilityValue={{ text: `${clock(at * 1000)} of ${clock(watch.length * 1000)}` }} tvParallaxProperties={{ enabled: false }} onFocus={() => setZone('line')} onPress={press} style={{ flex: 1 }} />
      </TVFocusGuideView>
      <Animated.View style={[{ position: 'absolute', left: gutter, bottom: far(62) }, veil]}>
        <TVFocusGuideView autoFocus trapFocusLeft trapFocusRight trapFocusDown focusable={shown} style={{ flexDirection: 'row', gap: far(16) }}>
          <Tool ref={tool} label="Audio and subtitles" icon="subtitles" onFocus={() => setZone('tools')} onPress={watch.openLanguages} />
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

function Tool({ ref, label, icon, onFocus, onPress }: { ref?: Ref<ComponentRef<typeof View>>; label: string; icon: IconName; onFocus: () => void; onPress: () => void }) {
  return <Target ref={ref} label={label} lift={1} onFocus={onFocus} onPress={onPress}>{(reach) => <Face label={label} icon={icon} reach={reach} />}</Target>;
}

function Face({ label, icon, reach, open }: { label: string; icon: IconName; reach: Reach; open?: boolean }) {
  const box = useAnimatedStyle(() => ({ backgroundColor: interpolateColor(reach.focus.value, [0, 1], [open ? 'rgba(25, 31, 34, 0.9)' : 'rgba(11, 15, 17, 0.42)', palette.text]), borderColor: interpolateColor(reach.focus.value, [0, 1], [palette.lineStrong, palette.text]) }));
  const ink = reach.focused ? palette.bg : palette.text;
  return (
    <Animated.View style={[{ height: far(76), borderRadius: round.full, borderWidth: far(2.5), flexDirection: 'row', alignItems: 'center', gap: far(14), paddingHorizontal: far(28) }, box]}>
      <Icon name={icon} size={far(32)} color={ink} />
      <Words size="s" weight="medium" numberOfLines={1} style={{ color: ink, flexShrink: 0 }}>{label}</Words>
    </Animated.View>
  );
}
