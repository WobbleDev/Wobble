import Action from './alert-dialog-action.svelte';
import Cancel from './alert-dialog-cancel.svelte';
import Content from './alert-dialog-content.svelte';
import Description from './alert-dialog-description.svelte';
import Footer from './alert-dialog-footer.svelte';
import Header from './alert-dialog-header.svelte';
import Title from './alert-dialog-title.svelte';
import Root from './alert-dialog.svelte';

/** @public Used as AlertDialog.* in Svelte markup, which Knip cannot trace. */
export { Root, Title, Action, Cancel, Footer, Header, Content, Description };
