import { useEffect, useState } from 'react';
import { createOwner, leaveServer, needsOwner, type ServerError, session, signIn } from '../lib/server';
import { useStore } from '../lib/store';
import { size } from '../look/sizes';
import { Button } from '../parts/Button';
import { Field } from '../parts/Field';
import { Words } from '../parts/Words';
import { Entrance } from './Entrance';

const SHORTEST = 8;

export function SignInScreen() {
  const server = useStore(session, (now) => now.name || now.address.replace(/^https?:\/\//, ''));
  const [owner, setOwner] = useState<{ needed: boolean; code: boolean }>({ needed: false, code: false });
  const [name, setName] = useState('');
  const [password, setPassword] = useState('');
  const [code, setCode] = useState('');
  const [problem, setProblem] = useState('');
  const [busy, setBusy] = useState(false);

  useEffect(() => void needsOwner().then(setOwner), []);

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

  return (
    <Entrance title={owner.needed ? 'Welcome to SymPlex' : 'Welcome back'} text={owner.needed ? 'Create the owner of this server. It stays on that computer.' : `Sign in to ${server}.`}>
      <Field label="Name" value={name} onChangeText={setName} textContentType="username" autoComplete="username" first returnKeyType="next" />
      <Field label="Password" value={password} onChangeText={setPassword} secureTextEntry textContentType={owner.needed ? 'newPassword' : 'password'} autoComplete={owner.needed ? 'new-password' : 'current-password'} returnKeyType="go" onSubmitEditing={submit} />
      {owner.code ? <Field label="Setup code, from the server's log" value={code} onChangeText={setCode} /> : null}
      <Button label={owner.needed ? 'Create owner' : 'Sign in'} main busy={busy} onPress={submit} />
      <Words size="s" tone="danger" accessibilityLiveRegion="polite" style={{ minHeight: size(22, 38) }}>{problem}</Words>
      <Button label="Use another server" onPress={leaveServer} />
    </Entrance>
  );
}
