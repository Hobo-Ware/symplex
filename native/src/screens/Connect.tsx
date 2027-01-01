import { parse, useLinkingURL } from 'expo-linking';
import { useEffect, useRef, useState } from 'react';
import { ActivityIndicator, View } from 'react-native';
import Animated, { FadeIn, interpolateColor, useAnimatedStyle } from 'react-native-reanimated';
import { type Found, findServers } from '../lib/find';
import { tidyAddress } from '../lib/address';
import { connect, forgetServer, knownServers, meet, session } from '../lib/server';
import { palette } from '../look/palette';
import { round, size, tv } from '../look/sizes';
import { Button } from '../parts/Button';
import { Field } from '../parts/Field';
import { Icon } from '../parts/Icon';
import { openSheet } from '../parts/Sheet';
import { type Reach, Target } from '../parts/Target';
import { Words } from '../parts/Words';
import { Entrance } from './Entrance';

export function ConnectScreen() {
  const [known, setKnown] = useState(knownServers);
  const [found, setFound] = useState<Found[]>([]);
  const [looking, setLooking] = useState(true);
  const [typed, setTyped] = useState(() => (tv ? session.get().address.replace(/^http:\/\//, '') : ''));
  const [busy, setBusy] = useState('');
  const [problem, setProblem] = useState('');
  const gone = useRef(false);

  const followed = useLinkingURL();
  useEffect(() => {
    const given = followed ? parse(followed) : null;
    if (given?.hostname === 'server' && typeof given.queryParams?.address === 'string') setTyped(given.queryParams.address);
  }, [followed]);

  const look = () => {
    setLooking(true);
    void findServers((next) => setFound((now) => (now.some((other) => other.address === next.address) ? now : [...now, next])), () => gone.current).finally(() => !gone.current && setLooking(false));
  };
  useEffect(() => {
    gone.current = false;
    look();
    return () => void (gone.current = true);
  }, []);

  async function choose(address: string, name = '', token = '') {
    if (!address) return setProblem('Type the address of your server, such as 192.168.1.20');
    setBusy(address);
    setProblem('');
    try {
      await meet(address);
      await connect({ address, name, token });
    } catch {
      setProblem(`Nothing answered at ${address}. Check the address and that the server is running.`);
      setBusy('');
    }
  }

  const fresh = found.filter((server) => !known.some((other) => other.address === server.address));
  const list = [...known, ...fresh.map((server) => ({ ...server, token: '' }))];
  return (
    <Entrance title="Find your server" text="Your films and shows stay on your own server. Pick it here, or type its address.">
      <View style={{ gap: size(8, 16), minHeight: size(64, 104) }}>
        {list.map((server, at) => (
          <Animated.View key={server.address} entering={FadeIn.duration(260)}>
            <Target
              label={`${server.name || server.address}, ${server.address}`}
              first={at === 0}
              onPress={() => choose(server.address, server.name, server.token)}
              onLongPress={() => known.some((other) => other.address === server.address) && openSheet({ title: server.name, note: server.address, entries: [{ label: 'Forget this server', icon: 'remove', danger: true, run: () => { forgetServer(server.address); setKnown(knownServers()); } }] })}
              lift={1.02}
            >
              {(reach) => <ServerLine name={server.name} address={server.address} busy={busy === server.address} reach={reach} />}
            </Target>
          </Animated.View>
        ))}
        {looking ? (
          <View style={{ flexDirection: 'row', alignItems: 'center', gap: size(12, 20), height: size(64, 104), paddingHorizontal: size(14, 28) }}>
            <ActivityIndicator />
            <Words tone="faint">Looking on this network</Words>
          </View>
        ) : list.length ? null : (
          <View style={{ flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', height: size(64, 104), gap: 12 }}>
            <Words tone="faint" style={{ flex: 1 }}>No server found on this network</Words>
            <Button label="Look again" short={!tv} icon="rewind" onPress={look} />
          </View>
        )}
      </View>
      <Field label="Address" first={tv && !list.length && !followed} value={typed} onChangeText={(next) => { setTyped(next); if (tv) setProblem(''); }} placeholder="192.168.1.20" keyboardType="url" textContentType="URL" returnKeyType="go" onSubmitEditing={() => choose(tidyAddress(typed))} />
      <Button label="Connect" main first={!!followed && !!typed} busy={!!busy && busy === tidyAddress(typed)} onPress={() => choose(tidyAddress(typed))} />
      <Words size="s" tone="danger" accessibilityLiveRegion="polite" numberOfLines={3} style={{ minHeight: size(40, 76) }}>{problem}</Words>
    </Entrance>
  );
}

function ServerLine({ name, address, busy, reach }: { name: string; address: string; busy: boolean; reach: Reach }) {
  const box = useAnimatedStyle(() => ({ borderColor: interpolateColor(reach.focus.value, [0, 1], [palette.lineStrong, palette.text]) }));
  const plain = address.replace(/^https?:\/\//, '');
  return (
    <Animated.View style={[{ flexDirection: 'row', alignItems: 'center', gap: size(14, 24), height: size(64, 104), paddingHorizontal: size(14, 28), borderRadius: round.m, borderWidth: size(1.5, 3), backgroundColor: palette.wash }, box]}>
      <Icon name="server" color={palette.accent} />
      <View style={{ flex: 1 }}>
        <Words weight="medium" numberOfLines={1}>{name || plain}</Words>
        {name && name !== plain ? <Words size="xs" tone="faint" numberOfLines={1}>{plain}</Words> : null}
      </View>
      {busy ? <ActivityIndicator /> : <Icon name="right" color={palette.faint} />}
    </Animated.View>
  );
}
