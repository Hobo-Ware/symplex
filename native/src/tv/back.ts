import { router } from 'expo-router';
import { device, exitApp } from './device';

export function goBack() {
  const { session } = require('../lib/server') as typeof import('../lib/server');
  if (session.get().stage === 'ready' && router.canGoBack()) return router.back();
  if (device.kind === 'lg') return exitApp();
  const { openSheet } = require('../parts/Sheet') as typeof import('../parts/Sheet');
  openSheet({ title: 'Close SymPlex?', entries: [{ label: 'Stay', icon: 'back', run: () => {} }, { label: 'Close SymPlex', icon: 'close', run: exitApp }] });
}
