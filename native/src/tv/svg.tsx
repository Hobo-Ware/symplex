import { createElement, type ReactNode } from 'react';

type Props = Record<string, unknown> & { children?: ReactNode };

const tag =
  (name: string) =>
  ({ testID, ...props }: Props) =>
    createElement(name, props);

const Svg = tag('svg');
export default Svg;
export { Svg };
export const Circle = tag('circle');
export const Defs = tag('defs');
export const Ellipse = tag('ellipse');
export const Line = tag('line');
export const LinearGradient = tag('linearGradient');
export const Path = tag('path');
export const Polygon = tag('polygon');
export const Polyline = tag('polyline');
export const Rect = tag('rect');
export const Stop = tag('stop');
