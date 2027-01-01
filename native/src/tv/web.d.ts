declare module 'react-native-web' {
  import type * as native from 'react-native';
  import type { ComponentType, ReactElement, Ref } from 'react';

  type Web<Props, Node = HTMLElement> = ComponentType<Omit<Props, 'ref'> & { ref?: Ref<Node>; dataSet?: Record<string, string | undefined>; tabIndex?: number }>;

  export type ViewProps = Omit<native.ViewProps, 'ref'>;
  export type TextProps = Omit<native.TextProps, 'ref'>;
  export type TextInputProps = Omit<native.TextInputProps, 'ref'>;
  export type { PressableProps, ScrollViewProps, ViewStyle } from 'react-native';
  export const View: Web<native.ViewProps>;
  export const Text: Web<native.TextProps>;
  export const TextInput: Web<native.TextInputProps, HTMLInputElement>;
  export const StyleSheet: typeof native.StyleSheet;
  export const Dimensions: typeof native.Dimensions;
  export const Platform: typeof native.Platform;
  export const unstable_createElement: (type: string, props: object) => ReactElement;
}
declare module 'react-native-web/dist/index' {
  export * from 'react-native-web';
}
declare module 'react-dom' {
  export const createPortal: (children: import('react').ReactNode, into: Element) => import('react').ReactPortal;
}
