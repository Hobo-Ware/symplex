import { Tabs } from 'expo-router';
import { Platform, View } from 'react-native';
import { palette } from '../../look/palette';
import { tv } from '../../look/sizes';
import { FarPage, Nav } from '../../parts/Nav';
import { TopShade } from '../../parts/TopShade';

export default function Main() {
  return (
    <View style={{ flex: 1 }}>
      <Tabs tabBar={(props) => <Nav at={props.state.index} names={props.state.routes.map((route) => route.name)} go={(name) => { const to = props.state.routes.find((route) => route.name === name); if (to) props.navigateToTab(to.key); }} />} screenOptions={{ headerShown: false, sceneStyle: { backgroundColor: palette.bg }, animation: Platform.OS === 'web' ? 'none' : 'fade' }} screenLayout={({ children, route }) => (tv ? <FarPage name={route.name}>{children}</FarPage> : children)}>
        <Tabs.Screen name="index" />
        <Tabs.Screen name="search" />
        <Tabs.Screen name="library" />
        <Tabs.Screen name="you" />
      </Tabs>
      {tv ? null : <TopShade />}
    </View>
  );
}
