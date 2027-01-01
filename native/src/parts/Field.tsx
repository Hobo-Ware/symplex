import { type ComponentRef, useEffect, useRef, useState } from 'react';
import { Platform, Pressable, StyleSheet, TextInput, type TextInputProps, TVFocusGuideView, View } from 'react-native';
import { font, palette } from '../look/palette';
import { round, size, text, tv } from '../look/sizes';
import { Words } from './Words';

const HIDDEN = 0.02;

type Props = TextInputProps & { label: string; first?: boolean };

const appleTV = tv && Platform.OS === 'ios';
const androidTV = tv && Platform.OS === 'android';

export function Field({ label, first, ...rest }: Props) {
  const [on, setOn] = useState(false);
  const field = useRef<ComponentRef<typeof TextInput>>(null);
  const guide = useRef<ComponentRef<typeof TVFocusGuideView>>(null);
  // Android's text input ignores hasTVPreferredFocus, and a focus guide hands focus over without opening the keyboard.
  useEffect(() => {
    if (androidTV && first) (guide.current as unknown as { requestTVFocus: () => void }).requestTVFocus();
  }, [first]);
  const box = { height: size(50, 84), borderRadius: round.m, borderWidth: size(1.5, on ? 4 : 2), borderColor: on ? (tv ? palette.text : palette.accent) : palette.lineStrong, backgroundColor: tv && on ? palette.washStrong : palette.wash, paddingHorizontal: size(14, 28) };
  const shown = rest.secureTextEntry ? '•'.repeat(rest.value?.length ?? 0) : rest.value;
  const input = (
    <TextInput
      ref={field}
      accessibilityLabel={label}
      autoCorrect={false}
      autoCapitalize="none"
      placeholderTextColor={palette.faint}
      selectionColor={palette.accent}
      keyboardAppearance={'dark'}
      hasTVPreferredFocus={first && !appleTV}
      {...rest}
      onFocus={appleTV ? undefined : () => setOn(true)}
      onBlur={appleTV ? undefined : () => setOn(false)}
      style={appleTV ? { position: 'absolute', inset: 0, opacity: HIDDEN } : [box, { color: palette.text, fontFamily: font.text, fontSize: text[tv ? 'm' : 'l'], paddingVertical: 0 }]}
    />
  );
  return (
    <View style={{ gap: size(6, 10) }}>
      <Words size="s" tone={tv && on ? 'text' : 'soft'} weight="medium">{label}</Words>
      {appleTV ? (
        // Apple TV reports a text input's focus only once typing starts, so the remote rests on the box instead.
        <Pressable accessibilityLabel={label} hasTVPreferredFocus={first} tvParallaxProperties={{ enabled: false }} onPress={() => field.current?.focus()} onFocus={() => setOn(true)} onBlur={() => setOn(false)} style={[box, { justifyContent: 'center' }]}>
          <Words tone={shown ? 'text' : 'faint'} numberOfLines={1}>{shown || rest.placeholder}</Words>
          <View collapsable={false} pointerEvents="none" style={StyleSheet.absoluteFill}>{input}</View>
        </Pressable>
      ) : androidTV ? <TVFocusGuideView ref={guide} autoFocus>{input}</TVFocusGuideView> : input}
    </View>
  );
}
