/** The plain types and constants the map's layout shares with the page. */

export type MapLayoutMode = 'grouped' | 'free';

/** Small networks have room to identify every Worker. Denser ones
 * start with a ranked set, with room for a selection or hover. */
export const smallNetworkLimit = 12;
