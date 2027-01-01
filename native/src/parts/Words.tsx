import { Text, type TextProps, type TextStyle } from 'react-native';
import { font, palette, type Palette } from '../look/palette';
import { text, tv } from '../look/sizes';

type Tone = keyof Pick<Palette, 'text' | 'soft' | 'faint' | 'accent' | 'danger' | 'gold'>;
type Props = TextProps & { size?: keyof typeof text; tone?: Tone; weight?: keyof typeof font; numbers?: boolean; align?: TextStyle['textAlign'] };

const TALL = 1.45;
const TIGHT = 1.12;

/** All text in the app. It grows with the reader's own text size in the hand, and stays as drawn on a television. */
export function Words({ size = 'm', tone = 'text', weight = 'text', numbers, align, style, ...rest }: Props) {
  const heading = weight === 'title' || weight === 'heading';
  return (
    <Text
      allowFontScaling={!tv}
      maxFontSizeMultiplier={heading ? 1.3 : 1.6}
      {...rest}
      style={[
        { color: palette[tone], fontFamily: font[weight], fontSize: text[size], lineHeight: Math.round(text[size] * (heading ? TIGHT : TALL)), textAlign: align, letterSpacing: heading ? -text[size] * 0.02 : 0 },
        numbers && { fontVariant: ['tabular-nums'] },
        style,
      ]}
    />
  );
}
