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

<li class="grid grid-cols-[32px_minmax(0,1fr)] border-t border-line py-6">
	<span class="text-heading leading-snug font-bold text-muted tabular-nums">{number}</span>
	<div class="flex min-w-0 flex-col gap-3 text-body leading-normal">
		<div class="flex flex-wrap items-baseline justify-between gap-x-4">
			<h2 class="text-heading leading-snug font-bold tracking-[-0.02em]">{title}</h2>
			{#if mark}<span class="text-meta text-muted">{mark}</span>{/if}
		</div>
		{@render children()}
	</div>
</li>
