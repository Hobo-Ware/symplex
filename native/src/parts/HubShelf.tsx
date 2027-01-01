import type { Hub, Item } from '@web/lib/types';
import { card, tv } from '../look/sizes';
import { Card, type Look } from './Card';
import { Shelf } from './Shelf';

const WIDE_KINDS = ['episode', 'clip'];

export const isContinue = (hub: Hub) => hub.hubIdentifier === 'home.continue';
export const lookOf = (hub: Hub): Look => (isContinue(hub) || hub.Metadata?.every((item) => WIDE_KINDS.includes(item.type)) ? 'still' : 'poster');

export function HubShelf({ hub, onItem, first, wanted, caption }: { hub: Hub; onItem?: (item: Item, at: number) => void; first?: boolean; wanted?: string; caption?: boolean }) {
  const look = lookOf(hub);
  return (
    <Shelf
      title={hub.title}
      items={hub.Metadata ?? []}
      width={card[look]}
      keyOf={(item) => item.ratingKey}
      draw={(item, at, onFocus, width) => (
        <Card
          item={item}
          look={look}
          width={width}
          caption={caption}
          direct={isContinue(hub)}
          continueWatching={isContinue(hub)}
          first={tv && (wanted ? item.ratingKey === wanted : first && at === 0)}
          onFocus={() => {
            onFocus();
            onItem?.(item, at);
          }}
        />
      )}
    />
  );
}
