import { device, ownAddress } from '../device';
import { getItem } from './secure-store';

const HOME = /^(10\.\d+|192\.168|172\.(1[6-9]|2\d|3[01]))\.\d+\.\d+$/;

const hostOf = (address: string) => /^https?:\/\/([^/:]+)/.exec(address)?.[1] ?? '';

function lastServer() {
  try {
    return hostOf((JSON.parse(getItem('servers') ?? '[]') as { address: string }[])[0]?.address ?? '');
  } catch {
    return '';
  }
}

/** When the set does not say, the network of the page's server or of the last one used is the next best place to look. */
export async function getIpAddressAsync() {
  const own = device.kind === 'browser' ? '' : await ownAddress();
  return own || [globalThis.location?.hostname ?? '', lastServer()].find((host) => HOME.test(host)) || '';
}
