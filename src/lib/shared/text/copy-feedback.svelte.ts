import { m } from '#lib/paraglide/messages.js';
import { copyText } from '#lib/shared/text/clipboard.ts';

/* Copy reports success only after the clipboard write resolved; a refused copy says so. */
export const COPY_FEEDBACK_MS = 1600;

export class CopyFeedback {
	copied = $state(false);
	error = $state('');
	private generation = 0;
	constructor(private readonly failure: () => string = m.settings_copy_failed) {}
	private timer: ReturnType<typeof setTimeout> | undefined;

	/** Clears the pending "Copied" reset; call it when the owning component unmounts. */
	dispose(): void {
		this.generation++;
		this.copied = false;
		this.error = '';
		clearTimeout(this.timer);
	}

	async copy(text: string): Promise<void> {
		const generation = ++this.generation;
		this.error = '';
		clearTimeout(this.timer);
		this.copied = false;
		try {
			await copyText(text);
			if (generation !== this.generation) return;
			this.copied = true;
			// A second click restarts the 1.6 s window instead of ending it early.
			this.timer = setTimeout(() => {
				if (generation === this.generation) this.copied = false;
			}, COPY_FEEDBACK_MS);
		} catch {
			if (generation === this.generation) this.error = this.failure();
		}
	}
}
