/** The plain types and constants the map's layout shares with the page. */

export type MapLayoutMode = 'grouped' | 'free';

/** Small networks have room to identify every Worker. Denser ones
 * start with a ranked set, with room for a selection or hover. */
export const smallNetworkLimit = 12;

/** What a Worker with no answer reads as. The page passes it in its own language. */
export type NoAnswerWords = {
	/** The reading for the Attribute with this name, such as "No Department". */
	label: (attributeName: string) => string;
	/** Added beside that reading when a real answer reads the same, such as "No selection". */
	description: string;
};
