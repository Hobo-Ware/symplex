const RULES = '[data-hole]{background:transparent!important}[data-behind]{visibility:hidden!important}';

/** Lets a picture drawn under the page be seen: everything painted behind the box steps aside until it is undone. */
export function seeThrough(box: HTMLElement) {
  const style = document.head.appendChild(document.createElement('style'));
  style.textContent = RULES;
  const marked: [Element, string][] = [];
  const mark = (node: Element, name: string) => {
    node.setAttribute(name, '');
    marked.push([node, name]);
  };
  for (let node: Element | null = box; node; node = node.parentElement) {
    mark(node, 'data-hole');
    for (let behind = node.previousElementSibling; behind && node !== document.body; behind = behind.previousElementSibling) mark(behind, 'data-behind');
  }
  return () => {
    for (const [node, name] of marked) node.removeAttribute(name);
    style.remove();
  };
}
