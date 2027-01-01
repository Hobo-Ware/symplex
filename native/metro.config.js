const { getDefaultConfig } = require('expo/metro-config');
const path = require('node:path');

const config = getDefaultConfig(__dirname);
const web = path.resolve(__dirname, '../web/src');
const app = path.join(__dirname, 'src') + path.sep;
const tv = path.join(__dirname, 'src/tv') + path.sep;

const TV = {
  'react-native-reanimated': 'motion.tsx',
  '@shopify/flash-list': 'list.tsx',
  'expo-image': 'image.tsx',
  'expo-blur': 'stubs.tsx',
  'react-native-gesture-handler': 'stubs.tsx',
  'react-native-worklets': 'stubs.tsx', 'expo-linking': 'stubs.tsx',
  'expo-video': 'video/index.tsx',
  'expo-splash-screen': 'splash.ts',
  'react-native-svg': 'svg.tsx',
  'expo-secure-store': 'modules/secure-store.ts',
  'expo-network': 'modules/network.ts',
};
const NATIVE = /^react-native(-web\/dist(\/cjs)?\/(index|exports\/(View|Text|TextInput|Pressable|ScrollView|Modal|Platform|Dimensions|BackHandler)))?$/;

function forTheWeb(from, name) {
  if (from.includes(`expo-router${path.sep}build${path.sep}`)) {
    if (name === './ExpoRoot' && from.endsWith('qualified-entry.js')) return 'root.tsx';
    if (name.endsWith('global-state/browserHistoryAdapter')) return 'history.ts';
    if (name === './SafeAreaProvider' && from.endsWith(`${path.sep}ExpoRoot.js`)) return 'pages.tsx';
  }
  if (name === 'react-native-svg' && from.includes(`${path.sep}lucide-react-native${path.sep}`)) return TV[name];
  if (!from.startsWith(app) || from.startsWith(tv)) return;
  if (name.endsWith('.hand')) return 'hand.tsx';
  const native = NATIVE.exec(name);
  if (!native) return TV[name];
  const part = native[4];
  if (!part) return 'rn.ts';
  return part === 'Platform' || part === 'Dimensions' || part === 'BackHandler' ? `${part.toLowerCase()}.ts` : `${part}.tsx`;
}

config.watchFolders = [web];
config.resolver.nodeModulesPaths = [path.resolve(__dirname, 'node_modules')];
config.resolver.resolveRequest = (context, name, platform) => {
  const file = platform === 'web' && forTheWeb(context.originModulePath, name);
  return file ? { type: 'sourceFile', filePath: tv + file } : context.resolveRequest(context, name, platform);
};

module.exports = config;
