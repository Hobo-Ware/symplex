import { StyleSheet, type ViewStyle } from 'react-native-web';

type Any = ViewStyle & Record<string, unknown>;

const sheet = document.head.appendChild(document.createElement('style'));
const known = new Set<string>();

function rule(text: string) {
  if (known.has(text)) return;
  known.add(text);
  sheet.appendChild(document.createTextNode(text));
}

rule('[data-gy]>*{--mt:0px}[data-gx]>*{--ml:0px}');

const inFlow = ':not([data-abs])';

export type Css = { style: Any; mark: Record<string, string | undefined>; vars: [string, string][] };

/** Old sets have no `gap` between flex children and no `inset`, so both are rebuilt from margins and sides. */
export function css(given: unknown): Css {
  const style = { ...(StyleSheet.flatten(given as ViewStyle) as Any | undefined) };
  const mark: Css['mark'] = {};
  const vars: Css['vars'] = [];
  if (style.inset !== undefined) {
    const { inset } = style;
    delete style.inset;
    for (const side of ['top', 'right', 'bottom', 'left']) style[side] ??= inset;
  }
  if (style.experimental_backgroundImage) {
    style.backgroundImage = style.experimental_backgroundImage;
    delete style.experimental_backgroundImage;
  }
  const row = String(style.flexDirection).startsWith('row');
  const across = (style.columnGap ?? style.gap) as number | undefined;
  const down = (style.rowGap ?? style.gap) as number | undefined;
  delete style.gap;
  delete style.rowGap;
  delete style.columnGap;
  if (style.flexWrap === 'wrap' && (across || down)) {
    const id = `${across ?? 0}_${down ?? 0}`;
    mark.gw = id;
    rule(`[data-gw="${id}"]>${inFlow}{margin-right:${across ?? 0}px;margin-bottom:${down ?? 0}px}`);
    style.marginRight = ((style.marginRight as number) ?? 0) - (across ?? 0);
    style.marginBottom = ((style.marginBottom as number) ?? 0) - (down ?? 0);
  } else if (row && across) {
    mark.gx = String(across);
    rule(`[data-gx="${across}"]>${inFlow}~${inFlow}{margin-left:calc(${across}px + var(--ml))}`);
  } else if (!row && down) {
    mark.gy = String(down);
    rule(`[data-gy="${down}"]>${inFlow}~${inFlow}{margin-top:calc(${down}px + var(--mt))}`);
  }
  const top = style.marginTop ?? style.marginVertical;
  const left = style.marginLeft ?? style.marginHorizontal;
  if (typeof top === 'number') vars.push(['--mt', `${top}px`]);
  if (typeof left === 'number') vars.push(['--ml', `${left}px`]);
  if (style.position === 'absolute') mark.abs = '';
  return { style, mark, vars };
}
