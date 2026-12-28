import Body from './table-body.svelte';
import Caption from './table-caption.svelte';
import Cell from './table-cell.svelte';
import Head from './table-head.svelte';
import Header from './table-header.svelte';
import Row from './table-row.svelte';
import Root from './table.svelte';

/** @public Used as Table.* in Svelte markup, which Knip cannot trace. */
export { Root, Body, Caption, Cell, Head, Header, Row };
