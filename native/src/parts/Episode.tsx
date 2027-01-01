import { runtime, shortDate, timeLeft } from '@web/lib/format';
import type { Item } from '@web/lib/types';
import { View } from 'react-native';
import { artOf, isWatched } from '../lib/facts';
import { play } from '../lib/items';
import { card, far, gutter, rail, round, size, tablet, text, tv } from '../look/sizes';
import { Marks, Opening, Ring } from './Card';
import { openMenu } from './ItemMenu';
import { Picture } from './Picture';
import { Target } from './Target';
import { Words } from './Words';

const STILL = tablet ? 220 : 136;
const spoken = (item: Item) => [`Episode ${item.index}`, item.title, isWatched(item) ? 'watched' : timeLeft(item) || runtime(item.duration)].filter(Boolean).join(', ');
const facts = (item: Item) => [timeLeft(item) || runtime(item.duration), shortDate(item.originallyAvailableAt)].filter(Boolean).join(' · ');

/** An episode as a line in a list, with its story next to the picture. */
export function EpisodeLine({ item }: { item: Item }) {
  return (
    <Target label={spoken(item)} onPress={() => play(item)} onLongPress={() => openMenu(item)} lift={1}>
      {() => (
        <View style={{ flexDirection: 'row', gap: 14, paddingLeft: gutter + rail, paddingRight: gutter, paddingVertical: 9 }}>
          <View>
            <Picture url={item.thumb} instead={artOf(item)} width={STILL} height={Math.round((STILL * 9) / 16)} radius={round.s} />
            <Marks item={item} />
          </View>
          <View style={{ flex: 1, justifyContent: 'center' }}>
            <Words weight="medium" numberOfLines={2} style={{ lineHeight: 20 }}>{item.index}. {item.title}</Words>
            <Words size="xs" tone="faint" numbers numberOfLines={1}>{facts(item)}</Words>
            {item.summary ? <Words size="xs" tone="soft" numberOfLines={tablet ? 3 : 2} style={{ marginTop: 3 }}>{item.summary}</Words> : null}
          </View>
        </View>
      )}
    </Target>
  );
}

export function EpisodeCard({ item, width = card.still, onFocus }: { item: Item; width?: number; onFocus?: () => void }) {
  return (
    <Target label={spoken(item)} onPress={() => play(item)} onLongPress={() => openMenu(item)} onFocus={onFocus} lift={tv ? 1.06 : 1} style={{ width }}>
      {(reach) => (
        <View style={{ gap: far(18) }}>
          <View>
            <Picture url={item.thumb} instead={artOf(item)} width={width} height={Math.round((width * 9) / 16)} radius={round.m} />
            <Marks item={item} />
            <Ring reach={reach} radius={round.m} />
          </View>
          <View style={{ gap: far(2) }}>
            <Opening height={2 * Math.round(text.s * 1.45)} gap={far(2)} open={reach.focused} name={<Words size="s" weight="medium" numberOfLines={reach.focused ? 2 : 1}>{item.index}. {item.title}</Words>}>
              <Words size="xs" tone="faint" numbers numberOfLines={1}>{facts(item)}</Words>
            </Opening>
            <Words size="xs" tone="soft" numberOfLines={3} style={{ height: size(0, 96) }}>{item.summary || ' '}</Words>
          </View>
        </View>
      )}
    </Target>
  );
}
