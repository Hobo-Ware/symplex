import { useLayoutEffect } from 'react';
import { StyleSheet, Text as Web, type TextProps } from 'react-native-web';
import { useNode } from './refs';
import { css } from './style';

type Props = TextProps & { ref?: React.Ref<HTMLElement>; adjustsFontSizeToFit?: boolean; minimumFontScale?: number; ellipsizeMode?: string };

export function Text({ style, ref, adjustsFontSizeToFit, minimumFontScale = 0.5, ellipsizeMode, ...rest }: Props) {
  const [node, set] = useNode(ref);
  const made = css(style);
  useLayoutEffect(() => {
    const text = node.current;
    if (!text) return;
    for (const [name, value] of made.vars) text.style.setProperty(name, value);
    if (!adjustsFontSizeToFit || rest.numberOfLines !== 1) return;
    const own = (made.style as { fontSize?: number }).fontSize;
    text.style.fontSize = own ? `${own}px` : '';
    if (text.scrollWidth <= text.clientWidth) return;
    const drawn = parseFloat(getComputedStyle(text).fontSize);
    text.style.fontSize = `${Math.floor(drawn * Math.max(minimumFontScale, text.clientWidth / text.scrollWidth))}px`;
  });
  const head = ellipsizeMode === 'head';
  /** react-native-web limits lines with `overflow: clip`, which Chromium 68 does not know. */
  const cut = (rest.numberOfLines ?? 0) > 1 ? styles.cut : null;
  return <Web {...rest} ref={set} style={[made.style, cut, head && styles.head]} dataSet={made.mark}>{head ? `\u200e${rest.children}\u200e` : rest.children}</Web>;
}
const styles = StyleSheet.create({ cut: { overflow: 'hidden' }, head: { direction: 'rtl', textAlign: 'left' } });
export default Text;
