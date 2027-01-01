/** Pages opened from a file may not rewrite their address, so the router keeps its history to itself. */
export const createBrowserHistoryAdapter = () => ({ apply: () => {}, listen: () => () => {} });
