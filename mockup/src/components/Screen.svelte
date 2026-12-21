<script lang="ts">
	import { app } from '../lib/app.svelte';
	import { vita } from '../lib/vita.svelte';
	import Dialog from './Dialog.svelte';
</script>

<div class="relative flex h-[544px] w-[960px] flex-col overflow-hidden bg-bg text-fg select-none">
	{#if vita.power === 'restarting'}
		<div class="absolute inset-0 bg-black" role="status" aria-label="Restarting"></div>
	{:else if vita.power === 'home'}
		<div class="flex flex-1 items-center justify-center bg-card">
			<button class="flex flex-col items-center gap-3 text-meta" onclick={() => app.launch()}>
				<img src="./icon0.png" alt="" class="size-[128px] rounded-full" />
				Tailvita-MCP
			</button>
		</div>
	{:else}
		<div class="flex h-[48px] shrink-0 items-center justify-between border-b border-line px-6">
			<h1 class="text-body font-bold">Tailvita-MCP</h1>
			<p class="text-meta text-muted" role="status">{app.status}</p>
		</div>
		<ul class="flex-1">
			{#each app.rows as row, i (row.id)}
				<li>
					<button
						class="flex h-[44px] w-full items-center justify-between px-6 text-left text-body {app.index ===
						i
							? 'bg-hover'
							: 'hover:bg-hover/50'}"
						onclick={() => {
							app.index = i;
							app.runRow(row.id);
						}}
					>
						{row.label}
						{#if row.value}
							<span class="text-meta text-muted">
								{row.value}
							</span>
						{/if}
					</button>
				</li>
			{/each}
		</ul>
		{#if app.rows.length}
			<p class="shrink-0 border-t border-line px-6 py-3 text-meta text-muted">
				<button class="hover:text-fg" onclick={() => app.press('cross')}>
					<span class="font-bold text-fg">×</span> Select
				</button>
			</p>
		{/if}
		{#if app.overlay}<Dialog overlay={app.overlay} />{/if}
	{/if}
</div>
