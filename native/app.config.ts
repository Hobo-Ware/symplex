import type { ExpoConfig } from 'expo/config';

const isTV = process.env.EXPO_TV === '1';
const NIGHT = '#0b0f11';

const config: ExpoConfig = {
  name: 'SymPlex',
  slug: 'symplex',
  scheme: 'symplex',
  version: '0.1.0',
  orientation: 'default',
  userInterfaceStyle: 'dark',
  web: { output: 'single' },
  icon: './assets/icon.png',
  ios: {
    bundleIdentifier: 'dev.hoboware.symplex',
    supportsTablet: true,
    infoPlist: {
      NSAppTransportSecurity: { NSAllowsArbitraryLoads: true },
      NSLocalNetworkUsageDescription: 'SymPlex looks for your media server on this network.',
      UIBackgroundModes: ['audio'],
      ITSAppUsesNonExemptEncryption: false,
    },
  },
  android: {
    package: 'dev.hoboware.symplex',
    adaptiveIcon: { foregroundImage: './assets/icon-front.png', backgroundColor: '#10181a' },
  },
  plugins: [
    ['expo-router', { asyncRoutes: { web: false } }],
    ['expo-video', { supportsBackgroundPlayback: true, supportsPictureInPicture: true }],
    'expo-font',
    'expo-secure-store',
    ['expo-splash-screen', { backgroundColor: NIGHT, image: './assets/splash.png', imageWidth: 120 }],
    ['expo-build-properties', { android: { usesCleartextTraffic: true }, ios: { deploymentTarget: '16.4' } }],
    [
      '@react-native-tvos/config-tv',
      {
        isTV,
        tvosDeploymentTarget: '16.4',
        androidTVBanner: './assets/tv-banner.png',
        appleTVImages: {
          iconLayers: { front: './assets/tv/front-1280x768.png', back: './assets/tv/back-1280x768.png' },
          iconSmallLayers: { front: './assets/tv/front-400x240.png', back: './assets/tv/back-400x240.png' },
          iconSmall2xLayers: { front: './assets/tv/front-800x480.png', back: './assets/tv/back-800x480.png' },
          topShelf: './assets/tv/shelf-1920x720.png',
          topShelf2x: './assets/tv/shelf-3840x1440.png',
          topShelfWide: './assets/tv/shelf-2320x720.png',
          topShelfWide2x: './assets/tv/shelf-4640x1440.png',
        },
      },
    ],
  ],
  experiments: { typedRoutes: false, reactCompiler: true },
};

export default config;
