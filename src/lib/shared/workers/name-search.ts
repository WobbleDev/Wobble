/**
 * A search key only. Keep the name, ordering and record identity untouched.
 * Strip marks on Latin letters so "Garcia" finds "García". Marks on other
 * scripts can be part of the letter or vowel and stay significant.
 */
export function workerNameForSearch(value: string): string {
	return value
		.trim()
		.toLowerCase()
		.normalize('NFD')
		.replace(/(\p{Script=Latin})\p{M}+/gu, '$1')
		.normalize('NFC')
		.replace(/[‘’ʼ]/gu, "'")
		.replace(/[‐‑]/gu, '-')
		.replace(/\s+/gu, ' ');
}
