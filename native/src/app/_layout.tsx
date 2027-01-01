import { BricolageGrotesque_600SemiBold, BricolageGrotesque_700Bold } from '@expo-google-fonts/bricolage-grotesque';
import { Geist_400Regular, Geist_500Medium, Geist_600SemiBold } from '@expo-google-fonts/geist';
import { useFonts } from 'expo-font';
import { DarkTheme, Stack, ThemeProvider } from 'expo-router';
import * as SplashScreen from 'expo-splash-screen';
import { StatusBar } from 'expo-status-bar';
import * as SystemUI from 'expo-system-ui';
import { useEffect } from 'react';
import { View } from 'react-native';
import { GestureHandlerRootView } from 'react-native-gesture-handler';
import { useAgain } from '../lib/again';
import { begin, connect, leaveServer, meet, session } from '../lib/server';
import { turnFor } from '../lib/turn';
import { useStore } from '../lib/store';
import { palette } from '../look/palette';
import { tv } from '../look/sizes';
import { Button } from '../parts/Button';
import { Notice } from '../parts/Notice';
import { Sheet } from '../parts/Sheet';
import { Toasts } from '../parts/Toasts';
import { ConnectScreen } from '../screens/Connect';
import { SignInScreen } from '../screens/SignIn';

void SplashScreen.preventAutoHideAsync();
SplashScreen.setOptions({ duration: 260, fade: true });

const bar = tv ? {} : { statusBarStyle: 'light' as const };

export default function Root() {
  const [ready] = useFonts({ BricolageGrotesque_600SemiBold, BricolageGrotesque_700Bold, Geist_400Regular, Geist_500Medium, Geist_600SemiBold });
  const stage = useStore(session, (now) => now.stage);

  useEffect(() => {
    turnFor('pages');
    void begin();
  }, []);
  useEffect(() => void SystemUI.setBackgroundColorAsync(palette.bg), []);
  useEffect(() => {
    if (ready && stage !== 'starting') SplashScreen.hide();
  }, [ready, stage]);

  if (!ready) return null;
  return (
    <GestureHandlerRootView style={{ flex: 1, backgroundColor: palette.bg }}>
      <ThemeProvider value={{ ...DarkTheme, colors: { ...DarkTheme.colors, background: palette.bg, card: palette.bg, text: palette.text, primary: palette.accent } }}>
        <StatusBar style="light" />
        {stage === 'ready' ? (
          <Stack screenOptions={{ headerShown: false, contentStyle: { backgroundColor: palette.bg }, animation: tv ? 'fade' : 'default', ...bar }}>
            <Stack.Screen name="(main)" />
            <Stack.Screen name="watch/[id]" options={{ animation: 'fade', gestureEnabled: false, ...(tv ? {} : { statusBarHidden: true, statusBarAnimation: 'fade' as const, navigationBarHidden: true }), contentStyle: { backgroundColor: '#000' }, autoHideHomeIndicator: true }} />
          </Stack>
        ) : (
          <View style={{ flex: 1 }}>
            {stage === 'connect' ? <ConnectScreen /> : stage === 'sign-in' ? <SignInScreen /> : stage === 'offline' ? <Away /> : null}
          </View>
        )}
        <Sheet />
        <Toasts />
      </ThemeProvider>
    </GestureHandlerRootView>
  );
}

function Away() {
  const { name, address, token } = session.get();
  const again = () => connect({ name, address, token });
  useAgain(true, () => void meet(address).then(again, () => undefined));
  return (
    <View style={{ flex: 1 }}>
      <Notice icon="offline" title={`${name || 'Your server'} is not answering`} text={`Check that it is running and that this device is on the same network. We tried ${address}.`} action="Try again" onAction={() => void again()} />
      <View style={{ alignItems: 'center', paddingBottom: tv ? 90 : 60 }}>
        <Button label="Use another server" onPress={leaveServer} />
      </View>
    </View>
  );
}
