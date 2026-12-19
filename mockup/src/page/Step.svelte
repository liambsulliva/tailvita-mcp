<script lang="ts">
	import type { Snippet } from 'svelte';

	interface StepProps {
		number: number;
		title: string;
		mark?: string;
		children: Snippet;
	}

	let { number, title, mark, children }: StepProps = $props();
</script>

<li class="grid grid-cols-[24px_minmax(0,1fr)] py-3">
	<span class="text-muted tabular-nums">{number}</span>
	<div class="flex min-w-0 flex-col gap-2">
		<h2 class="flex items-baseline justify-between gap-4 font-bold">
			{title}
			{#if mark}<span class="font-normal text-muted">{mark}</span>{/if}
		</h2>
		{@render children()}
	</div>
</li>
