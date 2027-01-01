import type { Hub } from '@web/lib/types';
import * as SecureStore from 'expo-secure-store';
import { useEffect, useState } from 'react';
import { ScrollView, TextInput, View } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { showable } from '../../lib/facts';
import { get } from '../../lib/server';
import { font, palette } from '../../look/palette';
import { far, gutter, rail, round, size, tabBar, text as type, tv } from '../../look/sizes';
import { Backdrop } from '../../parts/Backdrop';
import { HubShelf } from '../../parts/HubShelf';
import { Icon } from '../../parts/Icon';
import { Keys } from '../../parts/Keys';
import { Notice } from '../../parts/Notice';
import { Person, PERSON } from '../../parts/Person';
import { Shelf } from '../../parts/Shelf';
import { Target } from '../../parts/Target';
import { Words } from '../../parts/Words';

const RECENT = 'recent-searches';
const NAMES: Record<string, string> = { movie: 'Films', show: 'Shows', episode: 'Episodes', clip: 'Clips', collection: 'Collections', playlist: 'Lists', actor: 'Actors', director: 'Directors' };
const PEOPLE = ['actor', 'director'];
const LAST = ['episode', 'clip'];
const PAUSE = 130;

const saved = () => JSON.parse(SecureStore.getItem(RECENT) ?? '[]') as string[];

export default function Search() {
  const edge = useSafeAreaInsets();
  const [text, setText] = useState('');
  const [hubs, setHubs] = useState<Hub[] | null>(null);
  const [failure, setFailure] = useState('');
  const [recent, setRecent] = useState(saved);
  const wanted = text.trim();

  useEffect(() => {
    setFailure('');
    if (!wanted) return setHubs(null);
    const stop = new AbortController();
    const timer = setTimeout(async () => {
      try {
        const found = await get('/hubs/search', { query: wanted, limit: 24, includeCollections: 1 }, stop.signal);
        setHubs((found.Hub ?? []).filter((hub) => NAMES[hub.type] && (hub.Metadata?.some(showable) || (PEOPLE.includes(hub.type) && hub.Directory?.length))).sort((a, b) => Number(LAST.includes(a.type)) - Number(LAST.includes(b.type))));
      } catch (error) {
        if (!stop.signal.aborted) setFailure((error as Error).message);
      }
    }, PAUSE);
    return () => {
      clearTimeout(timer);
      stop.abort();
    };
  }, [wanted]);

  useEffect(() => {
    if (wanted.length < 2 || !hubs?.length) return;
    const timer = setTimeout(() => {
      const next = [wanted, ...saved().filter((other) => !wanted.toLowerCase().startsWith(other.toLowerCase()))].slice(0, 8);
      SecureStore.setItem(RECENT, JSON.stringify(next));
      setRecent(next);
    }, 2000);
    return () => clearTimeout(timer);
  }, [wanted, hubs]);

  const colors = hubs?.find((hub) => hub.Metadata?.length)?.Metadata?.[0]?.UltraBlurColors;
  const results = failure ? (
    <Notice icon="offline" title="Search did not work" text={failure} />
  ) : hubs && !hubs.length ? (
    <Notice icon="search" title={`Nothing found for “${wanted}”`} text="Try fewer letters, or the name of an actor." />
  ) : hubs ? (
    hubs.map((hub) =>
      PEOPLE.includes(hub.type) ? (
        <Shelf key={hub.type} title={NAMES[hub.type]} items={[...new Map((hub.Directory ?? []).map((entry) => [entry.tag, entry])).values()]} width={PERSON} keyOf={(entry) => String(entry.id)} draw={(entry, _, onFocus, width) => <Person person={{ id: entry.id, tag: entry.tag ?? '', thumb: entry.thumb }} width={width} onFocus={onFocus} />} />
      ) : (
        <HubShelf key={hub.type} caption hub={{ ...hub, title: NAMES[hub.type]!, Metadata: [...new Map((hub.Metadata ?? []).filter(showable).map((item) => [item.ratingKey, item])).values()] }} />
      ),
    )
  ) : recent.length ? (
    <View style={{ paddingLeft: gutter + rail, paddingRight: gutter, gap: size(4, 10) }}>
      <Words size="s" tone="faint" weight="medium" style={{ marginBottom: size(4, 12) }}>Recent searches</Words>
      {recent.map((entry) => (
        <Target key={entry} label={`Search for ${entry}`} onPress={() => setText(entry)} lift={1.02} style={{ alignSelf: tv ? 'flex-start' : 'stretch' }}>
          {(reach) => (
            <View style={{ flexDirection: 'row', alignItems: 'center', gap: size(12, 20), height: size(46, 72), paddingHorizontal: size(0, 24), borderRadius: round.full, backgroundColor: reach.focused && tv ? palette.text : undefined }}>
              <Icon name="clock" color={reach.focused && tv ? palette.bg : palette.faint} />
              <Words style={reach.focused && tv ? { color: palette.bg } : undefined}>{entry}</Words>
            </View>
          )}
        </Target>
      ))}
    </View>
  ) : (
    <Notice icon="search" title="Find something to watch" text="Search by title or by the people in it." />
  );

  if (tv)
    return (
      <View style={{ flex: 1, flexDirection: 'row' }}>
        <Backdrop colors={colors} />
        <View style={{ width: far(560) + gutter + rail, paddingLeft: gutter + rail, paddingTop: far(90) }}>
          <Keys text={text} onText={setText} />
        </View>
        <ScrollView style={{ flex: 1, marginLeft: -(gutter + rail) + far(60) }} contentContainerStyle={{ flexGrow: 1, gap: far(48), paddingTop: far(90), paddingBottom: far(90) }} showsVerticalScrollIndicator={false}>{results}</ScrollView>
      </View>
    );
  return (
    <View style={{ flex: 1 }}>
      <Backdrop colors={colors} />
      <View style={{ paddingTop: edge.top + 12, paddingHorizontal: gutter, paddingLeft: gutter + rail, paddingBottom: 14 }}>
        <View style={{ flexDirection: 'row', alignItems: 'center', height: 50, borderRadius: round.full, borderWidth: 1.5, borderColor: palette.lineStrong, backgroundColor: palette.wash, paddingHorizontal: 16, gap: 10 }}>
          <Icon name="search" color={palette.faint} />
          <TextInput value={text} onChangeText={setText} placeholder="Films, shows and people" placeholderTextColor={palette.faint} selectionColor={palette.accent} keyboardAppearance={'dark'} returnKeyType="search" autoCorrect={false} accessibilityLabel="Search" style={{ flex: 1, height: 50, color: palette.text, fontFamily: font.text, fontSize: type.l, paddingVertical: 0 }} />
          {text ? <Target label="Clear" onPress={() => setText('')}>{() => <View style={{ padding: 6 }}><Icon name="close" size={18} color={palette.soft} /></View>}</Target> : null}
        </View>
      </View>
      <ScrollView keyboardShouldPersistTaps="handled" keyboardDismissMode="on-drag" showsVerticalScrollIndicator={false} contentContainerStyle={{ flexGrow: 1, gap: 28, paddingTop: 8, paddingBottom: tabBar + edge.bottom + 24 }}>{results}</ScrollView>
    </View>
  );
}
