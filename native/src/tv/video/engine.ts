export type Heard = {
  ready(): void;
  stalled(yes: boolean): void;
  moved(): void;
  playing(yes: boolean): void;
  ended(): void;
  failed(message: string): void;
};

export type Engine = {
  /** What shows the picture. One that draws under the page needs the page to be see-through. */
  element: HTMLElement;
  under: boolean;
  open(uri: string, pieces: boolean): void;
  play(): void;
  pause(): void;
  seek(seconds: number): void;
  rate(speed: number): void;
  time(): number;
  duration(): number;
  buffered(): number;
  /** The app was put away or brought back. */
  away(): void;
  back(): void;
  close(): void;
};

export const FAILED = 'This file did not play.';
export const UNREACHED = 'The server is not answering';
/** A file a set cannot read often just stays silent, so it gets this long before the server takes over. */
export const OPEN_WAIT = 20_000;
