import { type ReactNode, useEffect, useState } from 'react';
import { BackHandler, Modal, Platform, ScrollView, TVFocusGuideView, useWindowDimensions, View } from 'react-native';
import { Gesture, GestureDetector, GestureHandlerRootView } from 'react-native-gesture-handler';
import Animated, { interpolateColor, useAnimatedStyle, useSharedValue, withTiming } from 'react-native-reanimated';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { scheduleOnRN } from 'react-native-worklets';
import { palette } from '../look/palette';
import { far, round, size, tablet, tv } from '../look/sizes';
import { store, useStore } from '../lib/store';
import { Icon, type IconName } from './Icon';
import { GLIDE, type Reach, Target } from './Target';
import { Words } from './Words';

export type Entry = { heading: string } | { label: string; note?: string; icon?: IconName; on?: boolean; more?: boolean; danger?: boolean; run: () => unknown };
type Open = { title: string; note?: string; body?: ReactNode; entries: Entry[] };
type Level = { open: Open; row: number };

const sheet = store<{ open: Open | null; leaving: boolean; under: Level[]; row?: number; again: number }>({ open: null, leaving: false, under: [], again: 0 });
const COMES = 300;
const GOES = 200;
const WIDE = size(440, 680);
const appleTV = tv && Platform.OS === 'ios';

let deeper: Level | null = null;

export function openSheet(open: Open) {
  const from = deeper;
  deeper = null;
  if (!from) return sheet.set({ open, leaving: false, under: [], row: undefined });
  const now = sheet.get();
  if (now.open === from.open && !now.leaving) sheet.set({ open, under: [...now.under, from], row: undefined });
}
export const closeSheet = () => sheet.set({ leaving: true });
export const sheetOpen = () => !!sheet.get().open;

async function goDeeper(from: Level, run: () => unknown) {
  deeper = from;
  await run();
  if (deeper === from) deeper = null;
}

function back() {
  const { under, again } = sheet.get();
  const last = under[under.length - 1];
  // tvOS has already taken the modal down when it asks to close it, so the level above needs a new one.
  if (last) sheet.set({ open: last.open, row: last.row, under: under.slice(0, -1), again: appleTV ? again + 1 : again });
  else closeSheet();
}

/** One list of choices. It rises from the bottom in the hand and slides in from the right on a television. */
export function Sheet() {
  const { open, leaving, under, row, again } = useStore(sheet, (now) => now);
  const window = useWindowDimensions();
  const edge = useSafeAreaInsets();
  const shown = useSharedValue(0);
  const dragged = useSharedValue(0);
  const [height, setHeight] = useState(window.height);

  useEffect(() => {
    if (!open) return;
    if (!leaving) {
      dragged.set(0);
      shown.set(withTiming(1, { duration: COMES, easing: GLIDE }));
      return;
    }
    shown.set(withTiming(0, { duration: GOES, easing: GLIDE }));
    const timer = setTimeout(() => sheet.set({ open: null, leaving: false, under: [], row: undefined }), GOES);
    return () => clearTimeout(timer);
  }, [open, leaving]);

  useEffect(() => {
    if (!open) return;
    const held = BackHandler.addEventListener('hardwareBackPress', () => {
      back();
      return true;
    });
    return () => held.remove();
  }, [open]);

  const veil = useAnimatedStyle(() => ({ opacity: shown.value }));
  const side = tv;
  const panel = useAnimatedStyle(() => ({ transform: side ? [{ translateX: (1 - shown.value) * WIDE }] : [{ translateY: (1 - shown.value) * height + Math.max(0, dragged.value) }] }));
  const pull = Gesture.Pan()
    .enabled(!tv)
    .activeOffsetY(8)
    .onUpdate((event) => dragged.set(event.translationY))
    .onEnd((event) => {
      if (event.translationY > 90 || event.velocityY > 700) scheduleOnRN(closeSheet);
      else dragged.set(withTiming(0, { duration: 200 }));
    });

  if (!open) return null;
  const chosen = row ?? open.entries.findIndex((entry) => 'run' in entry && entry.on);
  const first = chosen >= 0 ? chosen : open.entries.findIndex((entry) => 'run' in entry);
  const centred = !side && (tablet || window.width > 600);
  return (
    <Modal key={again} transparent visible animationType="none" onRequestClose={back} statusBarTranslucent navigationBarTranslucent supportedOrientations={['portrait', 'landscape']}>
      <GestureHandlerRootView style={{ flex: 1, flexDirection: side ? 'row' : 'column', justifyContent: 'flex-end', alignItems: centred ? 'center' : undefined }}>
        <Animated.View style={[{ position: 'absolute', inset: 0, backgroundColor: 'rgba(4, 7, 8, 0.6)' }, veil]}>{tv ? null : <View style={{ flex: 1 }} onTouchEnd={closeSheet} accessibilityRole="button" accessibilityLabel="Close" />}</Animated.View>
        <Animated.View
          onLayout={(event) => setHeight(event.nativeEvent.layout.height)}
          style={[
            { backgroundColor: palette.raise, borderColor: palette.line },
            side
              ? { width: WIDE, height: '100%', borderLeftWidth: 1, paddingTop: size(0, 60), paddingHorizontal: size(0, 36) }
              : { width: centred ? WIDE : '100%', maxHeight: window.height * (centred ? 0.9 : 0.78), borderTopLeftRadius: round.l, borderTopRightRadius: round.l, borderTopWidth: 1, paddingBottom: edge.bottom + 8 },
            panel,
          ]}
        >
          <GestureDetector gesture={pull}>
            <View collapsable={false} style={{ paddingHorizontal: size(20, 24), paddingTop: size(8, 0), paddingBottom: size(10, 24), gap: 2 }}>
              {tv ? null : <View style={{ alignSelf: 'center', width: 36, height: 5, borderRadius: 3, backgroundColor: palette.lineStrong, marginBottom: 12 }} />}
              <Words size={size(1, 2) === 1 ? 'l' : 'xl'} weight="heading" numberOfLines={2} style={{ color: palette.text }}>{open.title}</Words>
              {open.note ? <Words size="s" numberOfLines={tv ? 3 : 1} style={{ color: palette.faint }}>{open.note}</Words> : null}
            </View>
          </GestureDetector>
          <TVFocusGuideView autoFocus trapFocusUp trapFocusDown trapFocusLeft trapFocusRight style={{ flexShrink: 1 }}>
            <ScrollView key={under.length} showsVerticalScrollIndicator={false} contentContainerStyle={{ paddingHorizontal: size(8, 0), paddingBottom: size(8, 90) }}>
              {open.body ? <View style={{ paddingHorizontal: size(12, 24), paddingBottom: size(16, 36) }}>{open.body}</View> : null}
              {open.entries.map((entry, at) =>
                'heading' in entry ? (
                  <Words key={`h${entry.heading}`} size="xs" weight="medium" style={{ color: palette.faint, paddingHorizontal: size(12, 24), paddingTop: size(14, 28), paddingBottom: size(4, 10) }}>{entry.heading}</Words>
                ) : (
                  <Target key={`${at}${entry.label}`} role="menuitem" label={[entry.label, entry.note].filter(Boolean).join(', ')} state={{ selected: entry.on }} lift={1} first={at === first} onPress={() => {
                    if (tv && entry.more) return void (deeper || goDeeper({ open, row: at }, entry.run));
                    closeSheet();
                    setTimeout(entry.run, tv ? GOES : 60);
                  }}>
                    {(reach) => <Line entry={entry} reach={reach} />}
                  </Target>
                ),
              )}
            </ScrollView>
            {tv ? <View pointerEvents="none" style={{ position: 'absolute', left: 0, right: 0, bottom: 0, height: far(110), experimental_backgroundImage: 'linear-gradient(to bottom, rgba(21, 26, 29, 0), rgb(21, 26, 29))' }} /> : null}
          </TVFocusGuideView>
        </Animated.View>
      </GestureHandlerRootView>
    </Modal>
  );
}

function Line({ entry, reach }: { entry: Exclude<Entry, { heading: string }>; reach: Reach }) {
  const box = useAnimatedStyle(() => ({ backgroundColor: interpolateColor(reach.focus.value, [0, 1], ['rgba(240, 244, 244, 0)', palette.text]) }));
  const ink = reach.focused && tv ? palette.bg : entry.danger ? palette.danger : palette.text;
  return (
    <Animated.View style={[{ minHeight: size(50, 80), borderRadius: round.m, flexDirection: 'row', alignItems: 'center', gap: size(14, 22), paddingHorizontal: size(12, 24), paddingVertical: size(8, 12) }, tv && box]}>
      {entry.icon ? <Icon name={entry.icon} color={ink} size={size(20, 32)} /> : null}
      <View style={{ flex: 1 }}>
        <Words numberOfLines={tv ? 2 : 1} weight={entry.on ? 'medium' : 'text'} style={{ color: ink }}>{entry.label}</Words>
        {entry.note ? <Words size="xs" numberOfLines={tv ? 2 : 1} style={{ color: reach.focused && tv ? palette.bg : palette.faint }}>{entry.note}</Words> : null}
      </View>
      {entry.more ? <Icon name="right" color={reach.focused && tv ? ink : palette.faint} size={size(18, 30)} /> : null}
      {entry.on ? <Icon name="check" color={reach.focused && tv ? ink : palette.accent} size={size(18, 30)} stroke={2.4} /> : null}
    </Animated.View>
  );
}
