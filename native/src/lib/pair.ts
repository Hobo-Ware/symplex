import { useEffect, useState } from 'react';
import { askToPair, collectSignIn, connect, type ServerError, session } from './server';

const EVERY = 2000;

type Pairing = { code: string; trouble: '' | 'away' | 'full'; unsupported: boolean };
const NOTHING: Pairing = { code: '', trouble: '', unsupported: false };

export function usePairing(on: boolean) {
  const [pairing, setPairing] = useState(NOTHING);

  useEffect(() => {
    if (!on) return;
    let over = false;
    let secret = '';
    let timer: ReturnType<typeof setTimeout>;
    setPairing(NOTHING);

    async function step() {
      let wait = EVERY;
      try {
        if (!secret) {
          const asked = await askToPair();
          if (over) return;
          secret = asked.secret;
          setPairing({ ...NOTHING, code: asked.code });
        } else {
          const token = await collectSignIn(secret);
          if (over) return;
          const { address, name } = session.get();
          if (token) return void connect({ address, name, token });
          setPairing((now) => (now.trouble ? { ...now, trouble: '' } : now));
        }
      } catch (error) {
        if (over) return;
        const { status } = error as ServerError;
        if (status === 410) {
          secret = '';
          wait = 0;
        } else if (!secret && status >= 400 && status < 500 && status !== 429) return setPairing({ ...NOTHING, unsupported: true });
        else setPairing((now) => ({ ...now, trouble: status === 429 ? 'full' : 'away' }));
      }
      timer = setTimeout(step, wait);
    }

    void step();
    return () => {
      over = true;
      clearTimeout(timer);
    };
  }, [on]);

  return pairing;
}
