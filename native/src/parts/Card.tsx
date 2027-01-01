import { timeLeft } from '@web/lib/format';
import type { Item } from '@web/lib/types';
import { type ReactNode, useState } from 'react';
import { View } from 'react-native';
import Animated, { useAnimatedStyle } from 'react-native-reanimated';
import { palette } from '../look/palette';
import { card, round, size, text, tv } from '../look/sizes';
import { artOf, captionOf, isWatched, posterOf, progressOf, stillOf, unwatchedIn } from '../lib/facts';
import { open, play } from '../lib/items';
import { Icon } from './Icon';
import { openMenu } from './ItemMenu';
import { Picture } from './Picture';
import { type Reach, Target } from './Target';
import { Words } from './Words';

export type Look = 'poster' | 'still';
type Props = { item: Item; look?: Look; width?: number; caption?: boolean; direct?: boolean; first?: boolean; onFocus?: () => void; continueWatching?: boolean };

export const heightOf = (look: Look, width: number) => Math.round(look === 'poster' ? width * 1.5 : (width * 9) / 16);

/** A title as its poster, or as a wide still for what is being watched. */
export function Card({ item, look = 'poster', width = card[look], caption = !tv, direct, first, onFocus, continueWatching }: Props) {
  const [name, more] = captionOf(item);
  const height = heightOf(look, width);
  return (
    <Target label={[name, more, timeLeft(item)].filter(Boolean).join(', ')} first={first} onFocus={onFocus} lift={tv ? 1.07 : 1} onPress={() => (direct ? play(item) : open(item))} onLongPress={() => openMenu(item, { continueWatching })} style={{ width }}>
      {(reach) => (
        <View style={{ gap: size(7, 16) }}>
          <View>
            <Picture url={look === 'poster' ? posterOf(item) : stillOf(item)} instead={look === 'poster' ? item.thumb : artOf(item)} width={width} height={height} radius={round.m} />
            <Marks item={item} />
            {tv ? <Ring reach={reach} radius={round.m} /> : null}
          </View>
          {caption ? (
            <Opening height={tv ? 2 * Math.round(text.xs * 1.45) : undefined} open={tv && reach.focused} name={<Words size={tv ? 'xs' : 's'} weight="medium" numberOfLines={tv && reach.focused ? 2 : 1}>{name}</Words>}>
              <Words size="xs" tone="faint" numberOfLines={1} numbers>{more || ' '}</Words>
            </Opening>
          ) : null}
        </View>
      )}
    </Target>
  );
}

/** A name with a line under it. Opened, a long name takes both lines, and nothing around it moves. */
export function Opening({ name, children, height, gap, open }: { name: ReactNode; children: ReactNode; height?: number; gap?: number; open: boolean }) {
  return (
    <View style={{ height, gap, overflow: open ? 'hidden' : undefined }}>
      <View>{name}</View>
      {children}
    </View>
  );
}

export function Ring({ reach, radius }: { reach: Reach; radius: number }) {
  const [used, setUsed] = useState(false);
  if (reach.focused && !used) setUsed(true);
  const style = useAnimatedStyle(() => ({ opacity: reach.focus.value }));
  const away = size(3, 7);
  if (!used) return null;
  return <Animated.View pointerEvents="none" style={[{ position: 'absolute', inset: -away, borderRadius: radius + away, borderWidth: size(2, 4), borderColor: palette.text, boxShadow: '0 18px 50px rgba(0, 0, 0, 0.55)' }, style]} />;
}

export function Marks({ item }: { item: Item }) {
  const progress = progressOf(item);
  const left = unwatchedIn(item);
  const inset = size(7, 12);
  const mark = { position: 'absolute', top: inset, right: inset, height: size(22, 36), minWidth: size(22, 36), borderRadius: round.full, backgroundColor: 'rgba(11, 15, 17, 0.78)', alignItems: 'center', justifyContent: 'center' } as const;
  return (
    <>
      {isWatched(item) && !progress ? (
        <View style={mark}><Icon name="check" size={size(13, 22)} color="#81ebd4" stroke={2.6} /></View>
      ) : left && item.viewedLeafCount ? (
        <View style={[mark, { paddingHorizontal: size(6, 10) }]}><Words size="xs" weight="strong" numbers style={{ color: '#f0f4f4', lineHeight: size(16, 28) }}>{left}</Words></View>
      ) : null}
      {progress ? (
        <>
        <View pointerEvents="none" style={{ position: 'absolute', left: 0, right: 0, bottom: 0, height: size(36, 64), borderBottomLeftRadius: round.m, borderBottomRightRadius: round.m, experimental_backgroundImage: 'linear-gradient(to bottom, rgba(0, 0, 0, 0), rgba(0, 0, 0, 0.62))' }} />
        <View style={{ position: 'absolute', left: inset, right: inset, bottom: inset, height: size(3.5, 6), borderRadius: 9, backgroundColor: 'rgba(240, 244, 244, 0.34)', overflow: 'hidden' }}>
          <View style={{ width: `${Math.max(3, progress * 100)}%`, height: '100%', borderRadius: 9, backgroundColor: palette.accent }} />
        </View>
        </>
      ) : null}
    </>
  );
}
