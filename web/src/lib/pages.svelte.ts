import { get, remembered, type Params } from './api';
import type { Container, Item } from './types';

const PAGE = 120;

export class PagedList {
  total = $state<number | null>(null);
  failure = $state('');
  meta = $state<Container['Meta']>();
  pages = $state<Record<number, Item[]>>({});
  #asked = new Set<number>();
  #inView = [0, 0] as [number, number];
  #stop = new AbortController();

  constructor(
    readonly path: string,
    readonly params: Params,
  ) {
    const saved = remembered(path, this.#request(0));
    if (saved) this.#keep(0, saved);
  }

  #request(page: number): Params {
    return { ...this.params, includeMeta: page === 0, includeCollections: this.params.includeCollections, 'X-Plex-Container-Start': page * PAGE, 'X-Plex-Container-Size': PAGE };
  }

  #keep(page: number, answer: Container) {
    this.pages[page] = answer.Metadata ?? [];
    this.total = answer.totalSize ?? answer.size;
    if (answer.Meta) this.meta = answer.Meta;
  }

  async load(page: number) {
    if (this.#asked.has(page)) return;
    this.#asked.add(page);
    try {
      this.#keep(page, await get(this.path, this.#request(page), this.#stop.signal));
      this.failure = '';
    } catch (error) {
      this.#asked.delete(page);
      if (!this.#stop.signal.aborted) this.failure = (error as Error).message;
    }
  }

  want = (from: number, to: number) => {
    this.#inView = [Math.floor(from / PAGE), Math.floor(Math.max(from, to - 1) / PAGE)];
    for (let page = this.#inView[0]; page <= this.#inView[1]; page++) void this.load(page);
  };

  refresh() {
    this.#asked.clear();
    for (let page = this.#inView[0]; page <= this.#inView[1]; page++) void this.load(page);
  }

  at = (index: number) => this.pages[Math.floor(index / PAGE)]?.[index % PAGE];

  stop() {
    this.#stop.abort();
  }
}
