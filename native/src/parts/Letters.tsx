import { type ComponentRef, useEffect, useRef, useState } from 'react';
import { TVFocusGuideView, View } from 'react-native';
import { Gesture, GestureDetector } from 'react-native-gesture-handler';
import { scheduleOnRN } from 'react-native-worklets';
import { tick } from '../lib/feel';
import { get } from '../lib/server';
import { palette } from '../look/palette';
import { far, gutter, tv } from '../look/sizes';
import { Target } from './Target';
import { Words } from './Words';

export type Letter = { title: string; from: number };

export function useLetters(section: string | undefined, type: number, wanted: boolean) {
  const [letters, setLetters] = useState<Letter[]>([]);
  useEffect(() => {
    setLetters([]);
    if (!section || !wanted) return;
    let on = true;
    void get(`/library/sections/${section}/firstCharacter`, { type }).then((answer) => {
      let from = 0;
      const next = (answer.Directory ?? []).map((letter) => {
        const entry = { title: letter.title, from };
        from += Number(letter.size ?? 0);
        return entry;
      });
      if (on) setLetters(next);
    }, () => {});
    return () => void (on = false);
  }, [section, type, wanted]);
  return letters;
}

const LINE = 17;

export const letterAt = (letters: Letter[], seen: number) => Math.max(0, letters.findLastIndex((letter) => letter.from <= seen));

/** Jumps through a long library by first letter: a thumb slides along it, a remote walks down it. */
export function Letters({ letters, here, onPick }: { letters: Letter[]; here: number; onPick: (letter: Letter) => void }) {
  const [at, setAt] = useState(-1);
  const spots = useRef<(ComponentRef<typeof View> | null)[]>([]);
  const picked = useRef<number | null>(null);
  const [entry, setEntry] = useState<ComponentRef<typeof View>[]>([]);
  useEffect(() => {
    const spot = spots.current[here];
    if (tv && spot) setEntry([spot]);
  }, [here, letters]);
  const walk = (n: number) => {
    if (n !== (picked.current ?? here)) onPick(letters[n]!);
    picked.current = n;
  };
  const touch = (y: number) => {
    const next = Math.min(letters.length - 1, Math.max(0, Math.floor(y / LINE)));
    if (next === at) return;
    setAt(next);
    tick();
    onPick(letters[next]!);
  };
  if (letters.length < 6) return null;
  if (tv)
    return (
      <TVFocusGuideView destinations={entry} onFocusLeave={() => void (picked.current = null)} trapFocusRight trapFocusUp trapFocusDown style={{ position: 'absolute', right: gutter * 0.4, top: 0, bottom: 0, justifyContent: 'center' }}>
        {letters.map((letter, n) => (
          <Target key={letter.title} ref={(view) => void (spots.current[n] = view)} label={`Jump to ${letter.title}`} lift={1.25} onFocus={() => walk(n)}>
            {(reach) => <Words size="xs" weight="strong" align="center" style={{ width: far(48), lineHeight: far(33), color: reach.focused ? palette.text : n === here ? palette.accent : palette.faint }}>{letter.title}</Words>}
          </Target>
        ))}
      </TVFocusGuideView>
    );
  const slide = Gesture.Pan()
    .minDistance(0)
    .onBegin((event) => scheduleOnRN(touch, event.y))
    .onUpdate((event) => scheduleOnRN(touch, event.y))
    .onFinalize(() => scheduleOnRN(setAt, -1));
  return (
    <View pointerEvents="box-none" style={{ position: 'absolute', right: 0, top: 0, bottom: 0, justifyContent: 'center' }}>
      <GestureDetector gesture={slide}>
        <View collapsable={false} accessibilityLabel="Jump to a letter" style={{ width: 24, alignItems: 'center' }}>
          {letters.map((letter, n) => (
            <Words key={letter.title} weight="strong" allowFontScaling={false} style={{ fontSize: 10.5, lineHeight: LINE, color: n === (at >= 0 ? at : here) ? palette.accent : palette.faint }}>{letter.title}</Words>
          ))}
        </View>
      </GestureDetector>
      {at >= 0 ? (
        <View style={{ position: 'absolute', right: 44, width: 64, height: 64, borderRadius: 32, backgroundColor: palette.float, borderWidth: 1, borderColor: palette.line, alignItems: 'center', justifyContent: 'center' }}>
          <Words size="xl" weight="heading">{letters[at]?.title}</Words>
        </View>
      ) : null}
    </View>
  );
}
