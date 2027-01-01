import { ScrollView, View } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { prefs, setPrefs } from '../../lib/prefs';
import { leaveServer, session, signOut } from '../../lib/server';
import { useStore } from '../../lib/store';
import { palette } from '../../look/palette';
import { gutter, rail, round, size, tabBar, tv } from '../../look/sizes';
import { Backdrop } from '../../parts/Backdrop';
import { Icon, type IconName } from '../../parts/Icon';
import { openSheet } from '../../parts/Sheet';
import { Target } from '../../parts/Target';
import { Words } from '../../parts/Words';
import { QUALITIES } from '../../player/source';

const SIZES = [['Small', 0.8], ['Normal', 1], ['Large', 1.3], ['Very large', 1.6]] as const;

export default function You() {
  const edge = useSafeAreaInsets();
  const { name, me, version, token } = useStore(session, (now) => now);
  const { quality, subtitleSize, autoplay } = useStore(prefs, (now) => now);
  const sizeName = SIZES.reduce((best, entry) => (Math.abs(entry[1] - subtitleSize) < Math.abs(best[1] - subtitleSize) ? entry : best))[0];

  const chooseQuality = () =>
    openSheet({
      title: 'Picture quality',
      note: 'Lower it when you watch over a slow connection',
      entries: [{ label: 'Original', note: 'The file as it is', on: !quality, run: () => setPrefs({ quality: '' }) }, ...QUALITIES.map((entry) => ({ label: entry.label, note: entry.note, on: quality === entry.label, run: () => setPrefs({ quality: entry.label }) }))],
    });
  const askSignOut = () =>
    openSheet({
      title: 'Sign out?',
      note: 'This TV will have to sign in again.',
      entries: [
        { label: 'Cancel', icon: 'close', run: () => {} },
        { label: 'Sign out', icon: 'leave', run: signOut },
      ],
    });
  const chooseSize = () => openSheet({ title: 'Subtitle size', entries: SIZES.map(([label, value]) => ({ label, on: label === sizeName, run: () => setPrefs({ subtitleSize: value }) })) });

  return (
    <View style={{ flex: 1 }}>
      <Backdrop />
      <ScrollView showsVerticalScrollIndicator={false} contentContainerStyle={{ paddingTop: edge.top + size(14, 72), paddingBottom: tabBar + edge.bottom + size(28, 80), paddingLeft: gutter + rail, paddingRight: gutter, gap: size(26, 44) }}>
        <View style={{ maxWidth: size(640, 1100), gap: size(26, 44) }}>
          <Words weight="title" accessibilityRole="header" style={{ fontSize: size(30, 60), lineHeight: size(36, 70) }}>Settings</Words>
          <Group title="Playing">
            <Row icon="quality" label="Picture quality" value={quality || 'Original'} onPress={chooseQuality} />
            <Row icon="subtitles" label="Subtitle size" value={sizeName} onPress={chooseSize} />
            <Row icon="next" label="Play the next episode by itself" value={autoplay ? 'On' : 'Off'} onPress={() => setPrefs({ autoplay: !autoplay })} last />
          </Group>
          <Group title="Server">
            <Row icon="server" label={name} value="Change" onPress={leaveServer} />
            {token ? <Row icon="leave" label={`Sign out${me ? `, ${me.name}` : ''}`} onPress={tv ? askSignOut : signOut} last /> : <Row icon="user" label="Sign in as someone else" onPress={signOut} last />}
          </Group>
          <Words size="xs" tone="faint">SymPlex app 0.1.0 · Server {version}</Words>
        </View>
      </ScrollView>
    </View>
  );
}

function Group({ title, children }: { title: string; children: React.ReactNode }) {
  return (
    <View style={{ gap: size(8, 16) }}>
      <Words size="s" tone="faint" weight="medium">{title}</Words>
      <View style={{ borderRadius: round.m, backgroundColor: palette.wash, overflow: 'hidden' }}>{children}</View>
    </View>
  );
}

function Row({ icon, label, value, onPress, last }: { icon: IconName; label: string; value?: string; onPress: () => void; last?: boolean }) {
  return (
    <Target label={[label, value].filter(Boolean).join(', ')} onPress={onPress} lift={1}>
      {(reach) => {
        const on = reach.focused && tv;
        return (
          <View style={{ minHeight: size(54, 92), flexDirection: 'row', alignItems: 'center', gap: size(14, 24), paddingHorizontal: size(16, 32), backgroundColor: on ? palette.text : undefined, borderBottomWidth: last ? 0 : size(0.5, 1), borderColor: palette.line }}>
            <Icon name={icon} color={on ? palette.bg : palette.soft} />
            <Words numberOfLines={2} style={{ flex: 1, color: on ? palette.bg : palette.text }}>{label}</Words>
            {value ? <Words tone="faint" style={on ? { color: palette.bg } : undefined}>{value}</Words> : null}
          </View>
        );
      }}
    </Target>
  );
}
