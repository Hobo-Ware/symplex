import { ExpoRoot as Root } from 'expo-router/build/ExpoRoot';
import type { ComponentProps } from 'react';
import './pointer';
import './remote';

/** A set opens the app from a file, whose path names no page. */
export const ExpoRoot = (props: ComponentProps<typeof Root>) => <Root {...props} location="/" />;
