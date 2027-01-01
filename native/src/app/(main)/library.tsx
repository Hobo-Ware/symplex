import { count } from '@web/lib/format';
import type { Item } from '@web/lib/types';
import { useRef, useState } from 'react';
import { TVFocusGuideView, View } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { get, session } from '../../lib/server';
import { useStore } from '../../lib/store';
import { far, gutter, rail, size } from '../../look/sizes';
import { Backdrop } from '../../parts/Backdrop';
import { Button } from '../../parts/Button';
import { Grid, type GridHandle } from '../../parts/Grid';
import { letterAt, Letters, useLetters } from '../../parts/Letters';
import { Notice } from '../../parts/Notice';
import { Pills } from '../../parts/Pills';
import { type Entry, openSheet } from '../../parts/Sheet';
import { toast } from '../../parts/Toasts';
import { Words } from '../../parts/Words';

const SORTS = [
  { key: 'titleSort', label: 'Title', up: 'A to Z', down: 'Z to A', startsDown: false },
  { key: 'addedAt', label: 'Date added', up: 'Oldest first', down: 'Newest first', startsDown: true },
  { key: 'originallyAvailableAt', label: 'Release date', up: 'Oldest first', down: 'Newest first', startsDown: true },
  { key: 'audienceRating', label: 'Rating', up: 'Lowest first', down: 'Highest first', startsDown: true },
  { key: 'lastViewedAt', label: 'Last watched', up: 'Oldest first', down: 'Newest first', startsDown: true },
];
const FIELDS = [
  { key: 'genre', label: 'Genre' },
  { key: 'decade', label: 'Decade' },
  { key: 'contentRating', label: 'Age rating' },
];
const LONG = 60;

type Picked = Record<string, { value: string; name: string }>;

export default function Library() {
  const edge = useSafeAreaInsets();
  const sections = useStore(session, (now) => now.sections).filter((section) => section.type === 'movie' || section.type === 'show');
  const [chosen, setChosen] = useState(sections[0]?.key ?? '');
  const [sort, setSort] = useState('titleSort');
  const [picked, setPicked] = useState<Picked>({});
  const [first, setFirst] = useState<Item>();
  const [total, setTotal] = useState(0);
  const [here, setHere] = useState(0);
  const grid = useRef<GridHandle>(null);
  const section = sections.find((entry) => entry.key === chosen) ?? sections[0];
  const type = section?.type === 'show' ? 2 : 1;
  const plain = sort === 'titleSort' && !Object.keys(picked).length;
  const letters = useLetters(section?.key, type, plain && total > LONG);

  if (!section) return <Notice icon="library" title="No film or show library yet" text="Add one on your server, and it appears here." />;

  const [field, down] = [sort.split(':')[0]!, sort.endsWith(':desc')];
  const order = SORTS.find((entry) => entry.key === field)!;

  const chooseSort = () =>
    openSheet({
      title: 'Sort by',
      entries: SORTS.map((entry) => {
        const on = entry.key === field;
        const next = on ? !down : entry.startsDown;
        return { label: entry.label, on, note: on ? (down ? entry.down : entry.up) : undefined, run: () => setSort(next ? `${entry.key}:desc` : entry.key) };
      }),
    });

  async function chooseValue({ key, label }: (typeof FIELDS)[number]) {
    try {
      const values = (await get(`/library/sections/${section!.key}/${key}`, { type })).Directory ?? [];
      const clear: Entry = { label: 'Any', on: !picked[key], run: () => setPicked(({ [key]: _, ...rest }) => rest) };
      openSheet({ title: label, entries: [clear, ...values.map((entry) => ({ label: entry.title, on: picked[key]?.value === entry.key, run: () => setPicked((now) => ({ ...now, [key]: { value: entry.key, name: entry.title } })) }))] });
    } catch (error) {
      toast((error as Error).message);
    }
  }

  const unwatched = type === 2 ? 'unwatchedLeaves' : 'unwatched';
  const chooseFilter = () =>
    openSheet({
      title: 'Show only',
      entries: [
        { label: 'Not watched yet', on: !!picked[unwatched], run: () => setPicked(({ [unwatched]: known, ...rest }) => (known ? rest : { ...rest, [unwatched]: { value: '1', name: 'Not watched yet' } })) },
        ...FIELDS.map((entry) => ({ label: entry.label, note: picked[entry.key]?.name, more: true, run: () => void chooseValue(entry) })),
        ...(Object.keys(picked).length ? [{ label: 'Show everything', run: () => setPicked({}) }] : []),
      ],
    });

  const choose = (key: string) => {
    setChosen(key);
    setTotal(0);
    setPicked({});
  };

  const names = Object.values(picked).map((entry) => entry.name);
  const inset = gutter + rail;
  const header = (
    <View style={{ marginLeft: -inset + size(6, 18), marginRight: -gutter, paddingTop: edge.top + size(12, 56), paddingBottom: size(16, 36), gap: size(14, 28) }}>
      <TVFocusGuideView autoFocus style={{ flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', paddingLeft: inset, paddingRight: gutter + size(0, 60), gap: 12 }}>
        <View style={{ flex: 1 }}>
          <Words size="title" weight="title" numberOfLines={1} accessibilityRole="header" style={{ fontSize: size(30, 60), lineHeight: size(36, 70) }}>{section.title}</Words>
          <Words size="s" tone="faint" numbers numberOfLines={1}>{[total ? count(total, type === 2 ? 'show' : 'film') : ' ', ...names].join(' · ')}</Words>
        </View>
        <Button label={`Sort by ${order.label}`} icon="sort" short on={sort !== 'titleSort'} onPress={chooseSort} />
        <Button label="Filter" icon="filter" short on={names.length > 0} onPress={chooseFilter} />
      </TVFocusGuideView>
      {sections.length > 1 ? <Pills items={sections.map((entry) => ({ key: entry.key, label: entry.title }))} chosen={section.key} onChoose={choose} /> : null}
    </View>
  );

  const params = { type, sort, ...Object.fromEntries(Object.entries(picked).map(([key, entry]) => [key, entry.value])) };
  return (
    <View style={{ flex: 1 }}>
      <Backdrop colors={first?.UltraBlurColors} />
      <Grid ref={grid} key={section.key} path={`/library/sections/${section.key}/all`} params={params} header={header} empty={names.length ? 'Nothing matches' : 'This library is empty'} onFirst={setFirst} onTotal={setTotal} onSeen={(at) => setHere(letterAt(letters, at))} right={letters.length ? size(6, 40) : 0} />
      <Letters letters={letters} here={here} onPick={(letter) => void grid.current?.scrollToIndex({ index: letter.from, animated: false, viewOffset: -size(edge.top + 8, far(60)) })} />
    </View>
  );
}
