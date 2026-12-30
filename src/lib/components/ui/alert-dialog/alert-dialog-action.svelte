<script lang="ts">
	import { AlertDialog as AlertDialogPrimitive } from 'bits-ui';
	import {
		buttonVariants,
		type ButtonVariant,
		type ButtonSize,
		type ButtonTarget
	} from '#lib/components/ui/button/index.ts';
	import { cn } from '#lib/utils.ts';

	let {
		ref = $bindable(null),
		class: className,
		variant = 'default',
		size = 'default',
		tapTarget = 'wideCompact',
		...restProps
	}: AlertDialogPrimitive.ActionProps & {
		variant?: ButtonVariant;
		size?: ButtonSize;
		tapTarget?: ButtonTarget;
	} = $props();
</script>

<AlertDialogPrimitive.Action
	bind:ref
	data-slot="alert-dialog-action"
	class={cn(buttonVariants({ variant, size, tapTarget }), className)}
	{...restProps}
/>
