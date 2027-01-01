import * as Network from 'expo-network';

const PORT = 32400;
const AT_ONCE = 40;
const WAIT = 1400;
const EMULATOR = /^10\.0\.2\./;

export type Found = { address: string; name: string };

async function greet(address: string): Promise<Found | null> {
  const limit = new AbortController();
  const timer = setTimeout(() => limit.abort(), WAIT);
  try {
    const reply = await fetch(`${address}/identity`, { signal: limit.signal, headers: { Accept: 'application/json' } });
    const hello = (await reply.json())?.MediaContainer;
    return hello?.machineIdentifier ? { address, name: hello.friendlyName || address.replace(/^https?:\/\//, '').replace(`:${PORT}`, '') } : null;
  } catch {
    return null;
  } finally {
    clearTimeout(timer);
  }
}

/** Asks every address on the home network for a media server, and tells about each one as it answers. */
export async function findServers(tell: (found: Found) => void, stopped: () => boolean) {
  const ip = await Network.getIpAddressAsync().catch(() => '');
  const home = /^(\d+\.\d+\.\d+)\.\d+$/.exec(ip)?.[1];
  if (!home || ip === '0.0.0.0') return;
  const hosts = EMULATOR.test(ip) ? ['10.0.2.2'] : Array.from({ length: 254 }, (_, n) => `${home}.${n + 1}`);
  const ask = async () => {
    for (let host = hosts.shift(); host && !stopped(); host = hosts.shift()) {
      const found = await greet(`http://${host}:${PORT}`);
      if (found && !stopped()) tell(found);
    }
  };
  await Promise.all(Array.from({ length: AT_ONCE }, ask));
}
