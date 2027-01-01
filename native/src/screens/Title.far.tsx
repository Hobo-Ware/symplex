import { count, endsAt } from '@web/lib/format';
import { useState } from 'react';
import { View } from 'react-native';
import Animated, { FadeIn, FadeOut } from 'react-native-reanimated';
import { artOf, logoOf, nameOf } from '../lib/facts';
import type { Title } from '../lib/title';
import { card, far, gutter, rail } from '../look/sizes';
import { Backdrop } from '../parts/Backdrop';
import { Bone, Breathing } from '../parts/Bones';
import { Deck, type DeckRow } from '../parts/Deck';
import { EpisodeCard } from '../parts/Episode';
import { Facts } from '../parts/Facts';
import { Logo } from '../parts/Logo';
import { Pills } from '../parts/Pills';
import { Shelf } from '../parts/Shelf';
import { Words } from '../parts/Words';
import { Actions, ExtrasShelf, PeopleShelf, RelatedShelf, seasonPills } from './Title.parts';

const edge = gutter + rail;

export function FarTitle({ title }: { title: Title }) {
  const { item } = title;
  const [row, setRow] = useState(0);
  if (!item)
    return (
      <View style={{ flex: 1 }}>
        <Backdrop />
        <Breathing style={{ position: 'absolute', left: edge, top: far(330), gap: far(28) }}>
          <Bone width={far(620)} height={far(150)} />
          <Bone width={far(420)} height={far(30)} />
          <Bone width={far(820)} height={far(120)} />
        </Breathing>
      </View>
    );

  const ends = item.type !== 'show' && item.duration ? `Ends at ${endsAt(item.duration - (item.viewOffset ?? 0))}` : undefined;
  const at = Math.max(0, title.episodes?.findIndex((episode) => episode.ratingKey === title.next?.ratingKey) ?? 0);
  const rows: DeckRow[] = [
    {
      key: 'top',
      body: (
        <View style={{ height: far(820), paddingLeft: edge, justifyContent: 'flex-end', gap: far(22) }}>
          <Logo url={logoOf(item)} title={nameOf(item)} width={far(760)} height={far(220)} />
          {item.type === 'episode' ? <Words size="l" weight="medium" numberOfLines={1} style={{ width: far(1000) }}>{item.title}</Words> : null}
          <Facts item={item} extra={ends} />
          <Words tone="soft" numberOfLines={4} style={{ width: far(860) }}>{item.summary || item.tagline}</Words>
          <View style={{ marginTop: far(32) }}><Actions title={title} item={item} /></View>
        </View>
      ),
    },
  ];
  if (title.seasons?.length)
    rows.push({
      key: 'episodes',
      body: (
        <View style={{ gap: far(24), minHeight: far(500) }}>
          <Pills items={seasonPills(title.seasons)} chosen={title.season ?? ''} onChoose={title.setSeason} />
          {title.episodes ? <Shelf key={title.season} items={title.episodes} width={card.still} keyOf={(episode) => episode.ratingKey} start={at} draw={(episode, _, onFocus, width) => <EpisodeCard item={episode} width={width} onFocus={onFocus} />} /> : null}
        </View>
      ),
    });
  if (title.people.length) rows.push({ key: 'people', body: <PeopleShelf people={title.people} /> });
  if (title.extras.length) rows.push({ key: 'extras', body: <ExtrasShelf extras={title.extras} /> });
  for (const hub of title.related) rows.push({ key: hub.hubIdentifier, body: <RelatedShelf hub={hub} /> });
  return (
    <View style={{ flex: 1 }}>
      <Backdrop url={artOf(item)} colors={item.UltraBlurColors} quiet={row > 0} />
      {row > 0 ? (
        <Animated.View entering={FadeIn.delay(140).duration(260)} exiting={FadeOut.duration(120)} style={{ position: 'absolute', top: far(96), left: edge, width: far(1200), gap: far(4) }}>
          <Words size="xl" weight="title" numberOfLines={1}>{item.title}</Words>
          <Words size="s" tone="faint">{[item.year, item.childCount && count(item.childCount, 'season')].filter(Boolean).join(' · ')}</Words>
        </Animated.View>
      ) : null}
      <Deck rows={rows} lead anchor={far(300)} gap={far(64)} onRow={setRow} />
    </View>
  );
}
