<script lang="ts">
	import Screen from './components/Screen.svelte';
	import Switches from './components/Switches.svelte';
	import { app, type Button } from './lib/app.svelte';

	const KEY_MAP: Record<string, Button> = {
		ArrowUp: 'up',
		ArrowDown: 'down',
		z: 'cross',
		x: 'circle',
		p: 'ps'
	};

	let windowWidth = $state(960);
	let windowHeight = $state(544);
	const scale = $derived(
		Math.max(0.2, Math.min((windowWidth - 32) / 960, (windowHeight - 32) / 544))
	);

	const handleKeydown = (e: KeyboardEvent) => {
		const btn = KEY_MAP[e.key];
		if (!btn || e.metaKey || e.ctrlKey || e.altKey || (e.repeat && btn === 'cross')) return;
		e.preventDefault();
		app.press(btn);
	};
</script>

<svelte:window
	bind:innerWidth={windowWidth}
	bind:innerHeight={windowHeight}
	onkeydown={handleKeydown}
/>

<main class="flex min-h-dvh flex-col items-center justify-center gap-3 px-4 py-4">
	<div style="width: {960 * scale}px; height: {544 * scale}px">
		<div
			class="h-[544px] w-[960px] origin-top-left outline outline-1 outline-line"
			style="transform: scale({scale})"
		>
			<Screen />
		</div>
	</div>
	<div
		class="flex w-full flex-col gap-2 text-small text-muted"
		style="max-width: {Math.max(320, 960 * scale)}px"
	>
		<p class="text-meta text-fg">Tailvita-MCP mockup, 960×544 scaled to fit.</p>
		<p>
			<span class="text-fg">Arrows</span> D-pad, <span class="text-fg">Z</span> ×,
			<span class="text-fg">X</span> ○, <span class="text-fg">P</span> PS, or tap.
		</p>
		<Switches />
	</div>
</main>
