import { endsAt } from '@web/lib/format';
import { Image } from 'expo-image';
import { StyleSheet, useWindowDimensions, View } from 'react-native';
import Animated, { Extrapolation, interpolate, useAnimatedScrollHandler, useAnimatedStyle, useSharedValue } from 'react-native-reanimated';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { artOf, logoOf, nameOf } from '../lib/facts';
import { picture } from '../lib/items';
import { useSettled } from '../lib/settled';
import type { Title } from '../lib/title';
import { glowOf, softly } from '../look/glow';
import { palette } from '../look/palette';
import { gutter, rail, tablet } from '../look/sizes';
import { Bone, Breathing } from '../parts/Bones';
import { Button } from '../parts/Button';
import { EpisodeLine } from '../parts/Episode';
import { Facts } from '../parts/Facts';
import { Grain } from '../parts/Grain';
import { Logo } from '../parts/Logo';
import { goBack } from '../parts/PageHead';
import { Pills } from '../parts/Pills';
import { Words } from '../parts/Words';
import { Actions, Credits, ExtrasShelf, PeopleShelf, RelatedShelf, seasonPills, Summary } from './Title.parts';

export function HandTitle({ title }: { title: Title }) {
  const window = useWindowDimensions();
  const edge = useSafeAreaInsets();
  const { item } = title;
  const settled = useSettled();
  const glow = glowOf(item?.UltraBlurColors);
  const tall = Math.round(Math.min(window.height * 0.56, window.width * (tablet ? 0.62 : 1.18)));
  const down = useSharedValue(0);
  const onScroll = useAnimatedScrollHandler((event) => down.set(event.contentOffset.y));
  const art = useAnimatedStyle(() => ({
    opacity: interpolate(down.value, [0, tall * 0.9], [1, 0], Extrapolation.CLAMP),
    transform: [{ translateY: down.value > 0 ? -down.value * 0.42 : 0 }, { scale: down.value < 0 ? 1 - down.value / tall : 1 }],
  }));
  const bar = useAnimatedStyle(() => ({ opacity: interpolate(down.value, [tall * 0.72, tall * 0.9], [0, 1], Extrapolation.CLAMP) }));
  const side = { paddingLeft: gutter + rail, paddingRight: gutter };
  const ends = item && item.type !== 'show' && item.duration ? `Ends at ${endsAt(item.duration - (item.viewOffset ?? 0))}` : undefined;
  return (
    <View style={{ flex: 1, backgroundColor: glow.base }}>
      <View pointerEvents="none" style={[StyleSheet.absoluteFill, { experimental_backgroundImage: glow.spots }]} />
      <Animated.View pointerEvents="none" style={[{ position: 'absolute', top: 0, left: 0, right: 0, height: tall, transformOrigin: 'top' }, art]}>
        <Image source={item && picture(artOf(item), tablet ? window.width : tall * 1.5, tall)} style={StyleSheet.absoluteFill} contentFit="cover" contentPosition={{ top: '20%', left: '50%' }} transition={280} priority="high" />
        <View style={[StyleSheet.absoluteFill, { bottom: -1, experimental_backgroundImage: [softly('to top', glow, 0, 62), softly('to bottom', glow, 0, 24, 0.5)].join(', ') }]} />
      </Animated.View>
      <View pointerEvents="none" style={StyleSheet.absoluteFill}><Grain /></View>
      <Animated.ScrollView onScroll={onScroll} scrollEventThrottle={16} showsVerticalScrollIndicator={false} contentInsetAdjustmentBehavior="never" contentContainerStyle={{ paddingTop: tall - 128, paddingBottom: edge.bottom + 36, gap: 30 }}>
        {item ? (
          <View style={[side, { gap: 14, alignItems: tablet ? 'flex-start' : 'center' }]}>
            <Logo url={logoOf(item)} title={nameOf(item)} centred={!tablet} width={tablet ? 440 : 290} height={tablet ? 150 : 110} />
            {item.type === 'episode' ? <Words size="l" weight="medium" align={tablet ? 'left' : 'center'} numberOfLines={2}>{item.title}</Words> : null}
            <Facts item={item} centred={!tablet} extra={ends} />
            <View style={{ marginVertical: 4 }}><Actions title={title} item={item} centred={!tablet} /></View>
            <View style={{ alignSelf: 'stretch', maxWidth: 680, gap: 6 }}>
              {item.tagline ? <Words weight="medium">{item.tagline}</Words> : null}
              <Summary item={item} />
            </View>
          </View>
        ) : (
          <Breathing style={{ ...side, alignItems: 'center', gap: 18, paddingTop: 30 }}>
            <Bone width={230} height={74} radius={12} />
            <Bone width={190} height={16} />
            <Bone width={250} height={46} radius={23} />
            <Bone width="100%" height={60} />
          </Breathing>
        )}
        {title.seasons?.length ? (
          <View style={{ gap: 8 }}>
            <Pills items={seasonPills(title.seasons)} chosen={title.season ?? ''} onChoose={title.setSeason} />
            {title.episodes ? title.episodes.map((episode) => <EpisodeLine key={episode.ratingKey} item={episode} />) : <Breathing style={{ ...side, gap: 18, paddingTop: 9 }}>{[0, 1, 2, 3].map((n) => <Bone key={n} width="100%" height={77} />)}</Breathing>}
          </View>
        ) : null}
        {settled && title.people.length ? <PeopleShelf people={title.people} /> : null}
        {settled && title.extras.length ? <ExtrasShelf extras={title.extras} /> : null}
        {settled ? title.related.map((hub) => <RelatedShelf key={hub.hubIdentifier} hub={hub} />) : null}
        {item ? <View style={side}><Credits item={item} /></View> : null}
      </Animated.ScrollView>
      <Animated.View pointerEvents="none" style={[{ position: 'absolute', top: 0, left: 0, right: 0, height: edge.top + 56, paddingTop: edge.top, justifyContent: 'center', backgroundColor: glow.base, borderBottomWidth: StyleSheet.hairlineWidth, borderColor: palette.line }, bar]}>
        <Words weight="heading" size="l" align="center" numberOfLines={1} style={{ paddingHorizontal: 76 }}>{item?.title}</Words>
      </Animated.View>
      <View style={{ position: 'absolute', top: edge.top + 5, left: gutter - 4 }}><Button label="Back" icon="back" short onPress={goBack} /></View>
    </View>
  );
}
