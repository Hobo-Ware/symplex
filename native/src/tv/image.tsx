import { useLayoutEffect, useRef } from 'react';
import { unstable_createElement } from 'react-native-web';
import { css } from './style';

type Source = string | { uri?: string };
type Position = string | { top?: string; left?: string };
type Props = { source?: Source | null; style?: unknown; contentFit?: 'cover' | 'contain' | 'fill'; contentPosition?: Position; transition?: number; onLoad?: () => void; onError?: () => void };

const place = (position: Position = 'center') => (typeof position === 'string' ? position : `${position.left ?? '50%'} ${position.top ?? '50%'}`);

// Fainter than this, out of 255, is a glow or a shadow and not where the picture starts.
const SEEN = 24;

/** A title's lettering often has clear room inside its file. It is moved so that what is drawn starts at the corner. */
function anchor(image: HTMLImageElement) {
  const { naturalWidth: wide, naturalHeight: high } = image;
  const canvas = document.createElement('canvas');
  canvas.width = wide;
  canvas.height = high;
  const context = canvas.getContext('2d')!;
  context.drawImage(image, 0, 0);
  const pixels = context.getImageData(0, 0, wide, high).data;
  let left = wide;
  let bottom = -1;
  for (let y = 0; y < high; y++)
    for (let x = 0; x < wide; x++)
      if (pixels[(y * wide + x) * 4 + 3]! > SEEN) {
        left = Math.min(left, x);
        bottom = y;
      }
  if (bottom < 0) return;
  const scale = Math.min(image.clientWidth / wide, image.clientHeight / high);
  image.style.transform = `translate(${-left * scale}px, ${(high - 1 - bottom) * scale}px)`;
}

export function Image({ source, style, contentFit = 'cover', contentPosition, transition = 0, onLoad, onError }: Props) {
  const node = useRef<HTMLImageElement>(null);
  const address = typeof source === 'string' ? source : source?.uri;
  const cornered = contentFit === 'contain' && contentPosition === 'bottom left';
  useLayoutEffect(() => {
    const image = node.current;
    if (!image || !address) return;
    const waits = !image.complete && transition > 0;
    image.style.transition = '';
    image.style.opacity = waits ? '0' : '';
    image.style.transform = '';
    const loaded = () => {
      if (cornered) anchor(image);
      onLoad?.();
    };
    image.onload = () => {
      if (waits) image.style.transition = `opacity ${transition}ms`;
      image.style.opacity = '';
      loaded();
    };
    image.onerror = () => onError?.();
    if (image.complete && image.naturalWidth) loaded();
  }, [address]);
  const made = css(style).style;
  const filled = made.position === 'absolute' || made.flex ? { width: '100%', height: '100%' } : null;
  return unstable_createElement('img', { ref: node, crossOrigin: cornered ? 'anonymous' : undefined, src: address, alt: '', decoding: 'async', draggable: false, style: [filled, made, { objectFit: contentFit, objectPosition: place(contentPosition) }] });
}
