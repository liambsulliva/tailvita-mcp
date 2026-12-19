<script lang="ts">
	import { app } from '../lib/app.svelte';
	import { TAILNET_IP, TAILNET_NAME, vita } from '../lib/vita.svelte';
	import Dialog from './Dialog.svelte';
</script>

<div class="relative flex h-[544px] w-[960px] flex-col overflow-hidden bg-bg text-fg select-none">
	{#if vita.power === 'restarting'}
		<div class="absolute inset-0 bg-black" role="status" aria-label="Restarting"></div>
	{:else if vita.power === 'home'}
		<div class="flex flex-1 items-center justify-center bg-card">
			<button class="flex flex-col items-center gap-3 text-meta" onclick={() => app.launch()}>
				<img src="./icon0.png" alt="" class="size-[128px] rounded-full" />
				Tailnet MCP
			</button>
		</div>
	{:else}
		<div class="flex h-[48px] shrink-0 items-end border-b border-line px-6 pb-3">
			<h1 class="text-title leading-none font-bold tracking-[-0.03em]">Tailnet MCP</h1>
		</div>
		<div class="flex h-[152px] shrink-0 flex-col justify-center gap-2 px-6" aria-live="polite">
			<p class="text-display leading-none font-bold tracking-[-0.03em]">{app.status.title}</p>
			{#if app.isConnected}
				<p class="flex items-baseline gap-4 text-body">
					{TAILNET_NAME} <span class="text-meta text-muted">{TAILNET_IP}</span>
				</p>
			{:else if app.status.note}
				<p class="text-body text-muted">{app.status.note}</p>
			{/if}
		</div>
		<ul class="flex-1 {app.rows.length ? 'border-t border-line' : ''}">
			{#each app.rows as row, i (row.id)}
				<li>
					<button
						class="flex h-[52px] w-full items-center justify-between px-6 text-left text-body {app.index ===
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
							<span class="text-meta {row.value === 'Off' ? 'text-muted' : 'font-bold'}">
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
