import Close from './dialog-close.svelte';
import Content from './dialog-content.svelte';
import Description from './dialog-description.svelte';
import Footer from './dialog-footer.svelte';
import Header from './dialog-header.svelte';
import Title from './dialog-title.svelte';
import Root from './dialog.svelte';

/** @public Used as Dialog.* in Svelte markup, which Knip cannot trace. */
export { Root, Title, Footer, Header, Content, Description, Close, Root as Dialog };
