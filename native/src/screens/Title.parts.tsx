import type { Hub, Item, Tag } from '@web/lib/types';
import { router } from 'expo-router';
import { useState } from 'react';
import { View } from 'react-native';
import { isWatched } from '../lib/facts';
import { play, setWatched } from '../lib/items';
import { openLanguages, streamsOf, type Title } from '../lib/title';
import { card, size, tablet, tv } from '../look/sizes';
import { Button, TALL } from '../parts/Button';
import { Card } from '../parts/Card';
import { HubShelf } from '../parts/HubShelf';
import { Person, PERSON } from '../parts/Person';
import { openSheet } from '../parts/Sheet';
import { Shelf } from '../parts/Shelf';
import { Target } from '../parts/Target';
import { Words } from '../parts/Words';

export function Actions({ title, item, centred }: { title: Title; item: Item; centred?: boolean }) {
  const watched = isWatched(item);
  const trailer = title.extras.find((extra) => extra.subtype === 'trailer') ?? title.extras[0];
  const choices = streamsOf(item, 2).length > 1 || streamsOf(item, 3).length > 0;
  if (!title.whole) return <View style={{ height: TALL }} />;
  return (
    <View style={{ flexDirection: 'row', gap: size(10, 20), justifyContent: centred ? 'center' : 'flex-start' }}>
      <Button label={title.playLabel} icon="play" fill main first={tv} onPress={() => play(item)} />
      {item.viewOffset ? <Button label="Play from the start" icon="rewind" short onPress={() => play(item, { fromStart: true })} /> : null}
      {choices ? <Button label="Audio and subtitles" icon="subtitles" short onPress={() => openLanguages(item)} /> : null}
      {trailer ? <Button label="Watch the trailer" icon="trailer" short onPress={() => play(trailer)} /> : null}
      {item.type === 'episode' && item.grandparentRatingKey ? <Button label="All episodes" icon="episodes" short onPress={() => router.push({ pathname: '/item/[id]', params: { id: item.grandparentRatingKey!, season: item.parentRatingKey } })} /> : null}
      <Button label={watched ? 'Mark as unwatched' : 'Mark as watched'} icon="check" short on={watched} onPress={() => setWatched(item, !watched)} />
      {tv && item.summary ? <Button label="About" icon="info" short onPress={() => openAbout(item)} /> : null}
    </View>
  );
}

const ROOM = 520;

function openAbout(item: Item) {
  const body = (
    <View style={{ gap: size(16, 40) }}>
      <Words size="s" tone="soft">{item.summary}</Words>
      {item.summary!.length < ROOM ? <Credits item={item} /> : null}
    </View>
  );
  openSheet({ title: item.title, body, entries: [{ label: 'Close', icon: 'close', run: () => undefined }] });
}

const SHORT = tablet ? 4 : 3;
const LONG = tablet ? 320 : 130;

export function Summary({ item }: { item: Item }) {
  const [whole, setWhole] = useState(false);
  if (!item.summary) return null;
  return (
    <Target label={item.summary} hint={whole ? undefined : 'Shows the whole text'} lift={1} onPress={() => setWhole(!whole)}>
      {() => (
        <View>
          <Words tone="soft" numberOfLines={whole ? undefined : SHORT}>{item.summary}</Words>
          {item.summary!.length > LONG ? <Words size="s" weight="medium" style={{ marginTop: 4 }}>{whole ? 'Less' : 'More'}</Words> : null}
        </View>
      )}
    </Target>
  );
}

const ROLES = [['Directed by', 'Director'], ['Written by', 'Writer'], ['Genre', 'Genre'], ['Country', 'Country']] as const;

export function Credits({ item }: { item: Item }) {
  const lines = [...ROLES.map(([label, key]) => [label, (item[key] as Tag[] | undefined)?.slice(0, 4).map((tag) => tag.tag).join(', ')]), ['Studio', item.studio]].filter(([, value]) => value);
  return (
    <View style={{ gap: size(8, 14) }}>
      {lines.map(([label, value]) => (
        <View key={label} style={{ flexDirection: 'row', gap: 12 }}>
          <Words size="s" tone="faint" style={{ width: size(92, 190) }}>{label}</Words>
          <Words size="s" style={{ flex: 1 }}>{value}</Words>
        </View>
      ))}
    </View>
  );
}

export const PeopleShelf = ({ people }: { people: Tag[] }) => <Shelf title="Cast and crew" items={people} width={PERSON} keyOf={(person) => `${person.id}${person.tag}`} draw={(person, _, onFocus, width) => <Person person={person} width={width} onFocus={onFocus} />} />;

export const ExtrasShelf = ({ extras }: { extras: Item[] }) => <Shelf title="Trailers and extras" items={extras} width={card.still} keyOf={(extra) => extra.ratingKey} draw={(extra, _, onFocus, width) => <Card item={extra} look="still" width={width} caption onFocus={onFocus} />} />;

export const RelatedShelf = ({ hub }: { hub: Hub }) => <HubShelf hub={hub} caption={!tv} />;

export const seasonPills = (seasons: Item[]) => seasons.map((season) => ({ key: season.ratingKey, label: season.title }));
