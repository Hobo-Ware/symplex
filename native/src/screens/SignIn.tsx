import { useEffect, useState } from 'react';
import { BackHandler, TVEventControl, View } from 'react-native';
import Animated, { useAnimatedStyle, useSharedValue, withRepeat, withTiming } from 'react-native-reanimated';
import { usePairing } from '../lib/pair';
import { createOwner, leaveServer, needsOwner, type ServerError, session, signIn } from '../lib/server';
import { useStore } from '../lib/store';
import { palette } from '../look/palette';
import { far, size, tv } from '../look/sizes';
import { Button } from '../parts/Button';
import { Field } from '../parts/Field';
import { Words } from '../parts/Words';
import { Entrance } from './Entrance';

const SHORTEST = 8;

export function SignInScreen() {
  const address = useStore(session, (now) => now.address.replace(/^http:\/\//, ''));
  const server = useStore(session, (now) => now.name || now.address.replace(/^https?:\/\//, ''));
  const [owner, setOwner] = useState<{ needed: boolean; code: boolean }>({ needed: false, code: false });
  const [name, setName] = useState('');
  const [password, setPassword] = useState('');
  const [code, setCode] = useState('');
  const [problem, setProblem] = useState('');
  const [busy, setBusy] = useState(false);
  const [typing, setTyping] = useState(!tv);
  const pairing = usePairing(!typing);

  useEffect(() => void needsOwner().then(setOwner), []);
  useEffect(() => {
    if (!tv || !typing || pairing.unsupported) return;
    TVEventControl.enableTVMenuKey();
    const back = BackHandler.addEventListener('hardwareBackPress', () => {
      setTyping(false);
      return true;
    });
    return () => {
      back.remove();
      TVEventControl.disableTVMenuKey();
    };
  }, [typing, pairing.unsupported]);

  async function submit() {
    if (!name.trim() || !password || (owner.code && !code.trim())) return setProblem('Fill in every field.');
    if (owner.needed && password.length < SHORTEST) return setProblem(`Use at least ${SHORTEST} characters for the password.`);
    setBusy(true);
    setProblem('');
    try {
      if (owner.needed) await createOwner(name.trim(), password, code.trim());
      else await signIn(name.trim(), password);
    } catch (error) {
      const { status, message } = error as ServerError;
      setProblem(status === 401 ? 'That name and password do not match.' : status === 403 && owner.needed ? 'That setup code is not right.' : status === 429 ? 'Too many tries. Wait a minute, then try again.' : message);
      setBusy(false);
    }
  }

  const welcome = owner.needed ? 'Welcome to SymPlex' : 'Welcome back';

  if (!typing && !pairing.unsupported)
    return (
      <Entrance title={welcome} text={owner.needed ? 'This server has no owner yet. Connect this TV from a phone or computer at home.' : `Sign in to ${server}.`}>
        <View style={{ gap: far(6) }}>
          <Words tone="soft">On your phone or computer, open</Words>
          <Words size="xl" weight="medium">{`${address}/web/tv`}</Words>
        </View>
        <View style={{ gap: far(6), marginBottom: far(14) }}>
          <Words tone="soft">and type this code</Words>
          <Words weight="title" accessibilityLabel={pairing.code.split('').join(' ')} accessibilityLiveRegion="polite" style={{ fontSize: far(132), lineHeight: far(156), letterSpacing: far(20), height: far(156) }}>{pairing.code}</Words>
          <Waiting trouble={pairing.trouble} />
        </View>
        <Button label="Use a name and password instead" quiet first onPress={() => setTyping(true)} />
        <Button label="Use another server" quiet onPress={leaveServer} />
      </Entrance>
    );

  return (
    <Entrance title={welcome} text={owner.needed ? 'Create the owner of this server. It stays on that computer.' : `Sign in to ${server}.`}>
      <Field label="Name" value={name} onChangeText={setName} textContentType="username" autoComplete="username" first returnKeyType="next" />
      <Field label="Password" value={password} onChangeText={setPassword} secureTextEntry textContentType={owner.needed ? 'newPassword' : 'password'} autoComplete={owner.needed ? 'new-password' : 'current-password'} returnKeyType="go" onSubmitEditing={submit} />
      {owner.code ? <Field label="Setup code, from the server's log" value={code} onChangeText={setCode} /> : null}
      <Button label={owner.needed ? 'Create owner' : 'Sign in'} main busy={busy} onPress={submit} />
      <Words size="s" tone="danger" accessibilityLiveRegion="polite" style={{ minHeight: size(22, 38) }}>{problem}</Words>
      {tv && !pairing.unsupported ? <Button label="Sign in with a code instead" onPress={() => setTyping(false)} /> : null}
      <Button label="Use another server" onPress={leaveServer} />
    </Entrance>
  );
}

const WAITING = { '': 'Waiting for you to connect', away: 'The server is not answering. Trying again.', full: 'Too many TVs are asking for a code. Trying again.' };

function Waiting({ trouble }: { trouble: keyof typeof WAITING }) {
  const glow = useSharedValue(1);
  useEffect(() => glow.set(withRepeat(withTiming(0.25, { duration: 1200 }), -1, true)), [glow]);
  const breath = useAnimatedStyle(() => ({ opacity: glow.value }));
  return (
    <View style={{ flexDirection: 'row', alignItems: 'center', gap: far(16) }}>
      <Animated.View style={[{ width: far(14), height: far(14), borderRadius: far(7), backgroundColor: trouble ? palette.danger : palette.accent }, breath]} />
      <Words size="s" tone="faint">{WAITING[trouble]}</Words>
    </View>
  );
}
