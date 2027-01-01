import { useLayoutEffect, useRef } from 'react';
import { unstable_createElement } from 'react-native-web';
import { css } from './style';

type Source = string | { uri?: string };
type Position = string | { top?: string; left?: string };
type Props = { source?: Source | null; style?: unknown; contentFit?: 'cover' | 'contain' | 'fill'; contentPosition?: Position; transition?: number; onLoad?: () => void; onError?: () => void };

const place = (position: Position = 'center') => (typeof position === 'string' ? position : `${position.left ?? '50%'} ${position.top ?? '50%'}`);

export function Image({ source, style, contentFit = 'cover', contentPosition, transition = 0, onLoad, onError }: Props) {
  const node = useRef<HTMLImageElement>(null);
  const address = typeof source === 'string' ? source : source?.uri;
  useLayoutEffect(() => {
    const image = node.current;
    if (!image || !address) return;
    const waits = !image.complete && transition > 0;
    image.style.transition = '';
    image.style.opacity = waits ? '0' : '';
    image.onload = () => {
      if (waits) image.style.transition = `opacity ${transition}ms`;
      image.style.opacity = '';
      onLoad?.();
    };
    image.onerror = () => onError?.();
    if (image.complete && image.naturalWidth) onLoad?.();
  }, [address]);
  const made = css(style).style;
  const filled = made.position === 'absolute' || made.flex ? { width: '100%', height: '100%' } : null;
  return unstable_createElement('img', { ref: node, src: address, alt: '', decoding: 'async', draggable: false, style: [filled, made, { objectFit: contentFit, objectPosition: place(contentPosition) }] });
}
