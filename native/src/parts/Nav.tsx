import { BlurView } from 'expo-blur';
import { useFocusEffect } from 'expo-router';
import { type ComponentRef, type ReactNode, useCallback, useEffect, useRef, useState } from 'react';
import { Platform, StyleSheet, TVFocusGuideView, View } from 'react-native';
import Animated, { interpolateColor, useAnimatedStyle, useSharedValue, withTiming } from 'react-native-reanimated';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { store, useStore } from '../lib/store';
import { palette } from '../look/palette';
import { far, rail, round, size, tabBar, tablet, tv } from '../look/sizes';
import { Icon, type IconName } from './Icon';
import { Mark } from './Mark';
import { GLIDE, type Reach, Target } from './Target';
import { Words } from './Words';

const PLACES: Record<string, { label: string; icon: IconName }> = {
  index: { label: 'Home', icon: 'home' },
  search: { label: 'Search', icon: 'search' },
  library: { label: 'Library', icon: 'library' },
  you: { label: 'Settings', icon: 'settings' },
};

const glass = Platform.OS === 'ios';

type Props = { at: number; names: string[]; go: (name: string) => void };

/** The same four places everywhere: a bar under the thumb on a phone, and a rail at the left on larger screens. */
export function Nav(props: Props) {
  return tv ? <FarRail {...props} /> : tablet ? <Rail {...props} /> : <Bar {...props} />;
}

function Bar({ at, names, go }: Props) {
  const edge = useSafeAreaInsets();
  return (
    <View style={{ position: 'absolute', left: 0, right: 0, bottom: 0, height: tabBar + edge.bottom, paddingBottom: edge.bottom, flexDirection: 'row', backgroundColor: glass ? 'rgba(11, 15, 17, 0.5)' : palette.bg, borderTopWidth: StyleSheet.hairlineWidth, borderColor: palette.line, overflow: 'hidden' }}>
      {glass ? <BlurView tint="dark" intensity={70} style={StyleSheet.absoluteFill} /> : null}
      {names.map((name, n) => (
        <Place key={name} name={name} on={n === at} onPress={() => go(name)} style={{ flex: 1, height: tabBar }} />
      ))}
    </View>
  );
}

function Rail({ at, names, go }: Props) {
  const edge = useSafeAreaInsets();
  return (
    <View style={{ position: 'absolute', left: 0, top: 0, bottom: 0, width: rail, paddingTop: edge.top + 20, alignItems: 'center', gap: 14 }}>
      <Mark size={40} />
      <View style={{ height: 12 }} />
      {names.map((name, n) => (
        <Place key={name} name={name} on={n === at} onPress={() => go(name)} style={{ width: 56, height: 56 }} />
      ))}
    </View>
  );
}

function Place({ name, on, onPress, style }: { name: string; on: boolean; onPress: () => void; style: object }) {
  const place = PLACES[name]!;
  return (
    <Target role="tab" label={place.label} state={{ selected: on }} onPress={onPress} style={[style, { alignItems: 'center', justifyContent: 'center' }]}>
      {() => (
        <View style={{ width: 56, height: 44, alignItems: 'center', justifyContent: 'center' }}>
          <Icon name={place.icon} size={24} color={on ? palette.accent : palette.faint} stroke={on ? 2.2 : 1.8} />
        </View>
      )}
    </Target>
  );
}

type Page = { view: ComponentRef<typeof TVFocusGuideView> | null; name: string };

const page = store<Page>({ view: null, name: '' });
const focusOn = (view: Page['view']) => (view as unknown as { requestTVFocus?: () => void } | null)?.requestTVFocus?.();

/** Keeps the last focused thing on a television page, so that leaving the rail returns to it. */
export function FarPage({ name, children }: { name: string; children: ReactNode }) {
  const view = useRef<ComponentRef<typeof TVFocusGuideView>>(null);
  useFocusEffect(useCallback(() => page.set({ view: view.current, name }), [name]));
  return <TVFocusGuideView ref={view} autoFocus style={{ flex: 1 }}>{children}</TVFocusGuideView>;
}

const OPEN = far(330);
const RETRY = 200;
const TRIES = 25;
const DRIFT = far(18);

// Solid to 420 of the 1920, past the labels, then eased (smoothstep) down to the dimming of the rest of the page.
const SOLID = 420;
const SOFT = 640;
const REST = 0.6;
const STEPS = 8;
const SHADE = `linear-gradient(to right, ${Array.from({ length: STEPS + 1 }, (_, n) => {
  const t = n / STEPS;
  return `rgba(6, 9, 10, ${(1 - (1 - REST) * t * t * (3 - 2 * t)).toFixed(3)}) ${(((SOLID + SOFT * t) / 1920) * 100).toFixed(2)}%`;
}).join(', ')})`;

function FarRail({ at, names, go }: Props) {
  const [open, setOpen] = useState(false);
  const beside = useStore(page, (now) => now.view);
  const shown = useStore(page, (now) => now.name);
  const entering = useRef('');
  const inside = useRef(false);
  useEffect(() => {
    if (!beside || entering.current !== shown) return;
    entering.current = '';
    // tvOS hands the focus back to the rail when it is asked into a page that has nothing to hold it yet.
    let left = Platform.OS === 'ios' ? TRIES : 0;
    const timer = setInterval(() => {
      if (!inside.current || !left--) clearInterval(timer);
      else focusOn(beside);
    }, RETRY);
    const frame = requestAnimationFrame(() => focusOn(beside));
    return () => {
      cancelAnimationFrame(frame);
      clearInterval(timer);
    };
  }, [beside, shown]);
  const enter = (name: string) => {
    if (name === names[at]) return focusOn(beside);
    entering.current = name;
    go(name);
  };
  const wide = useSharedValue(0);
  const slide = (to: boolean) => {
    inside.current = to;
    setOpen(to);
    wide.set(withTiming(to ? 1 : 0, { duration: 280, easing: GLIDE }));
  };
  const shade = useAnimatedStyle(() => ({ opacity: wide.value }));
  const words = useAnimatedStyle(() => ({ opacity: wide.value, transform: [{ translateX: (wide.value - 1) * DRIFT }] }));
  return (
    <>
      <Animated.View nativeID="rail" pointerEvents="none" style={[StyleSheet.absoluteFill, { experimental_backgroundImage: SHADE }, shade]} />
      <TVFocusGuideView nativeID="rail" autoFocus trapFocusUp trapFocusDown trapFocusLeft onFocusEnter={() => slide(true)} onFocusLeave={() => slide(false)} style={{ position: 'absolute', left: 0, top: 0, bottom: 0, width: open ? OPEN + far(40) : rail, justifyContent: 'center', paddingLeft: far(40), gap: far(10) }}>
        <View style={{ position: 'absolute', top: far(64), left: far(54) }}><Mark size={far(56)} /></View>
        {names.map((name, n) => (
          <Target key={name} reachable={open || n === at} role="tab" label={PLACES[name]!.label} state={{ selected: n === at }} lift={1} onPress={() => enter(name)}>
            {(reach) => <FarPlace name={name} on={n === at} reach={reach} words={words} />}
          </Target>
        ))}
      </TVFocusGuideView>
      {open && beside ? <TVFocusGuideView destinations={[beside]} style={{ position: 'absolute', left: OPEN + far(60), top: 0, bottom: 0, width: far(40) }} /> : null}
    </>
  );
}

function FarPlace({ name, on, reach, words }: { name: string; on: boolean; reach: Reach; words: object }) {
  const place = PLACES[name]!;
  const box = useAnimatedStyle(() => ({ backgroundColor: interpolateColor(reach.focus.value, [0, 1], ['rgba(240, 244, 244, 0)', palette.text]) }));
  const ink = reach.focused ? palette.bg : on ? palette.accent : palette.soft;
  return (
    <Animated.View style={[{ width: OPEN, height: size(56, 80), borderRadius: round.full, flexDirection: 'row', alignItems: 'center', gap: far(24), paddingLeft: far(24) }, box]}>
      <Icon name={place.icon} size={far(36)} color={ink} stroke={on ? 2.2 : 1.8} />
      <Animated.View style={words}><Words weight="medium" style={{ color: ink }}>{place.label}</Words></Animated.View>
    </Animated.View>
  );
}
