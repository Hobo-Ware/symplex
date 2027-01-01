import { useState } from 'react';
import { Platform, TextInput, type TextInputProps, View } from 'react-native';
import { font, palette } from '../look/palette';
import { round, size, text, tv } from '../look/sizes';
import { Words } from './Words';

const HIDDEN = 0.02;

type Props = TextInputProps & { label: string; first?: boolean };

const appleTV = tv && Platform.OS === 'ios';

export function Field({ label, first, ...rest }: Props) {
  const [on, setOn] = useState(false);
  const box = { height: size(50, 84), borderRadius: round.m, borderWidth: size(1.5, on ? 4 : 2), borderColor: on ? (tv ? palette.text : palette.accent) : palette.lineStrong, backgroundColor: palette.wash, paddingHorizontal: size(14, 28) };
  const shown = rest.secureTextEntry ? '•'.repeat(rest.value?.length ?? 0) : rest.value;
  const input = (
    <TextInput
      accessibilityLabel={label}
      autoCorrect={false}
      autoCapitalize="none"
      placeholderTextColor={palette.faint}
      selectionColor={palette.accent}
      keyboardAppearance={'dark'}
      hasTVPreferredFocus={first}
      {...rest}
      onFocus={() => setOn(true)}
      onBlur={() => setOn(false)}
      style={appleTV ? { position: 'absolute', inset: 0, opacity: HIDDEN } : [box, { color: palette.text, fontFamily: font.text, fontSize: text[tv ? 'm' : 'l'], paddingVertical: 0 }]}
    />
  );
  return (
    <View style={{ gap: size(6, 10) }}>
      <Words size="s" tone="soft" weight="medium">{label}</Words>
      {appleTV ? (
        <View style={[box, { justifyContent: 'center' }]}>
          <Words tone={shown ? 'text' : 'faint'} numberOfLines={1}>{shown || rest.placeholder}</Words>
          {input}
        </View>
      ) : input}
    </View>
  );
}
