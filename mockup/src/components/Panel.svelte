<script lang="ts">
	import type { Snippet } from 'svelte';

	interface PanelProps {
		label: string;
		width?: number;
		isSquare?: boolean;
		children: Snippet;
	}

	let { label, width = 520, isSquare = false, children }: PanelProps = $props();
</script>

<div class="absolute inset-0 z-40 bg-bg/70" role="presentation">
	<div
		class="absolute top-1/2 left-1/2 flex -translate-x-1/2 -translate-y-1/2 flex-col border border-line bg-bg"
		style="width: {width}px;{isSquare ? ` height: ${width}px` : ''}"
		role="dialog"
		aria-modal="true"
		aria-label={label}
	>
		{@render children()}
	</div>
</div>
