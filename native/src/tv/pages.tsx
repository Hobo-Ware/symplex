import { SafeAreaProvider as Provider } from 'expo-router/build/SafeAreaProvider';
import type { ComponentProps } from 'react';
import { Fade } from './fade';

export const SafeAreaProvider = ({ children, ...props }: ComponentProps<typeof Provider>) => (
  <Provider {...props}>
    {children}
    <Fade />
  </Provider>
);
